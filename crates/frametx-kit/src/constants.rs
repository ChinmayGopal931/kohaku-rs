//! EIP-8141 protocol and public-mempool constants.
//!
//! Values follow `EIPS/eip-8141.md` at ethereum/EIPs commit
//! `d44d2fd4d748a6b5620529e377349d865e9fc7f0`. The specification is a draft: the verifier
//! addresses are provisional devnet assignments, and the gas costs, proof lengths and mempool
//! limits may still change.

use alloy::primitives::{Address, address};

/// EIP-2718 type of a frame transaction.
pub const FRAME_TX_TYPE: u8 = 0x06;
/// Intrinsic gas of every frame transaction.
pub const FRAME_TX_INTRINSIC_COST: u64 = 12_000;
/// Intrinsic gas of each frame.
pub const FRAME_TX_PER_FRAME_COST: u64 = 475;
/// Maximum number of frames in a transaction.
pub const MAX_FRAMES: usize = 64;

/// Caller of `DEFAULT`, `VERIFY` and `PROOF` frames.
pub const ENTRY_POINT: Address = address!("0x00000000000000000000000000000000000000aa");
/// The expiry verifier contract.
pub const EXPIRY_VERIFIER: Address = address!("0x81413f0cF12e9b6a49B1D0439E081c577D57FfFf");
/// Length of an expiry verifier frame's data: a big-endian `u64` timestamp.
pub const EXPIRY_DATA_LENGTH: usize = 8;

/// Flag bit allowing a frame to approve payment.
pub const APPROVE_PAYMENT: u8 = 0x1;
/// Flag bit allowing a frame to approve execution.
pub const APPROVE_EXECUTION: u8 = 0x2;
/// Flag bits allowing a frame to approve execution and payment.
pub const APPROVE_EXECUTION_AND_PAYMENT: u8 = 0x3;
/// Flag bits holding a frame's allowed approval scope.
pub const APPROVE_SCOPE_MASK: u8 = APPROVE_EXECUTION_AND_PAYMENT;
/// Flag bit joining a frame to the atomic batch it starts or continues.
pub const ATOMIC_BATCH_FLAG: u8 = 0x4;

/// Length of the claim, `key || msg`, that leads a proof frame's data.
pub const PROOF_CLAIM_LENGTH: usize = 64;

/// The secp256k1 protocol verifier. Provisional.
pub const SECP256K1_VERIFIER: Address = address!("0x00000000000000000000000000000000000081a1");
/// The P-256 protocol verifier. Provisional.
pub const P256_VERIFIER: Address = address!("0x00000000000000000000000000000000000081a2");
/// The leanSPHINCS protocol verifier. Provisional.
pub const LEANSPHINCS_VERIFIER: Address = address!("0x00000000000000000000000000000000000081a3");

/// Gas the secp256k1 protocol verifier charges.
pub const SECP256K1_VERIFIER_GAS: u64 = 3_000;
/// Gas the P-256 protocol verifier charges.
pub const P256_VERIFIER_GAS: u64 = 6_900;
/// Gas the leanSPHINCS protocol verifier charges.
pub const LEANSPHINCS_VERIFIER_GAS: u64 = 13_200;

/// Length of a secp256k1 proof: `v || r || s`.
pub const SECP256K1_PROOF_LENGTH: usize = 65;
/// Length of a P-256 proof: `r || s || qx || qy`.
pub const P256_PROOF_LENGTH: usize = 128;
/// Length of a leanSPHINCS proof: the signature.
pub const LEANSPHINCS_PROOF_LENGTH: usize = 7_740;

/// Maximum execution gas the validation prefix may declare in the public mempool.
pub const MAX_VERIFY_GAS: u64 = 100_000;
/// Maximum state gas the validation prefix may declare in the public mempool.
pub const MAX_VERIFY_STATE_GAS: u64 = 500_000;

/// EIP-7825 cap on a transaction's execution gas.
pub const TX_MAX_GAS_LIMIT: u64 = 16_777_216;
/// EIP-2780 cost of a value transfer to an account other than the sender.
pub const TX_VALUE_COST: u64 = 6_000;
/// EIP-7976 cost of a calldata token.
pub const STANDARD_TOKEN_COST: u64 = 4;
/// EIP-7976 floor cost of a calldata token.
pub const TOTAL_COST_FLOOR_PER_TOKEN: u64 = 16;
/// EIP-8037 state gas of creating an account: `STATE_BYTES_PER_NEW_ACCOUNT * CPSB`.
pub const NEW_ACCOUNT_STATE_GAS: u64 = 120 * 1_530;
/// EIP-2929 cost of accessing a warm account, charged at frame entry.
pub const WARM_ACCOUNT_ACCESS_COST: u64 = 100;
/// EIP-4844 blob gas of one blob.
pub const GAS_PER_BLOB: u64 = 131_072;
/// EIP-4844 version byte of a KZG versioned hash.
pub const VERSIONED_HASH_VERSION_KZG: u8 = 0x01;
