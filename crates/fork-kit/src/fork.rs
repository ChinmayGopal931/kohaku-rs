//! Local anvil node.
//!
//! Each submodule extends [`Fork`] with the deployments or services for one protocol.

mod alto;
mod entry_point;
mod railgun;
mod relayer;
mod stealth;
mod tornado;

use alloy::{
    node_bindings::{Anvil, AnvilInstance},
    primitives::{Address, U256},
    providers::{DynProvider, Provider, ProviderBuilder, ext::AnvilApi},
    signers::local::PrivateKeySigner,
};
pub use alto::Alto;
use anyhow::Context;
pub use railgun::{RailgunDeployment, RailgunDeploymentBuilder};
pub use relayer::TornadoRelayer;
use reqwest::Url;
pub use stealth::StealthDeployment;
use tokio::sync::OnceCell;
pub use tornado::{TornadoPool, TornadoPoolBuilder};
use tracing_subscriber::EnvFilter;

/// A local anvil node and the shared resources deployed against it.
pub struct Fork {
    alto: OnceCell<Alto>,
    entry_point: OnceCell<Address>,
    entry_point_v09: OnceCell<Address>,
    provider: DynProvider,
    anvil: AnvilInstance,
}

impl Fork {
    /// Spawns a local anvil instance and sets up `tracing` logging for the test.
    pub async fn spawn() -> Result<Fork, anyhow::Error> {
        tracing_subscriber::fmt()
            .with_env_filter(EnvFilter::from_default_env())
            .with_test_writer()
            .try_init()
            .ok();

        let anvil = tokio::task::spawn_blocking(|| Anvil::new().try_spawn()).await??;
        let wallet = anvil.wallet().context("anvil supplies a dev wallet")?;
        let provider = ProviderBuilder::new()
            .wallet(wallet)
            .connect_http(anvil.endpoint_url())
            .erased();

        Ok(Fork {
            alto: OnceCell::new(),
            entry_point: OnceCell::new(),
            entry_point_v09: OnceCell::new(),
            provider,
            anvil,
        })
    }

    /// A provider whose wallet is the funded anvil dev account at index 0.
    #[must_use]
    pub fn provider(&self) -> DynProvider {
        self.provider.clone()
    }

    #[must_use]
    pub fn chain_id(&self) -> u64 {
        self.anvil.chain_id()
    }

    #[must_use]
    pub fn rpc_url(&self) -> Url {
        self.anvil.endpoint_url()
    }

    #[must_use]
    pub fn ws_url(&self) -> Url {
        self.anvil.ws_endpoint_url()
    }

    /// The funded anvil dev account at `index`. Index 0 is the [`Fork::provider`] wallet.
    pub fn signer(&self, index: usize) -> Result<PrivateKeySigner, anyhow::Error> {
        let key = self
            .anvil
            .nth_key(index)
            .with_context(|| format!("anvil has no dev account at index {index}"))?;
        Ok(PrivateKeySigner::from(key.clone()))
    }

    /// Sets the native balance of `address` to `wei`.
    pub async fn fund(&self, address: Address, wei: U256) -> Result<(), anyhow::Error> {
        self.provider.anvil_set_balance(address, wei).await?;
        Ok(())
    }
}
