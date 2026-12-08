use alloy::primitives::{Address, U256};

use crate::{
    constants::{
        FRAME_TX_INTRINSIC_COST, FRAME_TX_PER_FRAME_COST, GAS_PER_BLOB, STANDARD_TOKEN_COST,
        TOTAL_COST_FLOOR_PER_TOKEN, TX_VALUE_COST,
    },
    tx::{Frame, FrameTransaction},
};

impl FrameTransaction {
    /// Sum of the frames' execution gas limits.
    #[must_use]
    pub fn execution_gas_limit(&self) -> u64 {
        self.frames
            .iter()
            .fold(0, |sum, frame| sum.saturating_add(frame.limits.execution))
    }

    /// Sum of the frames' state gas limits.
    #[must_use]
    pub fn state_gas_limit(&self) -> u64 {
        self.frames
            .iter()
            .fold(0, |sum, frame| sum.saturating_add(frame.limits.state))
    }

    /// The intrinsic cost, charged as execution gas outside the frames' limits.
    pub fn intrinsic_gas(&self) -> u64 {
        let tokens: u64 = self.frames.iter().map(data_tokens).sum();
        self.base_gas()
            .saturating_add(STANDARD_TOKEN_COST.saturating_mul(tokens))
    }

    /// The EIP-7976 floor on the transaction's execution gas.
    #[must_use]
    pub fn calldata_floor_gas(&self) -> u64 {
        let tokens: u64 = self
            .frames
            .iter()
            .map(|frame| floor_tokens(&frame.data))
            .sum();
        self.base_gas()
            .saturating_add(TOTAL_COST_FLOOR_PER_TOKEN.saturating_mul(tokens))
    }

    /// The execution gas the EIP-7825 transaction cap bounds.
    #[must_use]
    pub fn execution_gas_cap_usage(&self) -> u64 {
        self.intrinsic_gas()
            .saturating_add(self.execution_gas_limit())
            .max(self.calldata_floor_gas())
    }

    /// The most gas the transaction can be charged for, in both dimensions.
    #[must_use]
    pub fn max_gas(&self) -> u64 {
        let state = self.state_gas_limit();
        self.intrinsic_gas()
            .saturating_add(self.execution_gas_limit())
            .max(self.calldata_floor_gas())
            .saturating_add(state)
    }

    /// The lowest `max_fee` a block with these base fees accepts.
    #[must_use]
    pub fn required_max_fee(&self, base_fee_per_gas: u128, blob_base_fee: u128) -> U256 {
        let blob_gas = GAS_PER_BLOB.saturating_mul(self.blob_versioned_hashes.len() as u64);
        U256::from(self.max_gas()) * U256::from(base_fee_per_gas)
            + U256::from(blob_gas) * U256::from(blob_base_fee)
    }

    /// The costs neither data nor execution changes: the base, the frames and value transfers.
    fn base_gas(&self) -> u64 {
        let transfers = self
            .frames
            .iter()
            .filter(|frame| transfers_value(frame, self.sender))
            .count() as u64;
        FRAME_TX_INTRINSIC_COST
            .saturating_add(FRAME_TX_PER_FRAME_COST.saturating_mul(self.frames.len() as u64))
            .saturating_add(TX_VALUE_COST.saturating_mul(transfers))
    }
}

fn transfers_value(frame: &Frame, sender: Address) -> bool {
    !frame.value.is_zero() && frame.target.is_some_and(|target| target != sender)
}

/// Calldata tokens of a frame. A proof is priced as if all non-zero, since the signature hash
/// commits only to its length.
fn data_tokens(frame: &Frame) -> u64 {
    if frame.is_proof() {
        let (claim, proof) = frame.claim_and_proof();
        tokens(claim) + floor_tokens(proof)
    } else {
        tokens(&frame.data)
    }
}

fn tokens(data: &[u8]) -> u64 {
    data.iter().map(|byte| if *byte == 0 { 1 } else { 4 }).sum()
}

fn floor_tokens(data: &[u8]) -> u64 {
    data.len() as u64 * 4
}

#[cfg(test)]
mod tests {
    use alloy::primitives::{B256, Bytes};

    use super::*;
    use crate::tx::{ApprovalScope, TransactionFees};

    fn transfer() -> FrameTransaction {
        FrameTransaction {
            chain_id: 1,
            nonce: 0,
            sender: Address::repeat_byte(0x11),
            frames: vec![
                Frame::proof(
                    Address::repeat_byte(0x22),
                    B256::repeat_byte(1),
                    B256::ZERO,
                    65,
                )
                .with_limits(3_100, 0),
                Frame::verify(None, ApprovalScope::ExecutionAndPayment, Bytes::new())
                    .with_limits(100, 0),
                Frame::call(Address::repeat_byte(0x33), U256::from(1), Bytes::new())
                    .with_limits(0, 183_600),
            ],
            fees: TransactionFees::default(),
            blob_versioned_hashes: Vec::new(),
        }
    }

    #[test]
    fn intrinsic_gas_prices_frames_data_and_value() {
        let tx = transfer();

        // 32 non-zero key bytes, 32 zero msg bytes and a 65-byte proof priced as non-zero.
        let data = 4 * (32 * 4 + 32 + 65 * 4);
        assert_eq!(tx.intrinsic_gas(), 12_000 + 3 * 475 + 6_000 + data);
        assert_eq!(
            tx.calldata_floor_gas(),
            12_000 + 3 * 475 + 6_000 + 16 * 4 * 129
        );
    }

    #[test]
    fn value_to_the_sender_is_free() {
        let mut tx = transfer();
        let with_transfer = tx.intrinsic_gas();
        tx.frames[2].target = Some(tx.sender);
        assert_eq!(tx.intrinsic_gas(), with_transfer - 6_000);

        tx.frames[2].target = None;
        assert_eq!(tx.intrinsic_gas(), with_transfer - 6_000);
    }

    #[test]
    fn max_gas_adds_state_gas_to_the_larger_execution_bound() {
        let mut tx = transfer();
        tx.frames[2].limits.execution = 21_000;
        assert_eq!(tx.execution_gas_limit(), 24_200);
        assert_eq!(tx.state_gas_limit(), 183_600);
        assert_eq!(tx.max_gas(), tx.intrinsic_gas() + 24_200 + 183_600);

        // Zero bytes cost 4 gas of intrinsic gas but 64 of floor, so the floor takes over.
        tx.frames[2].data = Bytes::from(vec![0; 1_000]);
        assert!(tx.calldata_floor_gas() > tx.intrinsic_gas() + 24_200);
        assert_eq!(tx.execution_gas_cap_usage(), tx.calldata_floor_gas());
        assert_eq!(tx.max_gas(), tx.calldata_floor_gas() + 183_600);
    }

    #[test]
    fn required_max_fee_covers_gas_and_blobs() {
        let mut tx = transfer();
        tx.blob_versioned_hashes = vec![B256::ZERO; 2];

        assert_eq!(
            tx.required_max_fee(7, 3),
            U256::from(u128::from(tx.max_gas()) * 7 + 2 * 131_072 * 3)
        );
    }

    #[test]
    fn gas_sums_saturate() {
        let mut tx = transfer();
        tx.frames[0].limits.execution = u64::MAX;

        assert_eq!(tx.execution_gas_limit(), u64::MAX);
        assert_eq!(tx.max_gas(), u64::MAX);
    }
}
