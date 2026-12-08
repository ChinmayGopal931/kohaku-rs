use alloy::primitives::{Address, B256, Bytes};

use crate::{
    constants::WARM_ACCOUNT_ACCESS_COST,
    proof::ProtocolVerifier,
    tx::{ApprovalScope, Frame, FrameLimits},
};

/// The shape of a validation prefix the public mempool recognizes.
///
/// Proof frames and an expiry verifier frame may precede every shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PrefixShape {
    /// `[self_verify]`
    SelfRelay,
    /// `[deploy, self_verify]`
    SelfRelayDeploy,
    /// `[only_verify, pay]`
    Paymaster,
    /// `[deploy, only_verify, pay]`
    PaymasterDeploy,
}

/// Builds the frames of a validation prefix the public mempool recognizes.
///
/// Frames added to a transaction after the prefix form its execution body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidationPrefix {
    proofs: Vec<Frame>,
    expiry: Option<Frame>,
    deploy: Option<Frame>,
    verify: Frame,
    pay: Option<Frame>,
}

impl ValidationPrefix {
    /// Self relay: the sender's `self_verify` frame approves execution and payment.
    #[must_use]
    pub fn self_relay() -> Self {
        Self {
            proofs: Vec::new(),
            expiry: None,
            deploy: None,
            verify: Frame::verify(None, ApprovalScope::ExecutionAndPayment, Bytes::new()),
            pay: None,
        }
    }

    /// Canonical paymaster: the sender's `only_verify` frame approves execution and
    /// `paymaster`'s `pay` frame approves payment.
    ///
    /// The canonical paymaster approves when `owner`, the signer it stores, signed the
    /// signature hash with secp256k1, so the prefix holds a proof frame for `owner` to sign. A
    /// sponsor without code approves the same way: pass it as both.
    #[must_use]
    pub fn canonical_paymaster(paymaster: Address, owner: Address) -> Self {
        Self {
            verify: Frame::verify(None, ApprovalScope::Execution, Bytes::new()),
            pay: Some(Frame::verify(
                Some(paymaster),
                ApprovalScope::Payment,
                Bytes::new(),
            )),
            ..Self::self_relay()
        }
        .with_proof(ProtocolVerifier::Secp256k1.proof_frame(owner.into_word(), B256::ZERO))
    }

    /// Verifies a `sender` without code: the default code approves on the sender's secp256k1
    /// signature of the signature hash.
    ///
    /// Adds the proof frame for the sender to sign and sets the verify frame's exact execution
    /// gas. A sender that does not exist yet also needs `NEW_ACCOUNT_STATE_GAS` in the frame
    /// that approves payment.
    #[must_use]
    pub fn with_default_code(mut self, sender: Address) -> Self {
        self.verify.data = Bytes::new();
        self.verify.limits.execution = WARM_ACCOUNT_ACCESS_COST;
        self.with_proof(ProtocolVerifier::Secp256k1.proof_frame(sender.into_word(), B256::ZERO))
    }

    /// Adds a proof frame, as [`ProofSigner::proof_frame`] builds.
    ///
    /// [`ProofSigner::proof_frame`]: crate::signer::ProofSigner::proof_frame
    #[must_use]
    pub fn with_proof(mut self, proof: Frame) -> Self {
        self.proofs.push(proof);
        self
    }

    /// Makes the transaction invalid once the block timestamp passes `deadline`.
    #[must_use]
    pub fn with_expiry(mut self, deadline: u64, execution_gas: u64) -> Self {
        self.expiry = Some(Frame::expiry(deadline).with_limits(execution_gas, 0));
        self
    }

    /// Deploys the sender's account before it is verified, calling `deployer` as `ENTRY_POINT`.
    ///
    /// The sender is not authenticated yet, so the call must be safe for anyone to submit.
    #[must_use]
    pub fn with_deploy(mut self, deployer: Address, data: Bytes, limits: FrameLimits) -> Self {
        self.deploy =
            Some(Frame::entry_point(deployer, data).with_limits(limits.execution, limits.state));
        self
    }

    /// Sets the data and the gas limits of the sender's verify frame.
    #[must_use]
    pub fn with_verify(mut self, data: Bytes, limits: FrameLimits) -> Self {
        self.verify.data = data;
        self.verify.limits = limits;
        self
    }

    /// Sets the gas limits of the paymaster's `pay` frame. Self relay has none.
    #[must_use]
    pub fn with_pay_limits(mut self, limits: FrameLimits) -> Self {
        if let Some(pay) = &mut self.pay {
            pay.limits = limits;
        }
        self
    }

    pub fn shape(&self) -> PrefixShape {
        match (self.deploy.is_some(), self.pay.is_some()) {
            (false, false) => PrefixShape::SelfRelay,
            (true, false) => PrefixShape::SelfRelayDeploy,
            (false, true) => PrefixShape::Paymaster,
            (true, true) => PrefixShape::PaymasterDeploy,
        }
    }

    /// The prefix's frames, in the order the public mempool requires.
    pub fn into_frames(self) -> Vec<Frame> {
        self.proofs
            .into_iter()
            .chain(self.expiry)
            .chain(self.deploy)
            .chain([self.verify])
            .chain(self.pay)
            .collect()
    }
}
