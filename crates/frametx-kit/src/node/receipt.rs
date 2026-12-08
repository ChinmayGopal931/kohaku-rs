use alloy::{
    primitives::{Address, B256, U8},
    rpc::types::Log,
};
use serde::{Deserialize, Serialize};

/// The outcome of a frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "U8", into = "U8")]
pub enum FrameStatus {
    /// The frame reverted or halted.
    Failure = 0,
    Success = 1,
    /// The frame did not run, because an earlier frame of its atomic batch failed.
    Skipped = 2,
}

/// Receipt returned by `eth_getTransactionReceipt` for a frame transaction.
///
/// It has no transaction-level status: each frame reports its own.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FrameTransactionReceipt {
    pub transaction_hash: B256,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub block_hash: Option<B256>,

    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "alloy::serde::quantity::opt"
    )]
    pub block_number: Option<u64>,

    #[serde(with = "alloy::serde::quantity")]
    pub gas_used: u64,

    /// The account that paid the transaction's fees.
    pub payer: Address,

    pub frame_receipts: Vec<FrameReceipt>,
}

/// The receipt of one frame.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FrameReceipt {
    pub status: FrameStatus,

    /// Execution gas the frame used, before refunds.
    #[serde(with = "alloy::serde::quantity")]
    pub execution_gas_used: u64,

    /// State gas attributed to the frame once the transaction completed.
    #[serde(with = "alloy::serde::quantity")]
    pub state_gas_used: u64,

    #[serde(default)]
    pub logs: Vec<Log>,
}

impl FrameTransactionReceipt {
    /// Index of the first frame that did not succeed, if any.
    #[must_use]
    pub fn failed_frame(&self) -> Option<usize> {
        self.frame_receipts
            .iter()
            .position(|frame| frame.status != FrameStatus::Success)
    }
}

impl TryFrom<U8> for FrameStatus {
    type Error = String;

    fn try_from(status: U8) -> Result<Self, Self::Error> {
        match status.to::<u8>() {
            0 => Ok(Self::Failure),
            1 => Ok(Self::Success),
            2 => Ok(Self::Skipped),
            status => Err(format!("invalid frame status {status}")),
        }
    }
}

impl From<FrameStatus> for U8 {
    fn from(status: FrameStatus) -> Self {
        Self::from(status as u8)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn deserializes_a_node_receipt() {
        // Field names of reth's and Nethermind's Bogota devnet builds.
        let receipt: FrameTransactionReceipt = serde_json::from_value(json!({
            "type": "0x6",
            "transactionHash": B256::repeat_byte(0xaa),
            "transactionIndex": "0x0",
            "blockHash": B256::repeat_byte(0xbb),
            "blockNumber": "0x10",
            "from": Address::repeat_byte(0x11),
            "to": null,
            "cumulativeGasUsed": "0x7b0c",
            "gasUsed": "0x7b0c",
            "effectiveGasPrice": "0x3b9aca00",
            "status": "0x1",
            "logs": [],
            "logsBloom": format!("0x{}", "00".repeat(256)),
            "payer": Address::repeat_byte(0x44),
            "frameReceipts": [
                {
                    "status": "0x1",
                    "gasUsed": "0xc1c",
                    "executionGasUsed": "0xc1c",
                    "stateGasUsed": "0x0",
                    "logs": []
                },
                {
                    "status": "0x0",
                    "gasUsed": "0x2ced4",
                    "executionGasUsed": "0x15",
                    "stateGasUsed": "0x2cebf",
                    "logs": []
                },
                { "status": "0x2", "executionGasUsed": "0x0", "stateGasUsed": "0x0" }
            ]
        }))
        .unwrap();

        assert_eq!(receipt.transaction_hash, B256::repeat_byte(0xaa));
        assert_eq!(receipt.block_number, Some(16));
        assert_eq!(receipt.gas_used, 31_500);
        assert_eq!(receipt.payer, Address::repeat_byte(0x44));
        assert_eq!(
            receipt
                .frame_receipts
                .iter()
                .map(|frame| (frame.status, frame.execution_gas_used, frame.state_gas_used))
                .collect::<Vec<_>>(),
            [
                (FrameStatus::Success, 3_100, 0),
                (FrameStatus::Failure, 21, 183_999),
                (FrameStatus::Skipped, 0, 0),
            ]
        );
        assert_eq!(receipt.failed_frame(), Some(1));
    }

    #[test]
    fn frame_status_is_a_quantity() {
        assert_eq!(
            serde_json::to_value(FrameStatus::Skipped).unwrap(),
            json!("0x2")
        );
        assert!(serde_json::from_value::<FrameStatus>(json!("0x3")).is_err());
    }
}
