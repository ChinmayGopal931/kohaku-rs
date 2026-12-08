//! Frame transaction types, their RLP encoding and their hashes.
//!
//! alloy 2.4 has no EIP-8141 types, and the ones later releases add predate proof frames. This
//! module stands in for them, so they can replace it once they follow the specification.

mod frame;
mod gas;
mod transaction;
mod validate;

pub use frame::{ApprovalScope, Frame, FrameLimits, FrameMode};
pub use transaction::{DecodeError, FrameTransaction, TransactionFees};
pub use validate::ValidationError;
