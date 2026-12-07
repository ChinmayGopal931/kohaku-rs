# Changelog

All notable changes to `kohaku-tornadocash` are documented here. This crate follows [Semantic Versioning](https://semver.org); while in `0.y.z`, breaking changes and features bump the minor version and fixes bump the patch version.

## 0.3.0 - UNRELEASED

### Added

- `Serialize` and `Deserialize` for `Withdrawal`, `ProvenWithdrawal` and `Payer` ([#147](https://github.com/ethereum/kohaku-rs/pull/147))
- `Hash` for `Note`, `NoteString`, `Nullifier` and `Secret` ([#173](https://github.com/ethereum/kohaku-rs/pull/173))

### Removed

- **Breaking:** Removed `TornadoProviderExt` trait extension. Moved to `kohaku-tornadocash-provider` crate (#...)[]

### Changed

- **Breaking:** `Withdrawal::prove` takes `&CircuitArtifacts` after the Merkle proof ([#145](https://github.com/ethereum/kohaku-rs/pull/145))

## 0.2.0 - 2026-10-27

### Removed

- **Breaking:** Removed `PaymasterInfo` struct ([#105](https://github.com/ethereum/kohaku-rs/pull/105))

### Changed

- **Breaking:** Changed type of `Pool::paymaster` from `Option<PaymasterInfo>` to `Option<Address>` ([#105](https://github.com/ethereum/kohaku-rs/pull/105))
- Updated paymaster addresses in `Pool` to latest deployments from [kohaku-contracts](https://github.com/ethereum/kohaku-contracts)

## 0.1.0 - 2026-10-25

Initial release.
