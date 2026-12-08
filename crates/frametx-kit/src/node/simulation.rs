use alloy::primitives::Address;

use crate::node::FrameStatus;

/// A node's simulation of a signed frame transaction against its state.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Simulation {
    /// Why the node's public mempool rejects the validation prefix, if it does.
    pub violation: Option<String>,
    /// The account that approved payment.
    pub payer: Option<Address>,
    /// The frames the simulation ran, in order. Empty when the prefix is rejected.
    pub frames: Vec<SimulatedFrame>,
}

/// The simulated outcome of one frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SimulatedFrame {
    pub status: FrameStatus,
    pub execution_gas: u64,
    pub state_gas: u64,
}
