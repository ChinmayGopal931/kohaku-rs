//! ERC-5564 announcer and ERC-6538 registry deployment.

use alloy::{
    primitives::{Address, Bytes, address},
    providers::ext::AnvilApi,
};

use crate::Fork;

const ERC_5564_ANNOUNCER: Address = address!("0x55649E01B5Df198D18D95b5cc5051630cfD45564");
const ERC_6538_REGISTRY: Address = address!("0x6538E6bf4B0eBd30A8Ea093027Ac2422ce5d6538");
const ERC_5564_ANNOUNCER_RUNTIME: &str =
    include_str!("../../fixtures/stealth/erc5564_announcer.runtime.hex");
const ERC_6538_REGISTRY_RUNTIME: &str =
    include_str!("../../fixtures/stealth/erc6538_registry.runtime.hex");

/// The deployed stealth address contracts.
#[derive(Debug, Clone)]
pub struct StealthDeployment {
    pub announcer: Address,
    pub registry: Address,
}

impl Fork {
    /// Places the ERC-5564 announcer and ERC-6538 registry at their canonical addresses.
    pub async fn stealth(&self) -> Result<StealthDeployment, anyhow::Error> {
        self.provider
            .anvil_set_code(
                ERC_5564_ANNOUNCER,
                ERC_5564_ANNOUNCER_RUNTIME.trim().parse::<Bytes>()?,
            )
            .await?;
        self.provider
            .anvil_set_code(
                ERC_6538_REGISTRY,
                ERC_6538_REGISTRY_RUNTIME.trim().parse::<Bytes>()?,
            )
            .await?;

        Ok(StealthDeployment {
            announcer: ERC_5564_ANNOUNCER,
            registry: ERC_6538_REGISTRY,
        })
    }
}
