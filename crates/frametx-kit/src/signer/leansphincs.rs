use std::fmt;

use alloy::primitives::{Address, B256, Bytes};
use zeroize::Zeroizing;

use crate::{
    constants::{LEANSPHINCS_PROOF_LENGTH, LEANSPHINCS_VERIFIER},
    proof::ProtocolVerifier,
    signer::{ProofSigner, ProofSignerError},
};

const _: () = assert!(lean_sphincs::SIG_SIZE == LEANSPHINCS_PROOF_LENGTH);

/// Proves leanSPHINCS claims with a local secret seed.
///
/// Key generation and signing are CPU-bound: each takes on the order of 100 ms in a release
/// build, and seconds without optimizations. Both block the async executor they run on, so a
/// native caller may want to move them to a blocking thread.
///
/// A key is specified for at most 2^30 signatures of distinct messages. The signer does not
/// count them.
#[derive(Clone)]
pub struct LeanSphincsSigner {
    seed: Zeroizing<[u8; 32]>,
    public_key: B256,
}

impl LeanSphincsSigner {
    /// Derives the key of the secret seed `SK.seed`.
    #[must_use]
    pub fn new(seed: Zeroizing<[u8; 32]>) -> Self {
        Self {
            public_key: lean_sphincs::key_gen(&seed).to_bytes().into(),
            seed,
        }
    }

    /// The public key, `PK.seed || PK.root`, which the signer's claims are keyed by.
    #[must_use]
    pub fn public_key(&self) -> B256 {
        self.public_key
    }
}

impl fmt::Debug for LeanSphincsSigner {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LeanSphincsSigner")
            .field("public_key", &self.public_key)
            .finish_non_exhaustive()
    }
}

#[cfg_attr(native, async_trait::async_trait)]
#[cfg_attr(wasm, async_trait::async_trait(?Send))]
impl ProofSigner for LeanSphincsSigner {
    fn verifier(&self) -> Address {
        LEANSPHINCS_VERIFIER
    }

    fn key(&self) -> B256 {
        self.public_key
    }

    fn proof_len(&self) -> usize {
        LEANSPHINCS_PROOF_LENGTH
    }

    fn frame_gas(&self) -> u64 {
        ProtocolVerifier::LeanSphincs.frame_gas()
    }

    /// Signing is deterministic.
    async fn sign_proof(&self, msg: &B256) -> Result<Bytes, ProofSignerError> {
        let signature = lean_sphincs::sign(&self.seed, &msg.0);
        Ok(Bytes::copy_from_slice(&signature.to_bytes()))
    }
}

#[cfg(all(test, native))]
mod tests {
    use lean_sphincs::{LeanSphincsPublicKey, LeanSphincsSignature};

    use super::*;
    use crate::{
        mempool,
        prefix::{PrefixShape, ValidationPrefix},
        tx::{FrameLimits, FrameTransaction},
    };

    #[tokio::test]
    async fn signs_the_signature_hash() {
        let signer = LeanSphincsSigner::new(Zeroizing::new([0x11; 32]));
        let mut tx = FrameTransaction {
            chain_id: 1,
            sender: Address::repeat_byte(0x11),
            frames: ValidationPrefix::self_relay()
                .with_proof(signer.proof_frame(B256::ZERO))
                .with_verify(Bytes::new(), FrameLimits::new(30_000, 0))
                .into_frames(),
            ..FrameTransaction::default()
        };
        let signature_hash = tx.signature_hash();

        tx.sign(&signer).await.unwrap();

        let frame = &tx.frames[0];
        assert_eq!(tx.signature_hash(), signature_hash);
        assert_eq!(frame.target, Some(LEANSPHINCS_VERIFIER));
        assert_eq!(frame.claim(), Some((signer.public_key(), B256::ZERO)));
        assert_eq!(frame.limits, FrameLimits::new(13_300, 0));
        assert!(lean_sphincs::verify(
            &LeanSphincsPublicKey::from_bytes(&signer.public_key().0),
            &signature_hash.0,
            &LeanSphincsSignature::from_bytes(frame.data[64..].try_into().unwrap()),
        ));
        assert_eq!(
            mempool::check(&tx).map(|prefix| (prefix.shape, prefix.execution_gas)),
            Ok((PrefixShape::SelfRelay, 43_300))
        );
    }

    #[test]
    fn debug_shows_only_the_public_key() {
        let signer = LeanSphincsSigner::new(Zeroizing::new([0x11; 32]));

        assert_eq!(
            format!("{signer:?}"),
            format!(
                "LeanSphincsSigner {{ public_key: {:?}, .. }}",
                signer.public_key()
            )
        );
    }
}
