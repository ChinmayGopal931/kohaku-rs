use alloy::{
    primitives::{Address, Bytes, U256, aliases::U192},
    providers::Provider,
};
use alloy_sol_types::SolCall;

use crate::{
    abis::{base_account::BaseAccount, entry_point::EntryPoint},
    smart_account::{AccountInit, Call, SmartAccountError},
};

const DELEGATION_PREFIX: [u8; 3] = [0xef, 0x01, 0x00];

/// Reads `sender`'s key-0 nonce from `entry_point`.
pub async fn entry_point_nonce<P: Provider>(
    provider: &P,
    entry_point: Address,
    sender: Address,
) -> Result<U256, SmartAccountError> {
    Ok(EntryPoint::new(entry_point, provider)
        .getNonce(sender, U192::ZERO)
        .call()
        .await?)
}

/// Encodes `calls` as `executeBatch(Call[])`, or empty calldata when there are none.
pub fn encode_execute_batch(calls: &[Call]) -> Bytes {
    if calls.is_empty() {
        // If no calls, return empty data to save gas.
        return Bytes::new();
    }

    let calls = calls
        .iter()
        .map(|call| BaseAccount::Call {
            target: call.to,
            value: call.value,
            data: call.data.clone(),
        })
        .collect();

    BaseAccount::executeBatchCall::new((calls,))
        .abi_encode()
        .into()
}

/// Returns the factory deployment for `address` while it has no code.
///
/// Returns [`AccountInit::None`] without reading the chain when `deployment` is `None`.
pub async fn factory_init<P: Provider>(
    provider: &P,
    address: Address,
    deployment: Option<&(Address, Bytes)>,
) -> Result<AccountInit, SmartAccountError> {
    let Some((factory, data)) = deployment else {
        return Ok(AccountInit::None);
    };

    if provider.get_code_at(address).await?.is_empty() {
        Ok(AccountInit::Factory {
            factory: *factory,
            data: data.clone(),
        })
    } else {
        Ok(AccountInit::None)
    }
}

/// Returns the EOA `account`'s authorization address.
///
/// Returns None if `account` is not 7702-delegated.
pub async fn account_authorization<P: Provider>(
    provider: &P,
    address: Address,
) -> Result<Option<Address>, SmartAccountError> {
    let code = provider.get_code_at(address).await?;

    if code.len() == DELEGATION_PREFIX.len() + Address::len_bytes()
        && code.starts_with(&DELEGATION_PREFIX)
    {
        Ok(Some(Address::from_slice(&code[DELEGATION_PREFIX.len()..])))
    } else {
        Ok(None)
    }
}
