use alloy::{
    primitives::{Address, B256, Bytes},
    signers::Signer,
};

use crate::{
    constants::{SECP256K1_PROOF_LENGTH, SECP256K1_VERIFIER},
    proof::ProtocolVerifier,
    signer::{MaybeSync, ProofSigner, ProofSignerError},
};

/// Proves secp256k1 claims with an alloy [`Signer`].
#[derive(Debug, Clone)]
pub struct Secp256k1Signer<S>(S);

impl<S: Signer> Secp256k1Signer<S> {
    pub fn new(signer: S) -> Self {
        Self(signer)
    }

    /// The signer's address, which its claims are keyed by.
    pub fn address(&self) -> Address {
        self.0.address()
    }
}

#[cfg_attr(native, async_trait::async_trait)]
#[cfg_attr(wasm, async_trait::async_trait(?Send))]
impl<S: Signer + MaybeSync> ProofSigner for Secp256k1Signer<S> {
    fn verifier(&self) -> Address {
        SECP256K1_VERIFIER
    }

    fn key(&self) -> B256 {
        self.address().into_word()
    }

    fn proof_len(&self) -> usize {
        SECP256K1_PROOF_LENGTH
    }

    fn frame_gas(&self) -> u64 {
        ProtocolVerifier::Secp256k1.frame_gas()
    }

    async fn sign_proof(&self, msg: &B256) -> Result<Bytes, ProofSignerError> {
        // The verifier takes the recovery id as `v` and rejects high-s signatures.
        let signature = self.0.sign_hash(msg).await?.normalized_s();
        let mut proof = Vec::with_capacity(SECP256K1_PROOF_LENGTH);
        proof.push(u8::from(signature.v()));
        proof.extend_from_slice(&signature.r().to_be_bytes::<32>());
        proof.extend_from_slice(&signature.s().to_be_bytes::<32>());
        Ok(proof.into())
    }
}
