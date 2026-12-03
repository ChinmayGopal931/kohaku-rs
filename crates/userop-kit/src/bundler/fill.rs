use alloy::primitives::{Address, Bytes};
use futures::TryFutureExt;

use crate::{
    bundler::{Bundler, PrepareUserOperationError},
    signable_user_operation::SignableUserOperation,
    smart_account::{AccountInit, SmartAccount},
    user_operation::{Eip7702Auth, UserOperation},
    user_operation_request::UserOperationRequest,
};

/// Fills a `UserOperationRequest` from a `SmartAccount`, returning a `SignableUserOperation`.
pub async fn fill_user_operation<B: Bundler, S: SmartAccount + ?Sized>(
    bundler: &B,
    account: &S,
    request: UserOperationRequest<S::Call>,
) -> Result<SignableUserOperation, PrepareUserOperationError> {
    let (
        nonce,
        (factory, factory_data, authorization),
        (max_fee_per_gas, max_priority_fee_per_gas),
    ) = futures::try_join!(
        account.nonce().err_into(),
        account_init(account),
        gas_fees(bundler, &request),
    )?;

    let signature = stub_signature(account, &request);
    let (paymaster, paymaster_data) = request.paymaster.clone().unzip();
    let user_op = UserOperation {
        sender: account.address(),
        nonce,
        factory,
        factory_data,
        call_data: S::encode_calls(&request.calls),
        max_fee_per_gas,
        max_priority_fee_per_gas,
        paymaster,
        paymaster_data,
        authorization,
        signature,
        ..UserOperation::default()
    };

    let mut signable_user_op =
        SignableUserOperation::new(user_op, account.entry_point(), account.chain_id());
    fill_gas_limits(bundler, &mut signable_user_op, &request).await?;

    Ok(signable_user_op)
}

async fn account_init<S: SmartAccount + ?Sized>(
    account: &S,
) -> Result<(Option<Address>, Option<Bytes>, Eip7702Auth), PrepareUserOperationError> {
    Ok(match account.init().await? {
        AccountInit::None => (None, None, Eip7702Auth::None),
        AccountInit::Eip7702(auth) => (None, None, Eip7702Auth::Unsigned(auth)),
        AccountInit::Factory { factory, data } => (Some(factory), Some(data), Eip7702Auth::None),
    })
}

async fn gas_fees<B: Bundler, C>(
    bundler: &B,
    request: &UserOperationRequest<C>,
) -> Result<(u128, u128), PrepareUserOperationError> {
    match (request.max_fee_per_gas, request.max_priority_fee_per_gas) {
        (Some(max_fee), Some(priority_fee)) => Ok((max_fee, priority_fee)),
        (max_fee, priority_fee) => {
            let fees = bundler.gas_price().await?;
            Ok((
                max_fee.unwrap_or(fees.max_fee_per_gas),
                priority_fee.unwrap_or(fees.max_priority_fee_per_gas),
            ))
        }
    }
}

fn stub_signature<S: SmartAccount + ?Sized>(
    account: &S,
    request: &UserOperationRequest<S::Call>,
) -> Bytes {
    request
        .stub_signature
        .clone()
        .unwrap_or_else(|| account.stub_signature())
}

async fn fill_gas_limits<B: Bundler, C>(
    bundler: &B,
    signable_user_op: &mut SignableUserOperation,
    request: &UserOperationRequest<C>,
) -> Result<(), PrepareUserOperationError> {
    let gas_limits = match request.gas_limits {
        Some(limits) => limits,
        None => {
            bundler
                .estimate_gas(signable_user_op, request.state_override.as_ref())
                .await?
        }
    };
    signable_user_op.user_op.set_gas_limits(gas_limits);
    Ok(())
}

#[cfg(all(test, native))]
mod tests {
    use alloy::{
        eips::eip1559::Eip1559Estimation,
        primitives::{Address, Bytes},
        providers::{Provider, ProviderBuilder, RootProvider},
        transports::mock::Asserter,
    };
    use serde_json::json;

    use super::*;
    use crate::{
        bundler::Pimlico, smart_account::SimpleAccount, user_operation::UserOperationGasLimits,
    };

    #[test]
    fn stub_signature_prefers_request_stub() {
        let (_, provider) = mocked_provider();
        let account = SimpleAccount::new(provider, Address::repeat_byte(0x99), 1);
        let stub = Bytes::from_static(&[0xab; 4]);
        let request = UserOperationRequest::new().with_stub_signature(stub.clone());

        assert_eq!(stub_signature(&account, &request), stub);
    }

    #[tokio::test]
    async fn gas_fees_fills_missing_fees_from_bundler() {
        let (mock, provider) = mocked_provider();
        let bundler = Pimlico::new(provider);
        let estimate = Eip1559Estimation {
            max_fee_per_gas: 100,
            max_priority_fee_per_gas: 10,
        };
        mock.push_success(&json!({ "slow": estimate, "standard": estimate, "fast": estimate }));
        let request = UserOperationRequest::<()>::new().with_max_fee_per_gas(200);

        let fees = gas_fees(&bundler, &request).await.unwrap();

        assert_eq!(fees, (200, 10));
    }

    #[tokio::test]
    async fn fill_gas_limits_estimates_missing_limits() {
        let (mock, provider) = mocked_provider();
        let bundler = Pimlico::new(provider);
        mock.push_success(&UserOperationGasLimits {
            pre_verification_gas: 1,
            verification_gas_limit: 2,
            call_gas_limit: 3,
            paymaster_verification_gas_limit: None,
            paymaster_post_op_gas_limit: None,
        });
        let mut op = SignableUserOperation::new(UserOperation::default(), Address::ZERO, 1);

        fill_gas_limits(&bundler, &mut op, &UserOperationRequest::<()>::new())
            .await
            .unwrap();

        assert_eq!(op.user_op.pre_verification_gas, 1);
        assert_eq!(op.user_op.verification_gas_limit, 2);
        assert_eq!(op.user_op.call_gas_limit, 3);
    }

    fn mocked_provider() -> (Asserter, RootProvider) {
        let mock = Asserter::new();
        let provider = ProviderBuilder::new()
            .connect_mocked_client(mock.clone())
            .root()
            .clone();
        (mock, provider)
    }
}
