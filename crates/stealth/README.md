# kohaku-stealth

Rust SDK for the hybrid stealth address scheme proposed in
[ERC-8441](https://github.com/ethereum/ERCs/pull/2059).
Announcements use [ERC-5564](https://eips.ethereum.org/EIPS/eip-5564).

## Announcements

### Decode a meta-address

Decode the recipient's meta-address:

```rust
use kohaku_stealth::scheme3::{MetaAddress, SchemeId3, StealthScheme};

fn parse_recipient(bytes: &[u8]) -> Option<MetaAddress> {
    SchemeId3::meta_from_bytes(bytes)
}
```

To look it up in ERC-6538, import `StealthProviderExt` and call
`provider.resolve_meta_address(&deployment, registrant).await`. This returns
`Ok(None)` if no meta-address is registered.

### Prepare announcement

Generate a stealth address and prepare its announcement transaction:

```rust
use alloy::{primitives::Address, rpc::types::TransactionRequest};
use kohaku_stealth::{
    contracts::{Deployment, announce},
    scheme3::{MetaAddress, SchemeId3, StealthScheme, StealthSchemeError},
};

fn prepare_announcement(
    deployment: &Deployment,
    recipient: &MetaAddress,
) -> Result<(Address, TransactionRequest), StealthSchemeError> {
    let announcement = SchemeId3::announce_random(recipient)?;
    let address = Address::from(announcement.stealth_address);
    let transaction = announce(deployment, &announcement);
    Ok((address, transaction))
}
```

Sign and send `transaction` with Alloy. After it succeeds, fund `address`.
If funding fails, retry to the same address. Save each transaction hash before
waiting for a receipt. After a timeout, check its status before resending.

Use `SchemeId3::announce_random` for new announcements.

## Scan for announcements

Create a scanner with `account.scanner()`.

```rust
use alloy::{
    providers::ProviderBuilder, rpc::client::RpcClient, transports::layers::RetryBackoffLayer,
};
use futures::{TryStreamExt, pin_mut};
use kohaku_stealth::{
    contracts::Deployment,
    fetch::{StreamedEventConfig, fetch_announcements},
    scan::{ScanEvent, scan_announcements},
    scheme3::Scanner,
};

async fn scan_for_announcements(
    rpc_url: &str,
    deployment: Deployment,
    scanner: &Scanner,
    from_block: u64,
) -> Result<(), Box<dyn std::error::Error>> {
    let client = RpcClient::builder()
        .layer(RetryBackoffLayer::new(3, 250, 1_000))
        .http(rpc_url.parse()?);
    let provider = ProviderBuilder::new().connect_client(client);
    let announcements = fetch_announcements(
        &provider,
        deployment,
        from_block..=u64::MAX,
        StreamedEventConfig {
            max_retries: 0,
            ..Default::default()
        },
    );
    let events = scan_announcements(scanner, announcements);
    pin_mut!(events);

    while let Some(event) = events.try_next().await? {
        match event {
            ScanEvent::Match(matched) => {
                println!(
                    "{} in {}",
                    matched.stealth_address(),
                    matched.record.transaction_hash
                );
            }
            ScanEvent::RangeScanned {
                range,
                rejected_logs,
            } => {
                println!("scanned {range:?}: rejected {rejected_logs} malformed payloads");
            }
        }
    }
    Ok(())
}
```

Scanning stops at the latest block. A reorg can move an announcement into a block you have already scanned, you can pass in a custom end block via `range` to mitigate this. Start at the announcer's deployment block unless you know when the recipient's keys were first used. Check funding separately.

Save matches before recording the completed range from `RangeScanned`.
Rescan unfinished ranges and remove duplicate matches by stealth address.

The example uses Alloy for retries. Keep `StreamedEventConfig.max_retries = 0`
on browsers. Native retries need a Tokio runtime with time enabled. Retry limits
apply per RPC request; failed ranges may be split and queried again.

## Derive keys

Derive an account from a 32-byte secret, such as one your wallet derives from its recovery phrase:

```rust
use kohaku_stealth::scheme3::{Account, StealthSchemeError};

fn derive_account(secret: &[u8; 32]) -> Result<Account, StealthSchemeError> {
    Account::from_secret(secret)
}
```

### Derive signer

```rust
use alloy::signers::local::PrivateKeySigner;
use kohaku_stealth::{
    scan::MatchedStealthAddress,
    scheme3::{Account, ExportableSpendKey, SchemeId3},
};

fn derive_signer(
    account: &Account,
    matched: &MatchedStealthAddress,
) -> Result<PrivateKeySigner, Box<dyn std::error::Error>> {
    let key = account.spend_key(&matched.match_result)?;
    let signer = PrivateKeySigner::from_slice(SchemeId3::spend_key_bytes(&key))?;
    Ok(signer)
}
```

The spend key clears its buffer on drop. A signer may keep its own copy of the key.

## Imports and errors

Types are in `kohaku_stealth::scheme3`. Import `StealthScheme` to call `SchemeId3` functions such as `scan`,
`spend_key` and `meta_from_bytes`, and `ExportableSpendKey` to call `spend_key_bytes`. Their errors are `StealthSchemeError`.

## Tests

See [tests/README.md][tests] for native and browser commands, fixture sources,
and update instructions.

[tests]: https://github.com/ethereum/kohaku-rs/blob/master/crates/stealth/tests/README.md
