//! reth's frame transaction methods.

use std::borrow::Cow;

use alloy::{
    primitives::{Address, B256, Bytes, U256},
    providers::{Provider, RootProvider},
    transports::{TransportErrorKind, TransportResult},
};
use serde::{Deserialize, Serialize};

use crate::{
    constants::{FRAME_TX_TYPE, PROOF_CLAIM_LENGTH},
    node::{FrameNode, FrameStatus, SimulatedFrame, Simulation},
    proof::ProtocolVerifier,
    tx::{Frame, FrameLimits, FrameTransaction},
};

/// The frame transaction methods of reth's Bogota devnet builds.
///
/// Gas limits come from `eth_fillTransaction`, which keeps the limits a request declares and
/// fills the ones it omits, and simulation from `eth_simulateFrameTransaction`. Neither is in a
/// release or in the execution APIs yet.
///
/// reth only estimates a transaction whose proof frames all target protocol verifiers.
#[derive(Debug, Clone)]
pub struct Reth {
    client: RootProvider,
}

/// An `eth_fillTransaction` request for the gas limits a transaction's frames do not declare.
///
/// It names no fees, so that no fee budget bounds the estimate.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct FillRequest {
    #[serde(rename = "type", with = "alloy::serde::quantity")]
    transaction_type: u8,
    #[serde(with = "alloy::serde::quantity")]
    chain_id: u64,
    #[serde(with = "alloy::serde::quantity")]
    nonce: u64,
    nonce_keys: [U256; 0],
    from: Address,
    frames: Vec<FrameRequest>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    blob_versioned_hashes: Vec<B256>,
}

/// A frame, without gas limits if the node is to fill them.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct FrameRequest {
    #[serde(with = "alloy::serde::quantity")]
    mode: u8,
    #[serde(with = "alloy::serde::quantity")]
    flags: u8,
    #[serde(skip_serializing_if = "Option::is_none")]
    target: Option<Address>,
    #[serde(
        skip_serializing_if = "Option::is_none",
        with = "alloy::serde::quantity::opt"
    )]
    execution_gas: Option<u64>,
    #[serde(
        skip_serializing_if = "Option::is_none",
        with = "alloy::serde::quantity::opt"
    )]
    state_gas: Option<u64>,
    value: U256,
    data: Bytes,
}

/// The filled transaction, of which only the consensus encoding is read.
#[derive(Debug, Deserialize)]
struct Filled {
    raw: Bytes,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SimulationResult {
    valid: bool,
    #[serde(default)]
    payer: Option<Address>,
    #[serde(default)]
    violation: Option<String>,
    #[serde(default)]
    frames: Option<Vec<FrameResult>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct FrameResult {
    #[serde(with = "alloy::serde::quantity")]
    execution_gas: u64,
    #[serde(with = "alloy::serde::quantity")]
    state_gas: u64,
    status: FrameStatus,
}

impl Reth {
    #[must_use]
    pub fn new(client: RootProvider) -> Self {
        Self { client }
    }
}

#[cfg_attr(native, async_trait::async_trait)]
#[cfg_attr(wasm, async_trait::async_trait(?Send))]
impl FrameNode for Reth {
    fn root(&self) -> &RootProvider {
        self.client.root()
    }

    async fn estimate_limits(&self, tx: &FrameTransaction) -> TransportResult<Vec<FrameLimits>> {
        let filled: Filled = self
            .client
            .raw_request(
                Cow::Borrowed("eth_fillTransaction"),
                (FillRequest::new(tx),),
            )
            .await?;

        let filled =
            FrameTransaction::decode_2718(&filled.raw).map_err(TransportErrorKind::custom)?;
        Ok(filled.frames.iter().map(|frame| frame.limits).collect())
    }

    async fn simulate(&self, tx: &FrameTransaction) -> TransportResult<Simulation> {
        let result: SimulationResult = self
            .client
            .raw_request(
                Cow::Borrowed("eth_simulateFrameTransaction"),
                (tx.encoded_2718(),),
            )
            .await?;

        Ok(result.into())
    }
}

impl FillRequest {
    fn new(tx: &FrameTransaction) -> Self {
        Self {
            transaction_type: FRAME_TX_TYPE,
            chain_id: tx.chain_id,
            nonce: tx.nonce,
            nonce_keys: [],
            from: tx.sender,
            frames: tx
                .frames
                .iter()
                .map(|frame| FrameRequest::new(frame, tx.sender))
                .collect(),
            blob_versioned_hashes: tx.blob_versioned_hashes.clone(),
        }
    }
}

impl FrameRequest {
    fn new(frame: &Frame, sender: Address) -> Self {
        let verifier = ProtocolVerifier::from_address(frame.resolved_target(sender))
            .filter(|_| frame.is_proof());
        let (limits, data) = match verifier {
            // reth simulates a protocol verifier's claim without its proof.
            Some(verifier) => (
                Some(FrameLimits::new(verifier.frame_gas(), 0)),
                frame.data.slice(..frame.data.len().min(PROOF_CLAIM_LENGTH)),
            ),
            // Limits that are both zero are undeclared, except on a proof frame, which reth
            // does not estimate.
            None => (
                (frame.is_proof() || frame.limits != FrameLimits::default())
                    .then_some(frame.limits),
                frame.data.clone(),
            ),
        };

        Self {
            mode: frame.mode as u8,
            flags: frame.flags,
            target: frame.target,
            execution_gas: limits.map(|limits| limits.execution),
            state_gas: limits.map(|limits| limits.state),
            value: frame.value,
            data,
        }
    }
}

impl From<SimulationResult> for Simulation {
    fn from(result: SimulationResult) -> Self {
        let violation = (!result.valid).then(|| {
            result
                .violation
                .unwrap_or_else(|| "validation prefix is not valid".to_owned())
        });
        let frames = result
            .frames
            .unwrap_or_default()
            .into_iter()
            .map(|frame| SimulatedFrame {
                status: frame.status,
                execution_gas: frame.execution_gas,
                state_gas: frame.state_gas,
            })
            .collect();

        Self {
            violation,
            payer: result.payer,
            frames,
        }
    }
}

#[cfg(all(test, native))]
mod tests {
    use alloy::{primitives::address, providers::ProviderBuilder, transports::mock::Asserter};
    use serde_json::json;

    use super::*;
    use crate::{
        constants::{EXPIRY_VERIFIER, SECP256K1_VERIFIER},
        prefix::ValidationPrefix,
    };

    const SENDER: Address = address!("0x1111111111111111111111111111111111111111");
    const RECIPIENT: Address = address!("0x3333333333333333333333333333333333333333");

    fn mocked() -> (Asserter, Reth) {
        let mock = Asserter::new();
        let provider = ProviderBuilder::new().connect_mocked_client(mock.clone());
        (mock, Reth::new(provider.root().clone()))
    }

    /// `[proof, expiry, self_verify, call]` from an account without code.
    fn transfer() -> FrameTransaction {
        let mut frames = ValidationPrefix::self_relay()
            .with_default_code(SENDER)
            .with_expiry(1_800_000_000, 0)
            .into_frames();
        frames.push(Frame::call(
            RECIPIENT,
            U256::from(1),
            Bytes::from_static(&[0xab]),
        ));
        FrameTransaction {
            chain_id: 8141,
            nonce: 7,
            sender: SENDER,
            frames,
            ..FrameTransaction::default()
        }
    }

    #[test]
    fn fill_request_omits_only_undeclared_limits() {
        let mut tx = transfer();
        // A proof does not reach the node.
        tx.frames[0].data = [&tx.frames[0].data[..64], &[0xee; 65]].concat().into();

        assert_eq!(
            serde_json::to_value(FillRequest::new(&tx)).unwrap(),
            json!({
                "type": "0x6",
                "chainId": "0x1fcd",
                "nonce": "0x7",
                "nonceKeys": [],
                "from": SENDER,
                "frames": [
                    {
                        "mode": "0x3",
                        "flags": "0x0",
                        "target": SECP256K1_VERIFIER,
                        "executionGas": "0xc1c",
                        "stateGas": "0x0",
                        "value": "0x0",
                        "data": format!("0x{}{}", SENDER.into_word().to_string().trim_start_matches("0x"), "00".repeat(32)),
                    },
                    {
                        "mode": "0x1",
                        "flags": "0x0",
                        "target": EXPIRY_VERIFIER,
                        "value": "0x0",
                        "data": "0x000000006b49d200",
                    },
                    // `with_default_code` declares the verify frame's limits.
                    {
                        "mode": "0x1",
                        "flags": "0x3",
                        "executionGas": "0x64",
                        "stateGas": "0x0",
                        "value": "0x0",
                        "data": "0x",
                    },
                    {
                        "mode": "0x2",
                        "flags": "0x0",
                        "target": RECIPIENT,
                        "value": "0x1",
                        "data": "0xab",
                    },
                ],
            })
        );
    }

    #[test]
    fn fill_request_keeps_contract_proofs_and_their_limits() {
        let proof = Frame::proof(
            Address::repeat_byte(0x77),
            B256::repeat_byte(1),
            B256::ZERO,
            3,
        )
        .with_limits(40_000, 0);

        let request = serde_json::to_value(FrameRequest::new(&proof, SENDER)).unwrap();

        assert_eq!(request["executionGas"], "0x9c40");
        assert_eq!(request["stateGas"], "0x0");
        assert_eq!(
            request["data"],
            format!("0x{}{}", "01".repeat(32), "00".repeat(35))
        );
    }

    #[tokio::test]
    async fn estimate_limits_reads_the_filled_transaction() {
        let (mock, reth) = mocked();
        let tx = transfer();
        let mut filled = tx.clone();
        filled.frames[0].data = filled.frames[0].data.slice(..64);
        filled.fees.max_fee = U256::from(u64::MAX);
        let limits = [
            FrameLimits::new(3_100, 0),
            FrameLimits::new(2_400, 0),
            FrameLimits::new(100, 183_600),
            FrameLimits::new(9_000, 0),
        ];
        for (frame, limits) in filled.frames.iter_mut().zip(limits) {
            frame.limits = limits;
        }
        mock.push_success(&json!({ "raw": filled.encoded_2718(), "tx": { "type": "0x6" } }));

        assert_eq!(reth.estimate_limits(&tx).await.unwrap(), limits);
    }

    #[tokio::test]
    async fn estimate_limits_rejects_an_undecodable_transaction() {
        let (mock, reth) = mocked();
        mock.push_success(&json!({ "raw": "0x02c0", "tx": {} }));

        assert!(reth.estimate_limits(&transfer()).await.is_err());
    }

    #[tokio::test]
    async fn fill_limits_sets_the_limits_the_transaction_lacks() {
        let (mock, reth) = mocked();
        let mut tx = transfer();
        let mut filled = tx.clone();
        for frame in &mut filled.frames {
            frame.limits = FrameLimits::new(5_000, 0);
        }
        mock.push_success(&json!({ "raw": filled.encoded_2718(), "tx": {} }));

        reth.fill_limits(&mut tx).await.unwrap();

        // The proof's exact cost, the expiry frame's estimate, the verify frame's declared
        // limit and the call's estimate.
        assert_eq!(
            tx.frames
                .iter()
                .map(|frame| frame.limits.execution)
                .collect::<Vec<_>>(),
            [3_100, 5_000, 100, 5_000]
        );
        assert_eq!(tx.frames[0].data.len(), 64 + 65);
    }

    #[tokio::test]
    async fn simulate_reads_an_accepted_transaction() {
        let (mock, reth) = mocked();
        // The shape reth's `FrameSimulationResult` serializes to.
        mock.push_success(&json!({
            "valid": true,
            "maxCost": "0x7b",
            "prefixShape": "selfVerify",
            "payer": SENDER,
            "gasUsed": "0x1c8",
            "frames": [
                { "executionGas": "0xc1c", "stateGas": "0x0", "status": "0x1" },
                { "executionGas": "0x5", "stateGas": "0x7", "status": "0x0" },
                { "executionGas": "0x0", "stateGas": "0x0", "status": "0x2" },
            ],
        }));

        let simulation = reth.simulate(&transfer()).await.unwrap();

        assert_eq!(simulation.violation, None);
        assert_eq!(simulation.payer, Some(SENDER));
        assert_eq!(
            simulation
                .frames
                .iter()
                .map(|frame| (frame.status, frame.execution_gas, frame.state_gas))
                .collect::<Vec<_>>(),
            [
                (FrameStatus::Success, 3_100, 0),
                (FrameStatus::Failure, 5, 7),
                (FrameStatus::Skipped, 0, 0),
            ]
        );
    }

    #[tokio::test]
    async fn simulate_reads_a_rejected_transaction() {
        let (mock, reth) = mocked();
        mock.push_success(&json!({
            "valid": false,
            "maxCost": "0x7b",
            "prefixShape": "selfVerify",
            "violation": "validation frame used a banned opcode",
        }));
        mock.push_success(&json!({ "valid": false, "maxCost": "0x0" }));

        let rejected = reth.simulate(&transfer()).await.unwrap();
        let unexplained = reth.simulate(&transfer()).await.unwrap();

        assert_eq!(
            rejected,
            Simulation {
                violation: Some("validation frame used a banned opcode".into()),
                payer: None,
                frames: Vec::new(),
            }
        );
        assert!(unexplained.violation.is_some());
    }

    #[tokio::test]
    async fn check_rejects_what_reth_rejects() {
        let (mock, reth) = mocked();
        let mut tx = transfer();
        for frame in &mut tx.frames {
            frame.limits.execution = frame.limits.execution.max(3_000);
        }
        mock.push_success(&json!({
            "valid": false,
            "maxCost": "0x0",
            "violation": "claim does not hold",
        }));

        let error = reth.check(&tx).await.unwrap_err();

        assert!(matches!(
            error,
            crate::node::CheckError::Rejected(reason) if reason == "claim does not hold"
        ));
    }

    #[tokio::test]
    async fn check_rejects_a_simulation_without_frames_or_payer() {
        let (mock, reth) = mocked();
        let mut tx = transfer();
        for frame in &mut tx.frames {
            frame.limits.execution = frame.limits.execution.max(3_000);
        }
        let frame = json!({ "executionGas": "0x64", "stateGas": "0x0", "status": "0x1" });
        mock.push_success(&json!({ "valid": true, "maxCost": "0x0", "payer": SENDER }));
        mock.push_success(&json!({
            "valid": true,
            "maxCost": "0x0",
            "frames": [frame, frame, frame, frame],
        }));

        let no_frames = reth.check(&tx).await.unwrap_err();
        let no_payer = reth.check(&tx).await.unwrap_err();

        assert!(matches!(
            no_frames,
            crate::node::CheckError::Incomplete {
                simulated: 0,
                frames: 4
            }
        ));
        assert!(matches!(no_payer, crate::node::CheckError::NoPayer));
    }
}
