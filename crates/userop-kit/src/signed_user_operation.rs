use alloy::{
    primitives::{Address, B256},
    sol_types::SolStruct,
};
use serde::{Deserialize, Serialize};

use crate::{
    entry_point::entry_point_domain,
    user_operation::{PackedUserOperation, UserOperation},
};

/// A signed 4337 UserOperation with an optional signed 7702 Authorization
/// ready to be sent to a bundler.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(js, derive(tsify::Tsify))]
#[cfg_attr(js, tsify(into_wasm_abi, from_wasm_abi))]
#[serde(rename_all = "camelCase")]
pub struct SignedUserOperation {
    user_op: UserOperation,
    entry_point: Address,
    chain_id: u64,
}

impl SignedUserOperation {
    /// Creates a new `SignedUserOperation` from a `UserOperation`, EntryPoint address, and chain
    /// ID.
    ///
    /// Does not verify that the `UserOperation` is signed or that the signature is correct.
    pub fn new_unchecked(user_op: UserOperation, entry_point: Address, chain_id: u64) -> Self {
        Self {
            user_op,
            entry_point,
            chain_id,
        }
    }

    /// The hash for this `UserOperation`.
    #[must_use]
    pub fn hash(&self) -> B256 {
        let domain = entry_point_domain(self.entry_point, self.chain_id);
        PackedUserOperation::for_hash(&self.user_op).eip712_signing_hash(&domain)
    }

    /// The EntryPoint for this `UserOperation`.
    #[must_use]
    pub fn entry_point(&self) -> Address {
        self.entry_point
    }

    /// The underlying `UserOperation`
    #[must_use]
    pub fn user_op(&self) -> &UserOperation {
        &self.user_op
    }
}
