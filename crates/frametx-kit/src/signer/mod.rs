//! Signers that prove the claims of proof frames.

use alloy::primitives::{Address, B256, Bytes};

use crate::{
    constants::PROOF_CLAIM_LENGTH,
    tx::{Frame, FrameTransaction},
};

#[cfg(feature = "leansphincs")]
mod leansphincs;
#[cfg(feature = "p256")]
mod p256;
mod secp256k1;

#[cfg(feature = "leansphincs")]
pub use zeroize::Zeroizing;

#[cfg(feature = "leansphincs")]
pub use self::leansphincs::LeanSphincsSigner;
#[cfg(feature = "p256")]
pub use self::p256::P256Signer;
pub use self::secp256k1::Secp256k1Signer;

/// Requires thread-safe shared access outside WebAssembly.
#[cfg(native)]
pub trait MaybeSync: Sync {}
#[cfg(native)]
impl<T: Sync + ?Sized> MaybeSync for T {}

/// Allows single-threaded signers in WebAssembly.
#[cfg(wasm)]
pub trait MaybeSync {}
#[cfg(wasm)]
impl<T: ?Sized> MaybeSync for T {}

/// Proves that one key authorizes messages under one verifier.
///
/// The signature hash commits to the length of every proof, so a signer must know its proof
/// length before it signs.
#[cfg_attr(native, async_trait::async_trait)]
#[cfg_attr(wasm, async_trait::async_trait(?Send))]
pub trait ProofSigner: MaybeSync {
    /// The verifier that checks the signer's proofs.
    fn verifier(&self) -> Address;

    /// The key of the signer's claims. An address is left-padded.
    fn key(&self) -> B256;

    /// The exact length of every proof the signer produces.
    fn proof_len(&self) -> usize;

    /// The execution gas limit a proof frame for the signer declares.
    fn frame_gas(&self) -> u64;

    /// Proves that the signer's key authorizes `msg`.
    ///
    /// # Errors
    /// Returns an error if signing fails.
    async fn sign_proof(&self, msg: &B256) -> Result<Bytes, ProofSignerError>;

    /// An unsigned proof frame claiming that the signer's key authorizes `msg`.
    ///
    /// A zero `msg` stands for the transaction's signature hash.
    fn proof_frame(&self, msg: B256) -> Frame {
        Frame::proof(self.verifier(), self.key(), msg, self.proof_len())
            .with_limits(self.frame_gas(), 0)
    }
}

/// A failure producing a proof.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ProofSignerError {
    #[error("Signer Error: {0}")]
    Signer(#[from] alloy::signers::Error),
    #[error(transparent)]
    Other(Box<dyn std::error::Error + Send + Sync>),
}

/// A failure signing a frame transaction's proof frames.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum SignError {
    #[error("No proof frame claims key {key} under verifier {verifier}")]
    NoProofFrame { verifier: Address, key: B256 },
    #[error("Proof frame {index} holds a {reserved}-byte proof, the signer produces {produced}")]
    ProofLength {
        index: usize,
        reserved: usize,
        produced: usize,
    },
    #[error(transparent)]
    Signer(#[from] ProofSignerError),
}

impl FrameTransaction {
    /// Signs the transaction's signature hash for every proof frame that claims `signer`'s key
    /// under its verifier with a zero `msg`.
    ///
    /// The signature hash does not cover proof bytes, so signers can sign in any order. A frame
    /// with an explicit `msg` is left unsigned, since nothing ties that digest to this
    /// transaction: see [`Self::sign_explicit`]. Each frame must already hold a proof of
    /// [`ProofSigner::proof_len`] bytes, as [`ProofSigner::proof_frame`] reserves.
    ///
    /// # Errors
    /// Returns an error, leaving the transaction unchanged, if no proof frame matches the
    /// signer, a matching frame reserves a different proof length, or signing fails.
    pub async fn sign<S: ProofSigner + ?Sized>(&mut self, signer: &S) -> Result<(), SignError> {
        self.sign_claims(signer, B256::ZERO, self.signature_hash())
            .await
    }

    /// Signs `msg` for every proof frame that claims `signer`'s key authorizes exactly `msg`.
    ///
    /// An explicit `msg` can be any digest, such as the hash of another transaction, so the
    /// caller names the one it means to sign and frames claiming any other stay unsigned. A
    /// zero `msg` names no explicit claim.
    ///
    /// # Errors
    /// Returns an error, leaving the transaction unchanged, if no proof frame claims `msg` for
    /// the signer, a matching frame reserves a different proof length, or signing fails.
    pub async fn sign_explicit<S: ProofSigner + ?Sized>(
        &mut self,
        signer: &S,
        msg: B256,
    ) -> Result<(), SignError> {
        if msg.is_zero() {
            return Err(SignError::NoProofFrame {
                verifier: signer.verifier(),
                key: signer.key(),
            });
        }
        self.sign_claims(signer, msg, msg).await
    }

    /// Fills every proof frame claiming that `signer`'s key authorizes `claimed` with one proof
    /// of `digest`.
    async fn sign_claims<S: ProofSigner + ?Sized>(
        &mut self,
        signer: &S,
        claimed: B256,
        digest: B256,
    ) -> Result<(), SignError> {
        let (verifier, key) = (signer.verifier(), signer.key());
        let matching: Vec<usize> = self
            .frames
            .iter()
            .enumerate()
            .filter(|(_, frame)| {
                frame.claim() == Some((key, claimed))
                    && frame.resolved_target(self.sender) == verifier
            })
            .map(|(index, _)| index)
            .collect();
        let Some(&first) = matching.first() else {
            return Err(SignError::NoProofFrame { verifier, key });
        };

        // Nothing is written until every length is known to match.
        let proof_len = signer.proof_len();
        for &index in &matching {
            let reserved = self.frames[index].data.len() - PROOF_CLAIM_LENGTH;
            if reserved != proof_len {
                return Err(SignError::ProofLength {
                    index,
                    reserved,
                    produced: proof_len,
                });
            }
        }
        let proof = signer.sign_proof(&digest).await?;
        if proof.len() != proof_len {
            return Err(SignError::ProofLength {
                index: first,
                reserved: proof_len,
                produced: proof.len(),
            });
        }

        for index in matching {
            let frame = &mut self.frames[index];
            frame.data = [&frame.data[..PROOF_CLAIM_LENGTH], &proof].concat().into();
        }
        Ok(())
    }
}

#[cfg(all(test, native))]
mod tests {
    use alloy::{
        primitives::{Signature, U256, b256},
        signers::local::PrivateKeySigner,
    };

    use super::*;
    use crate::{
        constants::{P256_VERIFIER, SECP256K1_PROOF_LENGTH, SECP256K1_VERIFIER},
        tx::ApprovalScope,
    };

    /// Half the order of secp256k1, the highest `s` the verifier accepts.
    const SECP256K1N_HALF: U256 = U256::from_be_bytes(alloy::primitives::hex!(
        "7fffffffffffffffffffffffffffffff5d576e7357a4501ddfe92f46681b20a0"
    ));

    fn signer(byte: u8) -> Secp256k1Signer<PrivateKeySigner> {
        Secp256k1Signer::new(PrivateKeySigner::from_bytes(&B256::repeat_byte(byte)).unwrap())
    }

    /// The specification's `secp256k1_verifier` on a claim and its proof.
    fn secp256k1_verifies(key: B256, msg: B256, proof: &[u8]) -> bool {
        if proof.len() != SECP256K1_PROOF_LENGTH || proof[0] > 1 {
            return false;
        }
        let (r, s) = (
            U256::from_be_slice(&proof[1..33]),
            U256::from_be_slice(&proof[33..]),
        );
        if r.is_zero() || s.is_zero() || s > SECP256K1N_HALF {
            return false;
        }
        Signature::new(r, s, proof[0] == 1)
            .recover_address_from_prehash(&msg)
            .is_ok_and(|address| address.into_word() == key)
    }

    fn transaction(frames: impl IntoIterator<Item = Frame>) -> FrameTransaction {
        FrameTransaction {
            chain_id: 1,
            sender: Address::repeat_byte(0x11),
            frames: frames
                .into_iter()
                .chain([Frame::verify(
                    None,
                    ApprovalScope::ExecutionAndPayment,
                    Bytes::new(),
                )])
                .collect(),
            ..FrameTransaction::default()
        }
    }

    #[tokio::test]
    async fn signs_the_signature_hash() {
        let signer = signer(7);
        let mut tx = transaction([signer.proof_frame(B256::ZERO)]);
        let signature_hash = tx.signature_hash();

        tx.sign(&signer).await.unwrap();

        assert_eq!(tx.signature_hash(), signature_hash);
        assert_eq!(tx.frames[0].claim(), Some((signer.key(), B256::ZERO)));
        assert!(secp256k1_verifies(
            signer.key(),
            signature_hash,
            &tx.frames[0].data[64..]
        ));
        assert_eq!(tx.validate(), Ok(()));
    }

    #[tokio::test]
    async fn sign_leaves_explicit_claims_unsigned() {
        let signer = signer(7);
        let msg = b256!("0x0101010101010101010101010101010101010101010101010101010101010101");
        let mut tx = transaction([signer.proof_frame(B256::ZERO), signer.proof_frame(msg)]);
        let mut explicit_only = transaction([signer.proof_frame(msg)]);
        let unsigned = explicit_only.clone();

        tx.sign(&signer).await.unwrap();
        let error = explicit_only.sign(&signer).await.unwrap_err();

        assert_ne!(tx.frames[0].data[64..], [0; 65]);
        assert_eq!(tx.frames[1].data[64..], [0; 65]);
        assert!(matches!(error, SignError::NoProofFrame { .. }));
        assert_eq!(explicit_only, unsigned);
    }

    #[tokio::test]
    async fn sign_explicit_signs_only_the_named_digest() {
        let signer = signer(7);
        let (msg, other) = (B256::repeat_byte(1), B256::repeat_byte(2));
        let mut tx = transaction([
            signer.proof_frame(B256::ZERO),
            signer.proof_frame(msg),
            signer.proof_frame(other),
        ]);

        tx.sign_explicit(&signer, msg).await.unwrap();

        assert!(secp256k1_verifies(
            signer.key(),
            msg,
            &tx.frames[1].data[64..]
        ));
        assert_eq!(tx.frames[0].data[64..], [0; 65]);
        assert_eq!(tx.frames[2].data[64..], [0; 65]);
        for unclaimed in [B256::repeat_byte(3), B256::ZERO] {
            assert!(matches!(
                tx.sign_explicit(&signer, unclaimed).await.unwrap_err(),
                SignError::NoProofFrame { .. }
            ));
        }
        assert_eq!(tx.frames[0].data[64..], [0; 65]);
    }

    #[tokio::test]
    async fn signers_sign_their_own_frames_in_any_order() {
        let (sender, sponsor) = (signer(7), signer(8));
        let frames = [
            sender.proof_frame(B256::ZERO),
            sponsor.proof_frame(B256::ZERO),
        ];
        let mut tx = transaction(frames.clone());
        let mut reversed = transaction(frames);

        tx.sign(&sender).await.unwrap();
        assert_eq!(tx.frames[1].data[64..], [0; 65]);
        tx.sign(&sponsor).await.unwrap();
        reversed.sign(&sponsor).await.unwrap();
        reversed.sign(&sender).await.unwrap();

        assert_eq!(tx, reversed);
        for (frame, signer) in tx.frames.iter().zip([&sender, &sponsor]) {
            assert!(secp256k1_verifies(
                signer.key(),
                tx.signature_hash(),
                &frame.data[64..]
            ));
        }
    }

    #[tokio::test]
    async fn sign_rejects_a_signer_without_a_proof_frame() {
        let (signer, other) = (signer(7), signer(8));
        let mut tx = transaction([
            signer.proof_frame(B256::ZERO),
            // The other signer's key under a verifier it does not sign for.
            Frame::proof(P256_VERIFIER, other.key(), B256::ZERO, 65),
        ]);

        let error = tx.sign(&other).await.unwrap_err();

        assert!(matches!(
            error,
            SignError::NoProofFrame { verifier, key }
                if verifier == SECP256K1_VERIFIER && key == other.key()
        ));
    }

    #[tokio::test]
    async fn sign_rejects_a_frame_reserving_another_proof_length() {
        let signer = signer(7);
        let mut tx = transaction([Frame::proof(
            SECP256K1_VERIFIER,
            signer.key(),
            B256::ZERO,
            64,
        )]);

        let error = tx.sign(&signer).await.unwrap_err();

        assert!(matches!(
            error,
            SignError::ProofLength {
                index: 0,
                reserved: 64,
                produced: 65
            }
        ));
    }

    #[tokio::test]
    async fn sign_changes_nothing_when_a_later_frame_cannot_be_signed() {
        let signer = signer(7);
        let mut tx = transaction([
            signer.proof_frame(B256::ZERO),
            Frame::proof(SECP256K1_VERIFIER, signer.key(), B256::ZERO, 64),
        ]);
        let unsigned = tx.clone();

        let error = tx.sign(&signer).await.unwrap_err();

        assert!(matches!(
            error,
            SignError::ProofLength {
                index: 1,
                reserved: 64,
                produced: 65
            }
        ));
        assert_eq!(tx, unsigned);
    }

    #[tokio::test]
    async fn sign_changes_nothing_when_the_signer_breaks_its_proof_length() {
        /// Declares 65-byte proofs and produces 64 bytes.
        struct Short(Secp256k1Signer<PrivateKeySigner>);

        #[async_trait::async_trait]
        impl ProofSigner for Short {
            fn verifier(&self) -> Address {
                self.0.verifier()
            }

            fn key(&self) -> B256 {
                self.0.key()
            }

            fn proof_len(&self) -> usize {
                self.0.proof_len()
            }

            fn frame_gas(&self) -> u64 {
                self.0.frame_gas()
            }

            async fn sign_proof(&self, msg: &B256) -> Result<Bytes, ProofSignerError> {
                Ok(self.0.sign_proof(msg).await?.slice(..64))
            }
        }

        let signer = Short(signer(7));
        let mut tx = transaction([
            signer.proof_frame(B256::ZERO),
            signer.proof_frame(B256::ZERO),
        ]);
        let unsigned = tx.clone();

        let error = tx.sign(&signer).await.unwrap_err();

        assert!(matches!(
            error,
            SignError::ProofLength {
                index: 0,
                reserved: 65,
                produced: 64
            }
        ));
        assert_eq!(tx, unsigned);
    }

    #[tokio::test]
    async fn sign_fills_every_frame_with_the_same_claim() {
        let signer = signer(7);
        let mut tx = transaction([
            signer.proof_frame(B256::ZERO),
            signer.proof_frame(B256::ZERO),
        ]);

        tx.sign(&signer).await.unwrap();

        assert_eq!(tx.frames[0], tx.frames[1]);
        assert!(secp256k1_verifies(
            signer.key(),
            tx.signature_hash(),
            &tx.frames[1].data[64..]
        ));
    }
}
