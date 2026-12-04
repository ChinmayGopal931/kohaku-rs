//! Tornado Cash relayer process management.

use std::{process::Stdio, time::Duration};

use alloy::{
    primitives::{Address, U256},
    providers::ext::AnvilApi,
    signers::local::PrivateKeySigner,
};
use anyhow::{Context, bail};
use reqwest::Url;
use tokio::{
    process::{Child, Command},
    time::timeout,
};

use crate::{Fork, TornadoPool, process::forward_lines};

mod sol {
    #![allow(clippy::all)]
    #![allow(clippy::pedantic)]

    alloy::sol!(
        #[sol(rpc)]
        TornadoProxyLight,
        "fixtures/tornado_proxy_light.json"
    );
}

const DEFAULT_PORT: u16 = 8000;
const MAX_START_ATTEMPTS: u16 = 20;
const READY_TIMEOUT: Duration = Duration::from_secs(30);
const READY_POLL_INTERVAL: Duration = Duration::from_millis(200);
const PREFUND_WEI: u128 = 1_000 * 10_u128.pow(18);
const ETH_DECIMALS: u8 = 18;
const BLOCK_TIME_SEC: u64 = 1;

/// A running Tornado Cash relayer stack. Killed on drop.
pub struct TornadoRelayer {
    _redis: Child,
    _server: Child,
    _worker: Child,
    url: Url,
}

struct RelayerArgs {
    chain_id: u64,
    http_rpc_url: Url,
    ws_rpc_url: Url,
    pool_address: Address,
    /// Decimal denomination, e.g. "0.1".
    pool_amount: String,
    proxy_address: Address,
    private_key: String,
    reward_account: Address,
}

impl Fork {
    /// Deploys a `TornadoProxyLight` and starts a relayer serving `pool`.
    ///
    /// Switches the fork from automine to mining a block every second. Required
    /// because the relayer waits for confirmations which would never arrive under
    /// automine.
    pub async fn tornado_relayer(
        &self,
        pool: &TornadoPool,
    ) -> Result<TornadoRelayer, anyhow::Error> {
        let proxy = sol::TornadoProxyLight::deploy(&self.provider).await?;
        self.provider
            .anvil_set_interval_mining(BLOCK_TIME_SEC)
            .await?;

        let signer = PrivateKeySigner::random();
        self.fund(signer.address(), U256::from(PREFUND_WEI)).await?;

        let args = RelayerArgs {
            chain_id: self.chain_id(),
            http_rpc_url: self.rpc_url(),
            ws_rpc_url: self.ws_url(),
            pool_address: pool.address,
            pool_amount: format_ether(pool.denomination_wei),
            proxy_address: *proxy.address(),
            private_key: hex_key(&signer),
            reward_account: PrivateKeySigner::random().address(),
        };

        for attempt in 1..=MAX_START_ATTEMPTS {
            //? Relayer uses `port + 1` for redis.
            let port = DEFAULT_PORT + 2 * (attempt - 1);
            match args.try_spawn(port).await {
                Ok(relayer) => return Ok(relayer),
                Err(err) => tracing::warn!(
                    "relayer failed to start on port {port} (attempt {attempt}/{MAX_START_ATTEMPTS}): {err}"
                ),
            }
        }

        bail!("failed to start relayer after {MAX_START_ATTEMPTS} attempts")
    }
}

impl TornadoRelayer {
    #[must_use]
    pub fn url(&self) -> &Url {
        &self.url
    }
}

impl RelayerArgs {
    async fn try_spawn(&self, port: u16) -> Result<TornadoRelayer, anyhow::Error> {
        let redis_port = port + 1;
        let redis = Command::new("redis-server")
            .arg("--port")
            .arg(redis_port.to_string())
            .arg("--save")
            .arg("")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()?;
        timeout(READY_TIMEOUT, wait_for_redis(redis_port))
            .await
            .with_context(|| format!("timed out waiting for redis-server on port {redis_port}"))?;

        let envs = self.envs(port, &format!("redis://127.0.0.1:{redis_port}"));
        let server = spawn_logged("tornado-relayer-server", &envs)?;
        let worker = spawn_logged("tornado-relayer-worker", &envs)?;

        let url: Url = format!("http://127.0.0.1:{port}").parse()?;
        timeout(READY_TIMEOUT, wait_ready(&url))
            .await
            .with_context(|| format!("timed out waiting for relayer server on port {port}"))??;

        Ok(TornadoRelayer {
            _redis: redis,
            _server: server,
            _worker: worker,
            url,
        })
    }

    fn envs(&self, port: u16, redis_url: &str) -> Vec<(&'static str, String)> {
        vec![
            ("NET_ID", self.chain_id.to_string()),
            ("HTTP_RPC_URL", self.http_rpc_url.to_string()),
            ("WS_RPC_URL", self.ws_rpc_url.to_string()),
            ("ORACLE_RPC_URL", self.http_rpc_url.to_string()),
            ("REDIS_URL", redis_url.to_string()),
            ("PRIVATE_KEY", self.private_key.clone()),
            ("REWARD_ACCOUNT", self.reward_account.to_string()),
            ("REGULAR_TORNADO_WITHDRAW_FEE", "0.05".into()),
            ("MINING_SERVICE_FEE", "0.05".into()),
            ("CONFIRMATIONS", "1".into()),
            ("MAX_GAS_PRICE", "1000".into()),
            ("BASE_FEE_RESERVE_PERCENTAGE", "25".into()),
            ("APP_PORT", port.to_string()),
            ("LOCAL_POOL_ADDRESS", self.pool_address.to_string()),
            ("LOCAL_POOL_SYMBOL", "ETH".into()),
            ("LOCAL_POOL_AMOUNT", self.pool_amount.clone()),
            ("LOCAL_POOL_DECIMALS", ETH_DECIMALS.to_string()),
            ("LOCAL_PROXY_ADDRESS", self.proxy_address.to_string()),
        ]
    }
}

fn spawn_logged(program: &'static str, envs: &[(&str, String)]) -> Result<Child, anyhow::Error> {
    let mut child = Command::new(program)
        .envs(envs.iter().map(|(k, v)| (k, v)))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()?;
    let stdout = child.stdout.take().context("stdout was piped")?;
    let stderr = child.stderr.take().context("stderr was piped")?;
    tokio::spawn(forward_lines(stdout, program));
    tokio::spawn(forward_lines(stderr, program));
    Ok(child)
}

/// Polls `redis_port` until a TCP connection succeeds.
async fn wait_for_redis(redis_port: u16) {
    while tokio::net::TcpStream::connect(("127.0.0.1", redis_port))
        .await
        .is_err()
    {
        tokio::time::sleep(READY_POLL_INTERVAL).await;
    }
}

/// Polls the relayer's `/v1/status` endpoint until it responds successfully.
async fn wait_ready(url: &Url) -> Result<(), anyhow::Error> {
    let client = reqwest::Client::new();
    let status_url = url.join("v1/status")?;
    loop {
        let response = client.get(status_url.clone()).send().await;
        if response.is_ok_and(|r| r.status().is_success()) {
            return Ok(());
        }
        tokio::time::sleep(READY_POLL_INTERVAL).await;
    }
}

/// The relayer expects the key without a `0x` prefix.
fn hex_key(signer: &PrivateKeySigner) -> String {
    format!("{:x}", signer.to_bytes())
}

/// Formats `wei` as a decimal ETH amount with trailing zeros trimmed, e.g. "0.1".
fn format_ether(wei: u128) -> String {
    let formatted = alloy::primitives::utils::format_ether(wei);
    formatted
        .trim_end_matches('0')
        .trim_end_matches('.')
        .to_owned()
}
