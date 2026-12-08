use std::borrow::Cow;

use alloy::{
    primitives::B256,
    providers::{Provider, RootProvider},
    transports::{TransportError, TransportResult},
};
use web_time::{Duration, Instant};

use crate::node::FrameTransactionReceipt;

/// A submitted frame transaction awaiting inclusion.
#[derive(Debug, Clone)]
pub struct PendingFrameTransaction {
    root: RootProvider,
    hash: B256,
    poll_interval: Duration,
    timeout: Duration,
}

#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum PendingFrameTransactionError {
    #[error(transparent)]
    Transport(#[from] TransportError),
    #[error("Frame transaction {0:?} was not included before the timeout")]
    Timeout(B256),
}

impl PendingFrameTransaction {
    #[must_use]
    pub fn new(root: RootProvider, hash: B256) -> Self {
        Self {
            root,
            hash,
            poll_interval: Duration::from_secs(6),
            timeout: Duration::from_secs(60),
        }
    }

    /// The submitted transaction's hash.
    #[must_use]
    pub fn hash(&self) -> B256 {
        self.hash
    }

    #[must_use]
    pub fn with_poll_interval(mut self, poll_interval: Duration) -> Self {
        self.poll_interval = poll_interval;
        self
    }

    #[must_use]
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Polls until the transaction is included and returns its receipt.
    ///
    /// # Errors
    /// Returns an error if a receipt request fails or the timeout elapses first.
    pub async fn get_receipt(
        self,
    ) -> Result<FrameTransactionReceipt, PendingFrameTransactionError> {
        let start = Instant::now();
        while start.elapsed() < self.timeout {
            if let Some(receipt) = self.poll().await? {
                return Ok(receipt);
            }
            sleep(self.poll_interval).await;
        }

        Err(PendingFrameTransactionError::Timeout(self.hash))
    }

    async fn poll(&self) -> TransportResult<Option<FrameTransactionReceipt>> {
        self.root
            .raw_request(Cow::Borrowed("eth_getTransactionReceipt"), (self.hash,))
            .await
    }
}

#[cfg(native)]
async fn sleep(duration: Duration) {
    tokio::time::sleep(duration).await;
}

#[cfg(wasm)]
async fn sleep(duration: Duration) {
    gloo_timers::future::sleep(duration).await;
}
