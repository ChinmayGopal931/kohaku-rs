use alloy::primitives::{Address, B256, Bytes, keccak256};
use p256::ecdsa::{Signature, SigningKey, signature::hazmat::PrehashSigner};

use crate::{
    constants::{P256_PROOF_LENGTH, P256_VERIFIER},
    proof::ProtocolVerifier,
    signer::{ProofSigner, ProofSignerError},
};

/// Proves P-256 claims with a local signing key.
#[derive(Debug, Clone)]
pub struct P256Signer(SigningKey);

impl P256Signer {
    #[must_use]
    pub fn new(key: SigningKey) -> Self {
        Self(key)
    }

    /// The public key's coordinates, `qx || qy`.
    #[must_use]
    pub fn public_key(&self) -> [u8; 64] {
        let point = self.0.verifying_key().to_encoded_point(false);
        let mut public_key = [0; 64];
        public_key.copy_from_slice(&point.as_bytes()[1..]);
        public_key
    }

    /// The address of the public key, which the signer's claims are keyed by.
    #[must_use]
    pub fn address(&self) -> Address {
        Address::from_word(keccak256(self.public_key()))
    }
}

#[cfg_attr(native, async_trait::async_trait)]
#[cfg_attr(wasm, async_trait::async_trait(?Send))]
impl ProofSigner for P256Signer {
    fn verifier(&self) -> Address {
        P256_VERIFIER
    }

    fn key(&self) -> B256 {
        self.address().into_word()
    }

    fn proof_len(&self) -> usize {
        P256_PROOF_LENGTH
    }

    fn frame_gas(&self) -> u64 {
        ProtocolVerifier::P256.frame_gas()
    }

    async fn sign_proof(&self, msg: &B256) -> Result<Bytes, ProofSignerError> {
        let signature: Signature = self
            .0
            .sign_prehash(msg.as_slice())
            .map_err(|error| ProofSignerError::Other(Box::new(error)))?;
        // The verifier rejects high-s signatures.
        let signature = signature.normalize_s().unwrap_or(signature);

        let mut proof = Vec::with_capacity(P256_PROOF_LENGTH);
        proof.extend_from_slice(&signature.to_bytes());
        proof.extend_from_slice(&self.public_key());
        Ok(proof.into())
    }
}

#[cfg(all(test, native))]
mod tests {
    use alloy::primitives::{U256, hex};
    use p256::ecdsa::{VerifyingKey, signature::hazmat::PrehashVerifier};

    use super::*;
    use crate::tx::{ApprovalScope, Frame, FrameTransaction};

    fn signer(scalar: u8) -> P256Signer {
        P256Signer::new(SigningKey::from_slice(B256::with_last_byte(scalar).as_slice()).unwrap())
    }

    /// The specification's `p256_verifier` on a claim and its proof.
    fn p256_verifies(key: B256, msg: B256, proof: &[u8]) -> bool {
        if proof.len() != P256_PROOF_LENGTH {
            return false;
        }
        let (signature, public_key) = proof.split_at(64);
        // Parsing rejects an `r` or `s` that is zero or not below the curve order.
        let Ok(signature) = Signature::from_slice(signature) else {
            return false;
        };
        if signature.normalize_s().is_some()
            || key != Address::from_word(keccak256(public_key)).into_word()
        {
            return false;
        }
        VerifyingKey::from_sec1_bytes(&[&[0x04], public_key].concat()).is_ok_and(|public_key| {
            public_key
                .verify_prehash(msg.as_slice(), &signature)
                .is_ok()
        })
    }

    #[test]
    fn key_is_the_address_of_the_public_key() {
        // The scalar 1 has the curve's base point as its public key.
        let base_point = hex!(
            "6b17d1f2e12c4247f8bce6e563a440f277037d812deb33a0f4a13945d898c296"
            "4fe342e2fe1a7f9b8ee7eb4a7c0f9e162bce33576b315ececbb6406837bf51f5"
        );
        let signer = signer(1);

        assert_eq!(signer.public_key(), base_point);
        assert_eq!(signer.key()[..12], [0; 12]);
        assert_eq!(signer.key()[12..], keccak256(base_point)[12..]);
    }

    #[tokio::test]
    async fn signs_the_signature_hash() {
        let signer = signer(7);
        let mut tx = FrameTransaction {
            chain_id: 1,
            sender: Address::repeat_byte(0x11),
            frames: vec![
                signer.proof_frame(B256::ZERO),
                Frame::verify(None, ApprovalScope::ExecutionAndPayment, Bytes::new()),
            ],
            ..FrameTransaction::default()
        };

        tx.sign(&signer).await.unwrap();

        let frame = &tx.frames[0];
        assert_eq!(frame.target, Some(P256_VERIFIER));
        assert_eq!(frame.limits.execution, 7_000);
        assert!(p256_verifies(
            signer.key(),
            tx.signature_hash(),
            &frame.data[64..]
        ));
    }

    #[tokio::test]
    async fn proofs_are_low_s() {
        let signer = signer(7);
        let mut normalized = 0;

        for msg in (1..=16).map(|msg| B256::from(U256::from(msg))) {
            let proof = signer.sign_proof(&msg).await.unwrap();
            let raw: Signature = signer.0.sign_prehash(msg.as_slice()).unwrap();

            assert!(p256_verifies(signer.key(), msg, &proof));
            if raw.normalize_s().is_some() {
                assert_ne!(proof[..64], raw.to_bytes()[..]);
                normalized += 1;
            }
        }
        assert!(normalized > 0);
    }
}
