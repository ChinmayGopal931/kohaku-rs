use std::borrow::Cow;

use alloy::{
    eips::eip1559::Eip1559Estimation,
    primitives::B256,
    providers::{Provider, RootProvider},
    rpc::types::state::StateOverride,
    transports::{TransportError, TransportResult},
};

use crate::{
    bundler::{PendingUserOperation, fill::fill_user_operation},
    signable_user_operation::SignableUserOperation,
    signed_user_operation::SignedUserOperation,
    smart_account::{SmartAccount, SmartAccountError},
    user_operation::{UserOperationGasLimits, UserOperationReceipt},
    user_operation_request::UserOperationRequest,
};

/// ERC-4337 bundler (ERC-7769).
#[cfg_attr(native, async_trait::async_trait)]
#[cfg_attr(wasm, async_trait::async_trait(?Send))]
pub trait Bundler: Clone + Send + Sync {
    /// Root provider for the bundler endpoint's transport.
    fn root(&self) -> &RootProvider;

    /// Fees this bundler accepts for user operations.
    ///
    /// Bundlers generally have specific fee requirements, so implementations should ensure
    async fn gas_price(&self) -> TransportResult<Eip1559Estimation>;

    /// Prepares a `UserOperationRequest` for signing.
    ///
    /// Fills any missing gas fees, limits, and nonce. Returns a `SignableUserOperation` ready for
    /// signing.
    async fn prepare<S: SmartAccount>(
        &self,
        account: &S,
        request: UserOperationRequest<S::Call>,
    ) -> Result<SignableUserOperation, PrepareUserOperationError> {
        Ok(fill_user_operation(self, account, request).await?)
    }

    /// Estimates the gas limits for a `SignableUserOperation`.
    async fn estimate_gas(
        &self,
        op: &SignableUserOperation,
        state_override: Option<&StateOverride>,
    ) -> TransportResult<UserOperationGasLimits> {
        //? The state override is an optional trailing param, so omit it rather
        //? than sending `null`.
        let Some(state_override) = state_override else {
            return self
                .root()
                .raw_request(
                    Cow::Borrowed("eth_estimateUserOperationGas"),
                    (op.user_op.clone(), op.entry_point()),
                )
                .await;
        };

        self.root()
            .raw_request(
                Cow::Borrowed("eth_estimateUserOperationGas"),
                (op.user_op.clone(), op.entry_point(), state_override.clone()),
            )
            .await
    }

    /// Sends a signed user operation to the bundler.
    async fn send_user_operation(
        &self,
        op: &SignedUserOperation,
    ) -> TransportResult<PendingUserOperation> {
        let hash = self
            .root()
            .raw_request(
                Cow::Borrowed("eth_sendUserOperation"),
                (op.user_op(), op.entry_point()),
            )
            .await?;

        Ok(PendingUserOperation::new(self.root().clone(), hash))
    }

    /// Polls the bundler for a user operation receipt.
    ///
    /// Returns `None` if the user operation has not yet been processed.
    async fn receipt(&self, hash: B256) -> TransportResult<Option<UserOperationReceipt>> {
        self.root()
            .raw_request(Cow::Borrowed("eth_getUserOperationReceipt"), (hash,))
            .await
    }
}

/// A failure preparing a UserOperation.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum PrepareUserOperationError {
    #[error("Smart account error: {0}")]
    SmartAccount(#[from] SmartAccountError),
    #[error("Transport error: {0}")]
    Transport(#[from] TransportError),
}
