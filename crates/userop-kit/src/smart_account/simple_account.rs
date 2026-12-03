//! SimpleAccount v0.8 accounts deployed directly or through SimpleAccountFactory.

use alloy::{
    primitives::{Address, Bytes, U256},
    providers::Provider,
};
use alloy_sol_types::SolCall;

use crate::{
    abis::simple_account_factory::SimpleAccountFactory,
    entry_point::ENTRY_POINT_08,
    smart_account::{
        AccountInit, Call, ECDSA_STUB_SIGNATURE, SmartAccount, SmartAccountError,
        shared::{encode_execute_batch, entry_point_nonce},
    },
};

/// A SimpleAccount implementation for the v0.8 EntryPoint.
#[derive(Debug, Clone)]
pub struct SimpleAccount<P: Provider> {
    provider: P,
    address: Address,
    chain_id: u64,
    deployment: Option<(Address, Bytes)>,
}

impl<P: Provider> SimpleAccount<P> {
    /// Uses an account already deployed at `address`.
    pub fn new(provider: P, address: Address, chain_id: u64) -> Self {
        Self {
            provider,
            address,
            chain_id,
            deployment: None,
        }
    }

    /// Resolves an account address from a SimpleAccount v0.8 factory.
    ///
    /// Includes `createAccount(owner, salt)` during initialization while the
    /// resolved address has no code.
    ///
    /// # Errors
    /// Returns an error if the factory address lookup fails or cannot be decoded.
    pub async fn from_factory(
        provider: P,
        factory: Address,
        owner: Address,
        salt: U256,
        chain_id: u64,
    ) -> Result<Self, SmartAccountError> {
        let address = SimpleAccountFactory::new(factory, &provider)
            .getAddress(owner, salt)
            .call()
            .await?;
        let data = SimpleAccountFactory::createAccountCall::new((owner, salt))
            .abi_encode()
            .into();

        Ok(Self {
            provider,
            address,
            chain_id,
            deployment: Some((factory, data)),
        })
    }
}

#[cfg_attr(native, async_trait::async_trait)]
#[cfg_attr(wasm, async_trait::async_trait(?Send))]
impl<P: Provider> SmartAccount for SimpleAccount<P> {
    type Call = Call;

    fn address(&self) -> Address {
        self.address
    }

    fn entry_point(&self) -> Address {
        ENTRY_POINT_08
    }

    fn chain_id(&self) -> u64 {
        self.chain_id
    }

    async fn nonce(&self) -> Result<U256, SmartAccountError> {
        entry_point_nonce(&self.provider, ENTRY_POINT_08, self.address).await
    }

    async fn init(&self) -> Result<AccountInit, SmartAccountError> {
        let Some((factory, data)) = &self.deployment else {
            return Ok(AccountInit::None);
        };

        if self.provider.get_code_at(self.address).await?.is_empty() {
            Ok(AccountInit::Factory {
                factory: *factory,
                data: data.clone(),
            })
        } else {
            Ok(AccountInit::None)
        }
    }

    fn stub_signature(&self) -> Bytes {
        ECDSA_STUB_SIGNATURE.clone()
    }

    fn encode_calls(calls: &[Self::Call]) -> Bytes {
        encode_execute_batch(calls)
    }
}

#[cfg(all(test, native))]
mod tests {
    use alloy::{providers::ProviderBuilder, sol_types::SolValue, transports::mock::Asserter};

    use super::*;
    #[tokio::test]
    async fn from_factory_resolves_address_from_factory() {
        let mock = Asserter::new();
        let provider = ProviderBuilder::new().connect_mocked_client(mock.clone());
        let expected = Address::repeat_byte(0x99);
        mock.push_success(&Bytes::from(expected.abi_encode()));

        let account = SimpleAccount::from_factory(
            provider,
            Address::repeat_byte(0x88),
            Address::repeat_byte(0x44),
            U256::from(3),
            1,
        )
        .await
        .unwrap();

        assert_eq!(account.address(), expected);
    }

    #[tokio::test]
    async fn init_returns_factory_deployment_when_no_code() {
        let mock = Asserter::new();
        let provider = ProviderBuilder::new().connect_mocked_client(mock.clone());
        let factory = Address::repeat_byte(0x88);
        let owner = Address::repeat_byte(0x44);
        let salt = U256::from(3);
        mock.push_success(&Bytes::from(Address::repeat_byte(0x99).abi_encode()));
        let account = SimpleAccount::from_factory(provider, factory, owner, salt, 1)
            .await
            .unwrap();
        mock.push_success(&Bytes::new());

        let AccountInit::Factory {
            factory: actual_factory,
            data,
        } = account.init().await.unwrap()
        else {
            panic!("Expected account deployment");
        };
        let call = SimpleAccountFactory::createAccountCall::abi_decode(&data).unwrap();
        assert_eq!(actual_factory, factory);
        assert_eq!((call.owner, call.salt), (owner, salt));
    }

    #[tokio::test]
    async fn init_returns_none_when_code_exists() {
        let mock = Asserter::new();
        let provider = ProviderBuilder::new().connect_mocked_client(mock.clone());
        mock.push_success(&Bytes::from(Address::repeat_byte(0x99).abi_encode()));
        let account = SimpleAccount::from_factory(
            provider,
            Address::repeat_byte(0x88),
            Address::repeat_byte(0x44),
            U256::ZERO,
            1,
        )
        .await
        .unwrap();
        mock.push_success(&Bytes::from_static(&[0x60, 0x00]));

        assert!(matches!(account.init().await.unwrap(), AccountInit::None));
    }
}
