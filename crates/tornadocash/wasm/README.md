# kohaku-tornadocash-wasm

Typescript bindings for `kohaku-tornadocash` and its sibling crates.

`kohaku-tornadocash-wasm`'s WASM bindings are a lightweight wrapper around the Rust library. For documentation on the underlying Rust library, see the [`core`], [`circuit`], [`syncer`], [`relayer`], [`paymaster`], and [`keychain`] crates.

[`core`]: https://docs.rs/kohaku-tornadocash/latest/
[`circuit`]: https://docs.rs/kohaku-tornadocash-circuit/latest/
[`syncer`]: https://docs.rs/kohaku-tornadocash-syncer/latest/
[`relayer`]: https://docs.rs/kohaku-tornadocash-relayer/latest/
[`paymaster`]: https://docs.rs/kohaku-tornadocash-paymaster/latest/
[`keychain`]: https://docs.rs/kohaku-tornadocash-keychain/latest/
[`wasm`]: https://docs.rs/kohaku-tornadocash-wasm/latest/

## Benchmarks

tornadocash-wasm includes vitest benchmarks exercising the release bindings in Node and Chromium. See [sdk.bench.mjs](./benches/js/sdk.bench.mjs) for more information.
