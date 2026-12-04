//! ERC-4337 `EntryPoint` v0.8 and `Simple7702Account` deployment.
//!
//! Both contracts are deployed through the deterministic deployer using the CREATECALL blobs
//! from pimlicolabs/alto's
//! [e2e tests](https://github.com/pimlicolabs/alto/blob/main/test/e2e/deploy-contracts/constants.ts).

use alloy::{
    network::TransactionBuilder,
    primitives::{Address, Bytes, address},
    providers::{DynProvider, Provider},
    rpc::types::TransactionRequest,
};

use crate::Fork;

const DETERMINISTIC_DEPLOYER: Address = address!("0x4e59b44847b379578588920ca78fbf26c0b4956c");

const ENTRY_POINT_V08: Address = address!("0x4337084D9E255Ff0702461CF8895CE9E3b5Ff108");
const ENTRY_POINT_V08_CREATECALL: &str =
    include_str!("../../fixtures/entry_point_v08.createcall.hex");

const SIMPLE_7702_ACCOUNT_V08: Address = address!("0xe6Cae83BdE06E4c305530e199D7217f42808555B");
const SIMPLE_7702_ACCOUNT_V08_CREATECALL: &str =
    include_str!("../../fixtures/simple_7702_account_v08.createcall.hex");

impl Fork {
    /// Deploys the ERC-4337 v0.8 `EntryPoint` and the `Simple7702Account` impls.
    ///
    /// Returns the `EntryPoint` address.
    pub async fn entry_point(&self) -> Result<Address, anyhow::Error> {
        self.entry_point
            .get_or_try_init(|| async {
                deploy(&self.provider, ENTRY_POINT_V08_CREATECALL, ENTRY_POINT_V08).await?;
                deploy(
                    &self.provider,
                    SIMPLE_7702_ACCOUNT_V08_CREATECALL,
                    SIMPLE_7702_ACCOUNT_V08,
                )
                .await?;
                Ok(ENTRY_POINT_V08)
            })
            .await
            .copied()
    }
}

async fn deploy(
    provider: &DynProvider,
    createcall: &str,
    expected: Address,
) -> Result<(), anyhow::Error> {
    let data: Bytes = createcall.trim().parse()?;
    provider
        .send_transaction(
            TransactionRequest::default()
                .with_to(DETERMINISTIC_DEPLOYER)
                .with_input(data)
                .with_gas_limit(15_000_000),
        )
        .await?
        .get_receipt()
        .await?;

    anyhow::ensure!(
        !provider.get_code_at(expected).await?.is_empty(),
        "expected contract code at {expected} after deterministic deployment"
    );
    Ok(())
}
