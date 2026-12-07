# userop-kit

ERC-4337 UserOperation preparation and bundler client (EntryPoint 0.7, 0.8 & 0.9).

Supports EIP-7702 delegation, existing smart accounts, and factory deployment.

## Example

```rust,no_run
# use alloy::{
#     primitives::{Address, U256},
#     providers::{DynProvider, RootProvider},
#     signers::Signer,
# };
# use kohaku_userop_kit::{
#     UserOperationRequest,
#     bundler::Bundler,
#     smart_account::{Call, SimpleAccount},
# };
#
# async fn example(
#     provider: DynProvider,
#     bundler: impl Bundler,
#     factory: Address,
#     owner: Address,
#     signer: impl Signer,
#     call: Call,
# ) -> Result<(), Box<dyn std::error::Error>> {
let account = SimpleAccount::from_factory(provider, factory, owner, U256::ZERO, 1).await?;
let request = UserOperationRequest::default()
    .with_calls([call])
    .with_max_fee_per_gas(2_000_000_000)
    .with_max_priority_fee_per_gas(1_000_000_000);

let operation = bundler.prepare_user_operation(&account, request).await?;
let signed = operation.sign(&signer).await?;
let receipt = bundler.send_user_operation(&signed).await?.get_receipt().await?;

# Ok(())
# }
```
