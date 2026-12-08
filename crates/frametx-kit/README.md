# frametx-kit

[EIP-8141](https://eips.ethereum.org/EIPS/eip-8141) frame transactions: types and encoding, proof frame signing, the public mempool's static checks, and a node client.

The specification is a draft that is still changing. This crate follows `EIPS/eip-8141.md` at ethereum/EIPs commit `d44d2fd`, and keeps the values that may change in `constants`.

## Example

A transfer from an account without code, which the default code verifies with a secp256k1 proof frame:

```rust,no_run
# use alloy::{
#     primitives::{Address, Bytes, U256},
#     providers::RootProvider,
#     signers::local::PrivateKeySigner,
# };
# use kohaku_frametx_kit::{
#     Frame, FrameTransaction, TransactionFees, ValidationPrefix,
#     node::{FrameNode, Reth},
#     signer::Secp256k1Signer,
# };
#
# async fn example(
#     provider: RootProvider,
#     key: PrivateKeySigner,
#     recipient: Address,
#     nonce: u64,
#     base_fee: u128,
# ) -> Result<(), Box<dyn std::error::Error>> {
let node = Reth::new(provider);
let signer = Secp256k1Signer::new(key);
let sender = signer.address();

let mut frames = ValidationPrefix::self_relay()
    .with_default_code(sender)
    .into_frames();
frames.push(Frame::call(recipient, U256::from(1), Bytes::new()));

let mut tx = FrameTransaction {
    chain_id: 1,
    nonce,
    sender,
    frames,
    ..FrameTransaction::default()
};

// The signature hash covers gas limits and fees, so both come before signing. The prefix
// declares its own limits here, so the node estimates the call's.
node.fill_limits(&mut tx).await?;
let tip = 1_000_000_000;
tx.fees = TransactionFees {
    // A budget for twice the base fee and the whole tip.
    max_fee: tx.required_max_fee(2 * base_fee + tip, 0),
    max_priority_fee_per_gas: U256::from(tip),
};
tx.sign(&signer).await?;

node.check(&tx).await?;
let receipt = node.send(&tx).await?.get_receipt().await?;

# Ok(())
# }
```

## Nodes

No client has released frame transaction support, and devnet builds differ in how they estimate and simulate. `FrameNode` keeps that choice in its implementations. `Reth` follows reth's `bogota-devnet-3` branch: `eth_fillTransaction` for gas limits and `eth_simulateFrameTransaction` for the check before sending.

`fill_limits` keeps the limits a frame already declares and asks the node only for frames whose limits are both zero. Proof frames of protocol verifiers always get the verifier's exact cost.

`send` rejects transactions with blobs, whose sidecar is not supported yet.

## Features

- `leansphincs`: `LeanSphincsSigner`, a proof signer for the leanSPHINCS protocol verifier. It wraps the `lean_sphincs` crate of [leanVM](https://github.com/leanEthereum/leanVM), a git dependency pinned to one commit and tested against the `EthLib` vectors of the commit the specification names.
- `p256`: `P256Signer`, a proof signer for the P-256 protocol verifier.
