//! Railgun deployment.

use std::pin::Pin;

use alloy::{
    primitives::{Address, B256, Bytes, U256, address},
    providers::{DynProvider, ext::AnvilApi},
};
use serde::Deserialize;

use crate::Fork;

mod sol {
    #![allow(clippy::all)]
    #![allow(clippy::pedantic)]

    use alloy::sol;

    // https://etherscan.io/address/0xD662C4B1F22AcEb0BEaCdf3A493De6f478686A0C#code
    sol!(
        #[sol(rpc, extra_derives(serde::Deserialize))]
        RailgunSmartWallet,
        "fixtures/railgun/smart_wallet.json"
    );
    sol!(
        #[sol(rpc)]
        RelayAdapt,
        "fixtures/railgun/relay_adapt.json"
    );
    sol!(
        #[sol(rpc)]
        WETH9,
        "fixtures/railgun/weth9.json"
    );
    //? Railgun still uses the adapter-based paymaster.
    sol!(
        #[sol(rpc)]
        RailgunPrivacyPaymaster,
        "fixtures/railgun/privacy_paymaster.json"
    );
    // https://etherscan.io/address/0xD73A1dE75B1D4A3aF1D9f664fBcFA327bD2Cd59d#code
    sol!(
        #[sol(rpc)]
        RailgunFeeAdapter,
        "fixtures/railgun/fee_adapter.json"
    );
}

// The smart wallet bytecode is the mainnet implementation
// (0xD662C4B1F22AcEb0BEaCdf3A493De6f478686A0C), which is linked against the mainnet Poseidon
// libraries. Their runtime code is placed at the same addresses rather than relinking.
const POSEIDON_T3: Address = address!("0xf5fe83643dd42d408c19b938866fa441c6c52563");
const POSEIDON_T4: Address = address!("0xafd3fc0396f793b35e433bbe0e1160329bf0abd3");
const POSEIDON_T3_RUNTIME: &str = include_str!("../../fixtures/railgun/poseidon_t3.runtime.hex");
const POSEIDON_T4_RUNTIME: &str = include_str!("../../fixtures/railgun/poseidon_t4.runtime.hex");

// Verification keys read from the mainnet smart wallet's `getVerificationKey`.
const VKEYS: &str = include_str!("../../fixtures/railgun/vkeys.json");

const FEE_BPS: u16 = 25;

const PAYMASTER_STAKE_WEI: u128 = 10_u128.pow(17);
const PAYMASTER_DEPOSIT_WEI: u128 = 10_u128.pow(17);
const PAYMASTER_UNSTAKE_DELAY_SEC: u32 = 3600;
const PAYMASTER_TWAP_PERIOD_SEC: u32 = 3600;

/// Deploys a [`RailgunDeployment`] when awaited.
pub struct RailgunDeploymentBuilder<'a> {
    fork: &'a Fork,
    paymaster_master_public_key: Option<B256>,
}

/// A deployed Railgun smart wallet and its supporting contracts.
#[derive(Debug, Clone)]
pub struct RailgunDeployment {
    pub smart_wallet: Address,
    pub relay_adapt: Address,
    pub weth: Address,
    /// Shield and unshield fee in basis points.
    pub fee_bps: u16,
    /// The `PrivacyPaymaster`, if one was deployed.
    pub paymaster: Option<Address>,
    /// The `RailgunFeeAdapter` approved on [`RailgunDeployment::paymaster`], if one was deployed.
    pub fee_adapter: Option<Address>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct VKeyFixture {
    nullifiers: u8,
    commitments: u8,
    contract_v_key: sol::RailgunSmartWallet::VerifyingKey,
}

impl Fork {
    /// Deploys a fresh Railgun smart wallet, relay adapt, and WETH9.
    #[must_use]
    pub fn railgun(&self) -> RailgunDeploymentBuilder<'_> {
        RailgunDeploymentBuilder {
            fork: self,
            paymaster_master_public_key: None,
        }
    }
}

impl RailgunDeploymentBuilder<'_> {
    /// Also deploys and stakes a `PrivacyPaymaster` and a `RailgunFeeAdapter`.
    ///
    /// Pays fees to `master_public_key`.
    #[must_use]
    pub fn with_paymaster(mut self, master_public_key: B256) -> Self {
        self.paymaster_master_public_key = Some(master_public_key);
        self
    }

    async fn deploy(self) -> Result<RailgunDeployment, anyhow::Error> {
        let provider = &self.fork.provider;
        provider
            .anvil_set_code(POSEIDON_T3, POSEIDON_T3_RUNTIME.trim().parse::<Bytes>()?)
            .await?;
        provider
            .anvil_set_code(POSEIDON_T4, POSEIDON_T4_RUNTIME.trim().parse::<Bytes>()?)
            .await?;

        let receipt = sol::RailgunSmartWallet::deploy_builder(provider)
            .send()
            .await?
            .get_receipt()
            .await?;
        let deployer = receipt.from;
        let wallet_address = receipt
            .contract_address
            .ok_or_else(|| anyhow::anyhow!("smart wallet deploy returned no contract address"))?;
        let wallet = sol::RailgunSmartWallet::new(wallet_address, provider);

        wallet
            .initializeRailgunLogic(
                deployer,
                FEE_BPS.try_into()?,
                FEE_BPS.try_into()?,
                U256::from(FEE_BPS),
                deployer,
            )
            .send()
            .await?
            .get_receipt()
            .await?;
        set_verification_keys(&wallet).await?;

        let weth = sol::WETH9::deploy(provider).await?;
        let relay_adapt =
            sol::RelayAdapt::deploy(provider, wallet_address, *weth.address()).await?;

        let mut deployment = RailgunDeployment {
            smart_wallet: wallet_address,
            relay_adapt: *relay_adapt.address(),
            weth: *weth.address(),
            fee_bps: FEE_BPS,
            paymaster: None,
            fee_adapter: None,
        };

        if let Some(master_public_key) = self.paymaster_master_public_key {
            let (paymaster, fee_adapter) = self
                .deploy_paymaster(&deployment, master_public_key)
                .await?;
            deployment.paymaster = Some(paymaster);
            deployment.fee_adapter = Some(fee_adapter);
        }
        Ok(deployment)
    }

    /// Returns the paymaster and fee adapter addresses.
    async fn deploy_paymaster(
        &self,
        deployment: &RailgunDeployment,
        master_public_key: B256,
    ) -> Result<(Address, Address), anyhow::Error> {
        let provider = &self.fork.provider;
        let entry_point = self.fork.entry_point().await?;
        let paymaster = sol::RailgunPrivacyPaymaster::deploy(
            provider,
            entry_point,
            Address::ZERO,
            deployment.weth,
            PAYMASTER_TWAP_PERIOD_SEC,
        )
        .await?;

        paymaster
            .deposit()
            .value(U256::from(PAYMASTER_DEPOSIT_WEI))
            .send()
            .await?
            .watch()
            .await?;
        paymaster
            .addStake(PAYMASTER_UNSTAKE_DELAY_SEC)
            .value(U256::from(PAYMASTER_STAKE_WEI))
            .send()
            .await?
            .watch()
            .await?;

        let adapter =
            sol::RailgunFeeAdapter::deploy(provider, deployment.smart_wallet, master_public_key)
                .await?;
        paymaster
            .setApprovedAdapter(*adapter.address(), true)
            .send()
            .await?
            .get_receipt()
            .await?;

        Ok((*paymaster.address(), *adapter.address()))
    }
}

impl<'a> IntoFuture for RailgunDeploymentBuilder<'a> {
    type Output = Result<RailgunDeployment, anyhow::Error>;
    type IntoFuture = Pin<Box<dyn Future<Output = Self::Output> + Send + 'a>>;

    fn into_future(self) -> Self::IntoFuture {
        Box::pin(self.deploy())
    }
}

async fn set_verification_keys(
    wallet: &sol::RailgunSmartWallet::RailgunSmartWalletInstance<&DynProvider>,
) -> Result<(), anyhow::Error> {
    let vkeys: Vec<VKeyFixture> = serde_json::from_str(VKEYS)?;
    for vkey in vkeys {
        wallet
            .setVerificationKey(
                U256::from(vkey.nullifiers),
                U256::from(vkey.commitments),
                vkey.contract_v_key,
            )
            .send()
            .await?
            .get_receipt()
            .await?;
    }
    Ok(())
}
