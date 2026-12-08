use std::borrow::Cow;

use alloy::{
    primitives::B256,
    providers::{Provider, RootProvider},
    transports::{TransportError, TransportErrorKind, TransportResult},
};

use crate::{
    mempool::{self, MempoolError},
    node::{FrameStatus, FrameTransactionReceipt, PendingFrameTransaction, Simulation},
    proof::ProtocolVerifier,
    tx::{FrameLimits, FrameTransaction},
};

/// A node that accepts frame transactions.
///
/// Sending a transaction and fetching its receipt use the standard methods. Clients do not yet
/// agree on how to estimate and simulate frame transactions, so an implementation chooses the
/// methods behind [`Self::estimate_limits`] and [`Self::simulate`].
#[cfg_attr(native, async_trait::async_trait)]
#[cfg_attr(wasm, async_trait::async_trait(?Send))]
pub trait FrameNode: Clone + Send + Sync {
    /// Root provider for the node's transport.
    fn root(&self) -> &RootProvider;

    /// Estimates gas limits for an unsigned transaction, one per frame in frame order.
    ///
    /// A frame that declares limits is simulated with them. A frame whose limits are both zero
    /// gets the limits the node estimates.
    async fn estimate_limits(&self, tx: &FrameTransaction) -> TransportResult<Vec<FrameLimits>>;

    /// Simulates a signed transaction against the node's state and public mempool rules.
    async fn simulate(&self, tx: &FrameTransaction) -> TransportResult<Simulation>;

    /// Sets the gas limits that frames do not declare. The signature hash covers them, so this
    /// comes before signing.
    ///
    /// A frame whose limits are both zero gets the node's estimate, and any other keeps the
    /// limits it declares. Proof frames differ, since a proof frame is charged its whole limit:
    /// one for a protocol verifier always gets the verifier's exact cost, and any other keeps
    /// its limits.
    async fn fill_limits(&self, tx: &mut FrameTransaction) -> TransportResult<()> {
        let estimates = self.estimate_limits(tx).await?;
        if estimates.len() != tx.frames.len() {
            return Err(TransportErrorKind::custom_str(
                "node estimated the limits of another number of frames",
            ));
        }

        let sender = tx.sender;
        for (frame, estimate) in tx.frames.iter_mut().zip(estimates) {
            if frame.is_proof() {
                if let Some(verifier) =
                    ProtocolVerifier::from_address(frame.resolved_target(sender))
                {
                    frame.limits = FrameLimits::new(verifier.frame_gas(), 0);
                }
            } else if frame.limits == FrameLimits::default() {
                frame.limits = estimate;
            }
        }
        Ok(())
    }

    /// Checks a signed transaction before it is sent: the static rules of the public mempool,
    /// then the node's simulation.
    ///
    /// # Errors
    /// Returns an error if the transaction breaks a static rule, the node rejects its
    /// validation prefix, the simulation lacks a payer or the result of a frame, or a frame
    /// does not succeed.
    async fn check(&self, tx: &FrameTransaction) -> Result<Simulation, CheckError> {
        mempool::check(tx)?;

        let simulation = self.simulate(tx).await?;
        if let Some(violation) = simulation.violation {
            return Err(CheckError::Rejected(violation));
        }
        if simulation.frames.len() != tx.frames.len() {
            return Err(CheckError::Incomplete {
                simulated: simulation.frames.len(),
                frames: tx.frames.len(),
            });
        }
        if simulation.payer.is_none() {
            return Err(CheckError::NoPayer);
        }
        if let Some(index) = simulation
            .frames
            .iter()
            .position(|frame| frame.status != FrameStatus::Success)
        {
            return Err(CheckError::FrameFailed(index));
        }
        Ok(simulation)
    }

    /// Sends a signed transaction to the node.
    ///
    /// # Errors
    /// Returns an error if the request fails, or if the transaction carries blobs: they travel
    /// in an EIP-7594 sidecar, which is not supported yet.
    async fn send(&self, tx: &FrameTransaction) -> TransportResult<PendingFrameTransaction> {
        if !tx.blob_versioned_hashes.is_empty() {
            return Err(TransportErrorKind::custom_str(
                "sending a frame transaction with blobs needs their sidecar, which is not supported",
            ));
        }

        let hash = self
            .root()
            .raw_request(
                Cow::Borrowed("eth_sendRawTransaction"),
                (tx.encoded_2718(),),
            )
            .await?;

        Ok(PendingFrameTransaction::new(self.root().clone(), hash))
    }

    /// Fetches a frame transaction's receipt.
    ///
    /// Returns `None` if the transaction has not been included.
    async fn receipt(&self, hash: B256) -> TransportResult<Option<FrameTransactionReceipt>> {
        self.root()
            .raw_request(Cow::Borrowed("eth_getTransactionReceipt"), (hash,))
            .await
    }
}

/// A failure of the check before sending a frame transaction.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum CheckError {
    #[error(transparent)]
    Mempool(#[from] MempoolError),
    #[error("Node rejects the validation prefix: {0}")]
    Rejected(String),
    #[error("Simulation covers {simulated} of the transaction's {frames} frames")]
    Incomplete { simulated: usize, frames: usize },
    #[error("Simulation reports no payer")]
    NoPayer,
    #[error("Frame {0} does not succeed in simulation")]
    FrameFailed(usize),
    #[error("Transport error: {0}")]
    Transport(#[from] TransportError),
}

#[cfg(all(test, native))]
mod tests {
    use alloy::{
        primitives::{Address, B256, Bytes, U256},
        providers::ProviderBuilder,
        transports::mock::Asserter,
    };
    use serde_json::json;
    use web_time::Duration;

    use super::*;
    use crate::{
        node::{PendingFrameTransactionError, SimulatedFrame},
        prefix::ValidationPrefix,
        tx::{Frame, ValidationError},
    };

    const SENDER: Address = Address::repeat_byte(0x11);

    /// A node with canned estimates and simulation, and a mocked transport.
    #[derive(Clone)]
    struct Stub {
        root: RootProvider,
        limits: Vec<FrameLimits>,
        simulation: Simulation,
    }

    #[async_trait::async_trait]
    impl FrameNode for Stub {
        fn root(&self) -> &RootProvider {
            &self.root
        }

        async fn estimate_limits(&self, _: &FrameTransaction) -> TransportResult<Vec<FrameLimits>> {
            Ok(self.limits.clone())
        }

        async fn simulate(&self, _: &FrameTransaction) -> TransportResult<Simulation> {
            Ok(self.simulation.clone())
        }
    }

    fn stub() -> (Asserter, Stub) {
        let mock = Asserter::new();
        let root = ProviderBuilder::new()
            .connect_mocked_client(mock.clone())
            .root()
            .clone();
        let stub = Stub {
            root,
            limits: Vec::new(),
            simulation: Simulation::default(),
        };
        (mock, stub)
    }

    /// `[proof, self_verify, call]` from an account without code.
    fn transfer() -> FrameTransaction {
        let mut frames = ValidationPrefix::self_relay()
            .with_default_code(SENDER)
            .into_frames();
        frames.push(Frame::call(
            Address::repeat_byte(0x33),
            U256::from(1),
            Bytes::new(),
        ));
        FrameTransaction {
            chain_id: 1,
            sender: SENDER,
            frames,
            ..FrameTransaction::default()
        }
    }

    fn succeeded(execution_gas: u64) -> SimulatedFrame {
        SimulatedFrame {
            status: FrameStatus::Success,
            execution_gas,
            state_gas: 0,
        }
    }

    #[tokio::test]
    async fn fill_limits_estimates_only_the_frames_without_limits() {
        let (_, mut node) = stub();
        let contract_proof = Frame::proof(
            Address::repeat_byte(0x77),
            B256::repeat_byte(1),
            B256::ZERO,
            900,
        )
        .with_limits(40_000, 0);
        let mut tx = transfer();
        tx.frames.insert(1, contract_proof);
        tx.frames.push(tx.frames[3].clone().with_limits(50_000, 0));
        // The node pads the proof frames and disagrees with the limits the caller declared.
        node.limits = vec![
            FrameLimits::new(3_600, 0),
            FrameLimits::new(55_000, 0),
            FrameLimits::new(150, 183_600),
            FrameLimits::new(3_000, 7),
            FrameLimits::new(9_000, 9),
        ];

        node.fill_limits(&mut tx).await.unwrap();

        assert_eq!(
            tx.frames
                .iter()
                .map(|frame| frame.limits)
                .collect::<Vec<_>>(),
            [
                // The protocol verifier's exact cost.
                FrameLimits::new(3_100, 0),
                // Declared by the contract verifier's proof frame.
                FrameLimits::new(40_000, 0),
                // Declared by `with_default_code`.
                FrameLimits::new(100, 0),
                // Undeclared, so estimated.
                FrameLimits::new(3_000, 7),
                // Declared with one limit of zero.
                FrameLimits::new(50_000, 0),
            ]
        );
    }

    #[tokio::test]
    async fn fill_limits_rejects_estimates_for_another_frame_count() {
        let (_, mut node) = stub();
        node.limits = vec![FrameLimits::new(3_100, 0)];
        let mut tx = transfer();
        let frames = tx.frames.clone();

        assert!(node.fill_limits(&mut tx).await.is_err());
        assert_eq!(tx.frames, frames);
    }

    #[tokio::test]
    async fn check_reports_static_violations_before_simulating() {
        let (_, mut node) = stub();
        node.simulation.violation = Some("unreachable".into());
        let mut tx = transfer();
        tx.frames.swap(0, 1);

        let error = node.check(&tx).await.unwrap_err();

        assert!(matches!(
            error,
            CheckError::Mempool(MempoolError::Invalid(ValidationError::ProofNotLeading(1)))
        ));
    }

    #[tokio::test]
    async fn check_reports_the_node_rejecting_the_prefix() {
        let (_, mut node) = stub();
        node.simulation.violation = Some("sender frame did not approve execution".into());

        let error = node.check(&transfer()).await.unwrap_err();

        assert!(matches!(
            error,
            CheckError::Rejected(reason) if reason == "sender frame did not approve execution"
        ));
    }

    #[tokio::test]
    async fn check_reports_the_first_frame_that_does_not_succeed() {
        let (_, mut node) = stub();
        node.simulation.payer = Some(SENDER);
        node.simulation.frames = vec![
            succeeded(3_100),
            succeeded(100),
            SimulatedFrame {
                status: FrameStatus::Failure,
                execution_gas: 2_300,
                state_gas: 0,
            },
        ];

        let error = node.check(&transfer()).await.unwrap_err();

        assert!(matches!(error, CheckError::FrameFailed(2)));
    }

    #[tokio::test]
    async fn check_requires_a_result_for_every_frame() {
        let (_, mut node) = stub();
        node.simulation.payer = Some(SENDER);

        for simulated in [0, 2] {
            node.simulation.frames = vec![succeeded(100); simulated];

            let error = node.check(&transfer()).await.unwrap_err();

            assert!(matches!(
                error,
                CheckError::Incomplete { simulated: reported, frames: 3 } if reported == simulated
            ));
        }
    }

    #[tokio::test]
    async fn check_requires_a_payer() {
        let (_, mut node) = stub();
        node.simulation.frames = vec![succeeded(3_100), succeeded(100), succeeded(3_000)];

        let error = node.check(&transfer()).await.unwrap_err();

        assert!(matches!(error, CheckError::NoPayer));
    }

    #[tokio::test]
    async fn check_returns_the_simulation_of_an_acceptable_transaction() {
        let (_, mut node) = stub();
        node.simulation = Simulation {
            violation: None,
            payer: Some(SENDER),
            frames: vec![succeeded(3_100), succeeded(100), succeeded(3_000)],
        };

        assert_eq!(node.check(&transfer()).await.unwrap(), node.simulation);
    }

    #[tokio::test]
    async fn send_waits_for_the_receipt() {
        let (mock, node) = stub();
        let tx = transfer();
        let receipt = json!({
            "transactionHash": tx.tx_hash(),
            "blockHash": B256::repeat_byte(0xbb),
            "blockNumber": "0x10",
            "gasUsed": "0x7b0c",
            "payer": SENDER,
            "frameReceipts": [
                { "status": "0x1", "executionGasUsed": "0xc1c", "stateGasUsed": "0x0", "logs": [] }
            ]
        });
        mock.push_success(&tx.tx_hash());
        mock.push_success(&json!(null));
        mock.push_success(&receipt);

        let pending = node.send(&tx).await.unwrap();
        assert_eq!(pending.hash(), tx.tx_hash());
        let receipt = pending
            .with_poll_interval(Duration::from_millis(1))
            .get_receipt()
            .await
            .unwrap();

        assert_eq!(receipt.transaction_hash, tx.tx_hash());
        assert_eq!(receipt.payer, SENDER);
        assert_eq!(receipt.failed_frame(), None);
        assert!(mock.read_q().is_empty());
    }

    #[tokio::test]
    async fn send_rejects_a_transaction_with_blobs() {
        let (mock, node) = stub();
        let mut tx = transfer();
        tx.blob_versioned_hashes = vec![B256::with_last_byte(1)];
        mock.push_success(&tx.tx_hash());

        let error = node.send(&tx).await.unwrap_err();

        assert!(error.to_string().contains("blobs"));
        // No request reached the node.
        assert_eq!(mock.read_q().len(), 1);
    }

    #[tokio::test]
    async fn pending_transaction_times_out() {
        let (mock, node) = stub();
        let hash = B256::repeat_byte(0xaa);
        mock.push_success(&json!(null));

        let error = PendingFrameTransaction::new(node.root().clone(), hash)
            .with_poll_interval(Duration::from_millis(5))
            .with_timeout(Duration::from_millis(1))
            .get_receipt()
            .await
            .unwrap_err();

        assert!(
            matches!(error, PendingFrameTransactionError::Timeout(timed_out) if timed_out == hash)
        );
    }

    #[tokio::test]
    async fn receipt_is_none_until_inclusion() {
        let (mock, node) = stub();
        mock.push_success(&json!(null));

        assert_eq!(node.receipt(B256::repeat_byte(0xaa)).await.unwrap(), None);
    }
}
