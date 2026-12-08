# frametx-kit

[EIP-8141](https://eips.ethereum.org/EIPS/eip-8141) frame transactions: types and encoding, proof frame signing, and the public mempool's static checks.

The specification is a draft that is still changing. This crate follows `EIPS/eip-8141.md` at ethereum/EIPs commit `d44d2fd`, and keeps the values that may change in `constants`.

## Example

A transfer from an account without code, which the default code verifies with a secp256k1 proof frame:

```rust
# use alloy::{
#     primitives::{Address, Bytes, U256},
#     signers::local::PrivateKeySigner,
# };
# use kohaku_frametx_kit::{
#     Frame, FrameTransaction, TransactionFees, ValidationPrefix, mempool,
#     signer::Secp256k1Signer,
# };
#
# async fn example(
#     key: PrivateKeySigner,
#     recipient: Address,
# ) -> Result<(), Box<dyn std::error::Error>> {
let signer = Secp256k1Signer::new(key);
let sender = signer.address();

let mut frames = ValidationPrefix::self_relay()
    .with_default_code(sender)
    .into_frames();
frames.push(Frame::call(recipient, U256::from(1), Bytes::new()).with_limits(21_000, 0));

let mut tx = FrameTransaction {
    chain_id: 1,
    nonce: 0,
    sender,
    frames,
    fees: TransactionFees {
        max_fee: U256::from(1_000_000_000_000_000_u64),
        max_priority_fee_per_gas: U256::from(1_000_000_000),
    },
    blob_versioned_hashes: Vec::new(),
};

tx.sign(&signer).await?;
mempool::check(&tx)?;
let raw = tx.encoded_2718();

# Ok(())
# }
```

## Features

- `leansphincs`: `LeanSphincsSigner`, a proof signer for the leanSPHINCS protocol verifier. It wraps the `lean_sphincs` crate of [leanVM](https://github.com/leanEthereum/leanVM), a git dependency pinned to one commit and tested against the `EthLib` vectors of the commit the specification names.
- `p256`: `P256Signer`, a proof signer for the P-256 protocol verifier.
