//! Tornado Cash pool and [PrivacyPaymaster](https://github.com/Robert-MacWha/privacy-paymaster)
//! deployment.

use std::pin::Pin;

use alloy::primitives::{Address, U256, address};

use crate::Fork;

mod sol {
    #![allow(clippy::all)]
    #![allow(clippy::pedantic)]

    use alloy::sol;

    sol!(
        #[sol(rpc)]
        Hasher,
        "fixtures/hasher.json"
    );
    sol!(
        #[sol(rpc)]
        Verifier,
        "fixtures/verifier.json"
    );
    sol!(
        #[sol(rpc)]
        ETHTornado,
        "fixtures/eth_tornado.json"
    );
    sol!(
        #[sol(rpc)]
        PrivacyPaymaster,
        "fixtures/privacy_paymaster.json"
    );
}

const MERKLE_TREE_HEIGHT: u32 = 20;

const PAYMASTER_STAKE_WEI: u128 = 10_u128.pow(17);
const PAYMASTER_DEPOSIT_WEI: u128 = 10_u128.pow(17);
const PAYMASTER_UNSTAKE_DELAY_SEC: u32 = 3600;
const PAYMASTER_TWAP_PERIOD_SEC: u32 = 3600;
// The paymaster's swap path is unused by ETH pools.
const PLACEHOLDER_FACTORY: Address = address!("0x0000000000000000000000000000000000000011");
const PLACEHOLDER_WETH: Address = address!("0x0000000000000000000000000000000000000022");

/// A deployed ETH Tornado Cash pool.
#[derive(Debug, Clone)]
pub struct TornadoPool {
    pub address: Address,
    pub denomination_wei: u128,
    pub paymaster: Option<Address>,
}

/// Deploys a [`TornadoPool`] when awaited.
pub struct TornadoPoolBuilder<'a> {
    fork: &'a Fork,
    denomination_wei: u128,
    with_paymaster: bool,
}

impl Fork {
    /// Deploys a fresh ETH Tornado Cash pool with a denomination of `denomination_wei`.
    #[must_use]
    pub fn tornado_pool(&self, denomination_wei: u128) -> TornadoPoolBuilder<'_> {
        TornadoPoolBuilder {
            fork: self,
            denomination_wei,
            with_paymaster: false,
        }
    }
}

impl TornadoPoolBuilder<'_> {
    /// Deploys and stakes a `PrivacyPaymaster` that allows this pool.
    #[must_use]
    pub fn with_paymaster(mut self) -> Self {
        self.with_paymaster = true;
        self
    }

    async fn deploy(self) -> Result<TornadoPool, anyhow::Error> {
        let provider = &self.fork.provider;
        let hasher = sol::Hasher::deploy(provider).await?;
        let verifier = sol::Verifier::deploy(provider).await?;
        let pool = sol::ETHTornado::deploy(
            provider,
            *verifier.address(),
            *hasher.address(),
            U256::from(self.denomination_wei),
            MERKLE_TREE_HEIGHT,
        )
        .await?;

        let paymaster = if self.with_paymaster {
            Some(self.deploy_paymaster(*pool.address()).await?)
        } else {
            None
        };

        Ok(TornadoPool {
            address: *pool.address(),
            denomination_wei: self.denomination_wei,
            paymaster,
        })
    }

    async fn deploy_paymaster(&self, pool: Address) -> Result<Address, anyhow::Error> {
        let entry_point = self.fork.entry_point().await?;
        let paymaster = sol::PrivacyPaymaster::deploy(
            &self.fork.provider,
            entry_point,
            PLACEHOLDER_FACTORY,
            PLACEHOLDER_WETH,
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
        paymaster
            .setInstance(pool, true)
            .send()
            .await?
            .watch()
            .await?;

        Ok(*paymaster.address())
    }
}

impl<'a> IntoFuture for TornadoPoolBuilder<'a> {
    type Output = Result<TornadoPool, anyhow::Error>;
    type IntoFuture = Pin<Box<dyn Future<Output = Self::Output> + Send + 'a>>;

    fn into_future(self) -> Self::IntoFuture {
        Box::pin(self.deploy())
    }
}
