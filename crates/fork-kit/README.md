# kohaku-fork-kit

Fixtures for testing Kohaku crates against local network instances.

Kohaku's integration tests are designed to run entirely locally. Certain tests require local infrastructure such as a local Ethereum node, 4337 bundlers, or certain deployed contracts. This crate spins these up behind a single `Fork` entrypoint.

`Fork` returns plain addresses and URLs so that it depends on no other kohaku crates.

## Usage

```rust,no_run
use kohaku_fork_kit::Fork;

# async fn example() -> Result<(), anyhow::Error> {
let fork = Fork::spawn().await?;
let provider = fork.provider();

// Tornado Cash pool with a staked PrivacyPaymaster
let pool = fork.tornado_pool(10_u128.pow(17)).with_paymaster().await?;

// Alto bundler, deploying the 4337 EntryPoint if needed
let bundler_url = fork.alto().await?.url().clone();
# Ok(())
# }
```

Needs `anvil`, `alto`, `redis-server`, and the `tornado-relayer-*` binaries on `PATH`. These should be loaded through the nix dev environment.
