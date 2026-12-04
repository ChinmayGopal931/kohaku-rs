//! [`alto`](https://github.com/pimlicolabs/alto) 4337 bundler process management.

use std::{process::Stdio, time::Duration};

use alloy::{
    primitives::{Address, U256},
    signers::local::PrivateKeySigner,
};
use anyhow::{Context, bail};
use reqwest::Url;
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, BufReader},
    process::{Child, Command},
    sync::oneshot,
    time::timeout,
};

use crate::{Fork, process::forward_lines};

const DEFAULT_PORT: u16 = 3000;
const MAX_START_ATTEMPTS: u16 = 20;
const READY_TIMEOUT: Duration = Duration::from_secs(30);
const READY_LOG_MARKER: &str = "Server listening at";
const PREFUND_WEI: u128 = 1_000 * 10_u128.pow(18);

/// A running alto bundler connected to a [`Fork`]. Killed on drop.
pub struct Alto {
    _child: Child,
    url: Url,
    entry_point: Address,
}

struct AltoArgs {
    rpc_url: Url,
    entry_point: Address,
    executor_key: String,
    utility_key: String,
}

impl Fork {
    /// Starts alto against this fork, deploying the `EntryPoint` if needed.
    pub async fn alto(&self) -> Result<&Alto, anyhow::Error> {
        self.alto.get_or_try_init(|| self.spawn_alto()).await
    }

    async fn spawn_alto(&self) -> Result<Alto, anyhow::Error> {
        let entry_point = self.entry_point().await?;
        let executor = PrivateKeySigner::random();
        let utility = PrivateKeySigner::random();
        for signer in [&executor, &utility] {
            self.fund(signer.address(), U256::from(PREFUND_WEI)).await?;
        }

        let args = AltoArgs {
            rpc_url: self.rpc_url(),
            entry_point,
            executor_key: format!("{:#x}", executor.to_bytes()),
            utility_key: format!("{:#x}", utility.to_bytes()),
        };

        for attempt in 1..=MAX_START_ATTEMPTS {
            let port = DEFAULT_PORT + attempt - 1;
            match args.try_spawn(port).await {
                Ok(alto) => return Ok(alto),
                Err(err) => tracing::warn!(
                    "alto failed to start on port {port} (attempt {attempt}/{MAX_START_ATTEMPTS}): {err}"
                ),
            }
        }

        bail!("failed to start alto after {MAX_START_ATTEMPTS} attempts")
    }
}

impl Alto {
    #[must_use]
    pub fn url(&self) -> &Url {
        &self.url
    }

    #[must_use]
    pub fn entry_point(&self) -> Address {
        self.entry_point
    }
}

impl AltoArgs {
    async fn try_spawn(&self, port: u16) -> Result<Alto, anyhow::Error> {
        let mut child = Command::new("alto")
            .arg("--rpc-url")
            .arg(self.rpc_url.as_str())
            .arg("--entrypoints")
            .arg(self.entry_point.to_string())
            .arg("--executor-private-keys")
            .arg(&self.executor_key)
            .arg("--utility-private-key")
            .arg(&self.utility_key)
            .arg("--port")
            .arg(port.to_string())
            .arg("--safe-mode")
            .arg("false")
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()?;

        let stdout = child.stdout.take().context("alto stdout was piped")?;
        let stderr = child.stderr.take().context("alto stderr was piped")?;
        tokio::spawn(forward_lines(stderr, "alto[stderr]"));

        let (ready_tx, ready_rx) = oneshot::channel();
        tokio::spawn(forward_lines_until_marker(
            stdout,
            "alto[stdout]",
            READY_LOG_MARKER,
            ready_tx,
        ));

        match timeout(READY_TIMEOUT, ready_rx).await {
            Ok(Ok(())) => Ok(Alto {
                _child: child,
                url: format!("http://127.0.0.1:{port}").parse()?,
                entry_point: self.entry_point,
            }),
            Ok(Err(_)) => bail!("alto exited before printing \"{READY_LOG_MARKER}\""),
            Err(_) => bail!("timed out waiting for alto to start on port {port}"),
        }
    }
}

/// Forwards every line from `stdout` to `tracing` for as long as the process runs.
///
/// Fires `ready_tx` the first time a line contains `marker` (alto logs this once its HTTP server
/// has bound).
async fn forward_lines_until_marker(
    stdout: impl AsyncRead + Unpin,
    label: &'static str,
    marker: &str,
    ready_tx: oneshot::Sender<()>,
) {
    let mut ready_tx = Some(ready_tx);
    let mut lines = BufReader::new(stdout).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        tracing::info!("{label}: {line}");
        if let Some(tx) = ready_tx.take_if(|_| line.contains(marker)) {
            let _ = tx.send(());
        }
    }
}
