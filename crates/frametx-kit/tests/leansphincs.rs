//! Runs the leanSPHINCS signer and the implementation it wraps against the test vectors of
//! `EthLib`.
//!
//! `tests/leansphincs` holds `tests/cryptography/sphincs` of `ethereum/EthLib` at commit
//! `f0e41b61ed6349f7ae35e8a4528c7da847bf27a8` (CC0-1.0), the commit EIP-8141 pins the scheme
//! to. A `null` output marks an input the scheme rejects for its length.
#![cfg(feature = "leansphincs")]

use std::{collections::HashMap, fs, path::Path};

use alloy::primitives::{B256, hex};
use kohaku_frametx_kit::signer::{LeanSphincsSigner, ProofSigner, Zeroizing};
use lean_sphincs::{LeanSphincsPublicKey, LeanSphincsSignature};

/// The fields of every case of `operation`, by case name.
fn cases(operation: &str, expected: usize) -> Vec<(String, HashMap<String, String>)> {
    let directory = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/leansphincs")
        .join(operation);
    let mut cases: Vec<_> = fs::read_dir(directory)
        .unwrap()
        .map(|entry| {
            let entry = entry.unwrap();
            let data = fs::read_to_string(entry.path().join("data.yaml")).unwrap();
            let fields = data
                .lines()
                .filter_map(|line| line.trim().split_once(": "))
                .map(|(key, value)| (key.to_owned(), value.trim_matches('\'').to_owned()))
                .collect();
            (entry.file_name().into_string().unwrap(), fields)
        })
        .collect();
    cases.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(cases.len(), expected);
    cases
}

fn bytes(fields: &HashMap<String, String>, key: &str) -> Vec<u8> {
    hex::decode(&fields[key]).unwrap()
}

/// The signer of `seed`, unless the seed has a length the scheme rejects.
fn signer(seed: Vec<u8>) -> Option<LeanSphincsSigner> {
    let seed = <[u8; 32]>::try_from(seed).ok()?;
    Some(LeanSphincsSigner::new(Zeroizing::new(seed)))
}

#[test]
fn key_gen_vectors() {
    for (name, fields) in cases("key_gen", 4) {
        let Some(signer) = signer(bytes(&fields, "seed")) else {
            assert_eq!(fields["output"], "null", "{name}");
            continue;
        };

        assert_eq!(signer.key().as_slice(), bytes(&fields, "output"), "{name}");
    }
}

#[tokio::test]
async fn sign_vectors() {
    let mut valid = 0;
    for (name, fields) in cases("sign", 5) {
        let message = B256::try_from(bytes(&fields, "message").as_slice());
        let (Some(signer), Ok(message)) = (signer(bytes(&fields, "seed")), message) else {
            assert_eq!(fields["output"], "null", "{name}");
            continue;
        };

        let proof = signer.sign_proof(&message).await.unwrap();

        assert_eq!(proof.len(), signer.proof_len(), "{name}");
        assert_eq!(proof.as_ref(), bytes(&fields, "output"), "{name}");
        valid += 1;
    }
    assert_eq!(valid, 3);
}

#[test]
fn verify_vectors() {
    let mut valid = 0;
    for (name, fields) in cases("verify", 26) {
        let public_key = bytes(&fields, "public_key");
        let message = bytes(&fields, "message");
        let signature = bytes(&fields, "signature");

        let inputs = (
            <[u8; 32]>::try_from(public_key),
            <[u8; 32]>::try_from(message),
            <[u8; 7740]>::try_from(signature),
        );
        let (Ok(public_key), Ok(message), Ok(signature)) = inputs else {
            assert_eq!(fields["output"], "null", "{name}");
            continue;
        };
        let verifies = lean_sphincs::verify(
            &LeanSphincsPublicKey::from_bytes(&public_key),
            &message,
            &LeanSphincsSignature::from_bytes(&signature),
        );

        assert_eq!(verifies.to_string(), fields["output"], "{name}");
        valid += usize::from(verifies);
    }
    assert_eq!(valid, 3);
}
