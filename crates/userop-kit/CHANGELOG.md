# Changelog

All notable changes to `kohaku-userop-kit` are documented here. This crate follows [Semantic Versioning](https://semver.org); while in `0.y.z`, breaking changes and features bump the minor version and fixes bump the patch version.

## 0.0.2 - UNRELEASED

### Added

- `Simple7702Account::redelegate` and `SmartAccountError::AlreadyDelegated` ([#193](https://github.com/ethereum/kohaku-rs/pull/193))
- `ENTRY_POINT_09` and `UserOperation::paymaster_signature` for the v0.9 EntryPoint ([#200](https://github.com/ethereum/kohaku-rs/pull/200))

### Changed

- **Breaking:** `Simple7702Account::init` returns `SmartAccountError::AlreadyDelegated` if the owner is delegated to another implementation, instead of replacing the delegation ([#193](https://github.com/ethereum/kohaku-rs/pull/193))
- **Breaking:** `UserOperation` has a new public field, `paymaster_signature` ([#200](https://github.com/ethereum/kohaku-rs/pull/200))

## 0.0.1 - 2026-10-25

Initial release.
