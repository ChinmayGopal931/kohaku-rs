//! Pimlico-specific bundler methods.

use std::borrow::Cow;

use alloy::{
    eips::eip1559::Eip1559Estimation,
    providers::{Provider, RootProvider},
    rpc::client::NoParams,
    transports::TransportResult,
};
use serde::Deserialize;

use crate::bundler::Bundler;

/// Pimlico bundler implementation.
///
/// Pimlico's bundler service runs the [alto bundler](https://github.com/pimlicolabs/alto)
/// under the hood.
#[derive(Debug, Clone)]
pub struct Pimlico {
    client: RootProvider,
    speed: PimlicoSpeed,
}

/// Gas prices Pimlico accepts, by inclusion speed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct PimlicoGasPrice {
    pub slow: Eip1559Estimation,
    pub standard: Eip1559Estimation,
    pub fast: Eip1559Estimation,
}

/// Pimlico bundler speed options.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PimlicoSpeed {
    Slow,
    Standard,
    Fast,
}

impl Pimlico {
    pub fn new(client: RootProvider) -> Self {
        Self {
            client,
            speed: PimlicoSpeed::Standard,
        }
    }

    /// Sets the speed option for this instance.
    pub fn with_speed(mut self, speed: PimlicoSpeed) -> Self {
        self.speed = speed;
        self
    }

    /// Fetches the current gas prices from Pimlico's bundler.
    pub async fn gas_prices(&self) -> TransportResult<PimlicoGasPrice> {
        self.client
            .raw_request(
                Cow::Borrowed("pimlico_getUserOperationGasPrice"),
                NoParams::default(),
            )
            .await
    }
}

#[cfg_attr(native, async_trait::async_trait)]
#[cfg_attr(wasm, async_trait::async_trait(?Send))]
impl Bundler for Pimlico {
    fn root(&self) -> &RootProvider {
        self.client.root()
    }

    async fn gas_price(&self) -> TransportResult<Eip1559Estimation> {
        let gas_prices = self.gas_prices().await?;
        Ok(match self.speed {
            PimlicoSpeed::Slow => gas_prices.slow,
            PimlicoSpeed::Standard => gas_prices.standard,
            PimlicoSpeed::Fast => gas_prices.fast,
        })
    }
}
