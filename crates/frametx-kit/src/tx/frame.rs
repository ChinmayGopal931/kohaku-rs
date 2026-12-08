use alloy::{
    primitives::{Address, B256, Bytes, U256},
    rlp::{self, BufMut, Decodable, EMPTY_STRING_CODE, Encodable, Header},
};

use crate::constants::{
    APPROVE_SCOPE_MASK, ATOMIC_BATCH_FLAG, EXPIRY_VERIFIER, PROOF_CLAIM_LENGTH,
};

/// The execution semantics of a frame.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum FrameMode {
    /// Executes as `ENTRY_POINT`.
    #[default]
    Default = 0,
    /// Validates the transaction.
    Verify = 1,
    /// Executes as the sender.
    Sender = 2,
    /// Proves a claim with the verifier at the frame's target.
    Proof = 3,
}

/// What a frame's flags allow it to `APPROVE`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum ApprovalScope {
    #[default]
    None = 0x0,
    Payment = 0x1,
    Execution = 0x2,
    ExecutionAndPayment = 0x3,
}

/// The gas budgets of a frame. Neither can fund the other.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct FrameLimits {
    pub execution: u64,
    pub state: u64,
}

/// One frame of a frame transaction.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct Frame {
    pub mode: FrameMode,
    /// Approval scope in bits 0-1 and the atomic batch flag in bit 2.
    pub flags: u8,
    /// The account the frame executes at. `None` resolves to the sender.
    pub target: Option<Address>,
    pub limits: FrameLimits,
    /// Wei transferred from the sender. Only `SENDER` frames carry value.
    pub value: U256,
    pub data: Bytes,
}

impl FrameLimits {
    #[must_use]
    pub const fn new(execution: u64, state: u64) -> Self {
        Self { execution, state }
    }
}

impl Frame {
    /// A `SENDER` frame calling `target` as the sender.
    pub fn call(target: Address, value: U256, data: Bytes) -> Self {
        Self {
            mode: FrameMode::Sender,
            target: Some(target),
            value,
            data,
            ..Self::default()
        }
    }

    /// A `VERIFY` frame at `target` allowed to approve `scope`.
    pub fn verify(target: Option<Address>, scope: ApprovalScope, data: Bytes) -> Self {
        Self {
            mode: FrameMode::Verify,
            flags: scope as u8,
            target,
            data,
            ..Self::default()
        }
    }

    /// A `DEFAULT` frame calling `target` as `ENTRY_POINT`.
    pub fn entry_point(target: Address, data: Bytes) -> Self {
        Self {
            mode: FrameMode::Default,
            target: Some(target),
            data,
            ..Self::default()
        }
    }

    /// A `PROOF` frame claiming that `key` authorizes `msg` under `verifier`, with a zeroed
    /// proof of `proof_len` bytes.
    ///
    /// A zero `msg` stands for the transaction's signature hash.
    #[must_use]
    pub fn proof(verifier: Address, key: B256, msg: B256, proof_len: usize) -> Self {
        let mut data = vec![0; PROOF_CLAIM_LENGTH + proof_len];
        data[..32].copy_from_slice(key.as_slice());
        data[32..PROOF_CLAIM_LENGTH].copy_from_slice(msg.as_slice());
        Self {
            mode: FrameMode::Proof,
            target: Some(verifier),
            data: data.into(),
            ..Self::default()
        }
    }

    /// An expiry verifier frame, valid while the block timestamp is at most `deadline`.
    #[must_use]
    pub fn expiry(deadline: u64) -> Self {
        Self::verify(
            Some(EXPIRY_VERIFIER),
            ApprovalScope::None,
            Bytes::copy_from_slice(&deadline.to_be_bytes()),
        )
    }

    /// Sets the frame's gas limits.
    #[must_use]
    pub fn with_limits(mut self, execution: u64, state: u64) -> Self {
        self.limits = FrameLimits::new(execution, state);
        self
    }

    /// Joins the frame to an atomic batch with the frame that follows it.
    #[must_use]
    pub fn atomic(mut self) -> Self {
        self.flags |= ATOMIC_BATCH_FLAG;
        self
    }

    /// The account the frame executes at.
    pub fn resolved_target(&self, sender: Address) -> Address {
        self.target.unwrap_or(sender)
    }

    /// The approval scope the frame's flags allow.
    pub fn allowed_scope(&self) -> ApprovalScope {
        match self.flags & APPROVE_SCOPE_MASK {
            0x1 => ApprovalScope::Payment,
            0x2 => ApprovalScope::Execution,
            0x3 => ApprovalScope::ExecutionAndPayment,
            _ => ApprovalScope::None,
        }
    }

    pub fn is_atomic_batch(&self) -> bool {
        self.flags & ATOMIC_BATCH_FLAG != 0
    }

    pub fn is_proof(&self) -> bool {
        self.mode == FrameMode::Proof
    }

    /// Whether this is a `VERIFY` frame targeting the expiry verifier.
    pub fn is_expiry_verifier(&self) -> bool {
        self.mode == FrameMode::Verify && self.target == Some(EXPIRY_VERIFIER)
    }

    /// The `(key, msg)` claim of a proof frame, if its data holds one.
    pub fn claim(&self) -> Option<(B256, B256)> {
        if !self.is_proof() || self.data.len() < PROOF_CLAIM_LENGTH {
            return None;
        }
        Some((
            B256::from_slice(&self.data[..32]),
            B256::from_slice(&self.data[32..PROOF_CLAIM_LENGTH]),
        ))
    }

    /// Splits a proof frame's data into its claim and its proof.
    pub(crate) fn claim_and_proof(&self) -> (&[u8], &[u8]) {
        self.data.split_at(self.data.len().min(PROOF_CLAIM_LENGTH))
    }

    /// Length of the data item, with a proof frame's proof replaced by its length when
    /// `elide`.
    fn data_length(&self, elide: bool) -> usize {
        if elide && self.is_proof() {
            Header {
                list: true,
                payload_length: self.elided_data_payload_length(),
            }
            .length_with_payload()
        } else {
            self.data.length()
        }
    }

    fn elided_data_payload_length(&self) -> usize {
        let (claim, proof) = self.claim_and_proof();
        claim.length() + proof.len().length()
    }

    fn payload_length(&self, elide: bool) -> usize {
        self.mode.length()
            + self.flags.length()
            + self.target.map_or(1, |target| target.length())
            + self.limits.length()
            + self.value.length()
            + self.data_length(elide)
    }

    pub(crate) fn encoded_length(&self, elide: bool) -> usize {
        Header {
            list: true,
            payload_length: self.payload_length(elide),
        }
        .length_with_payload()
    }

    /// RLP-encodes the frame. When `elide`, a proof frame's data becomes
    /// `[claim, len(proof)]`, as the signature hash commits to it.
    pub(crate) fn encode_with(&self, out: &mut dyn BufMut, elide: bool) {
        Header {
            list: true,
            payload_length: self.payload_length(elide),
        }
        .encode(out);
        self.mode.encode(out);
        self.flags.encode(out);
        match self.target {
            Some(target) => target.encode(out),
            None => out.put_u8(EMPTY_STRING_CODE),
        }
        self.limits.encode(out);
        self.value.encode(out);
        if elide && self.is_proof() {
            let (claim, proof) = self.claim_and_proof();
            Header {
                list: true,
                payload_length: self.elided_data_payload_length(),
            }
            .encode(out);
            claim.encode(out);
            proof.len().encode(out);
        } else {
            self.data.encode(out);
        }
    }
}

impl Encodable for FrameMode {
    fn encode(&self, out: &mut dyn BufMut) {
        (*self as u8).encode(out);
    }

    fn length(&self) -> usize {
        1
    }
}

impl Decodable for FrameMode {
    fn decode(buf: &mut &[u8]) -> rlp::Result<Self> {
        match u8::decode(buf)? {
            0 => Ok(Self::Default),
            1 => Ok(Self::Verify),
            2 => Ok(Self::Sender),
            3 => Ok(Self::Proof),
            _ => Err(rlp::Error::Custom("invalid frame mode")),
        }
    }
}

impl Encodable for FrameLimits {
    fn encode(&self, out: &mut dyn BufMut) {
        Header {
            list: true,
            payload_length: self.execution.length() + self.state.length(),
        }
        .encode(out);
        self.execution.encode(out);
        self.state.encode(out);
    }

    fn length(&self) -> usize {
        Header {
            list: true,
            payload_length: self.execution.length() + self.state.length(),
        }
        .length_with_payload()
    }
}

impl Decodable for FrameLimits {
    fn decode(buf: &mut &[u8]) -> rlp::Result<Self> {
        let mut payload = Header::decode_bytes(buf, true)?;
        let limits = Self {
            execution: Decodable::decode(&mut payload)?,
            state: Decodable::decode(&mut payload)?,
        };
        ensure_consumed(payload)?;
        Ok(limits)
    }
}

impl Encodable for Frame {
    fn encode(&self, out: &mut dyn BufMut) {
        self.encode_with(out, false);
    }

    fn length(&self) -> usize {
        self.encoded_length(false)
    }
}

impl Decodable for Frame {
    fn decode(buf: &mut &[u8]) -> rlp::Result<Self> {
        let mut payload = Header::decode_bytes(buf, true)?;
        let frame = Self {
            mode: Decodable::decode(&mut payload)?,
            flags: Decodable::decode(&mut payload)?,
            target: decode_target(&mut payload)?,
            limits: Decodable::decode(&mut payload)?,
            value: Decodable::decode(&mut payload)?,
            data: Decodable::decode(&mut payload)?,
        };
        ensure_consumed(payload)?;
        Ok(frame)
    }
}

fn decode_target(buf: &mut &[u8]) -> rlp::Result<Option<Address>> {
    if let Some((&EMPTY_STRING_CODE, rest)) = buf.split_first() {
        *buf = rest;
        return Ok(None);
    }
    Address::decode(buf).map(Some)
}

pub(crate) fn ensure_consumed(payload: &[u8]) -> rlp::Result<()> {
    if payload.is_empty() {
        Ok(())
    } else {
        Err(rlp::Error::UnexpectedLength)
    }
}

#[cfg(test)]
mod tests {
    use alloy::primitives::{address, hex};

    use super::*;

    #[test]
    fn frame_round_trips() {
        let frames = [
            Frame::call(
                address!("0x3333333333333333333333333333333333333333"),
                U256::from(7),
                Bytes::from_static(&[0x00, 0x80, 0xff]),
            )
            .with_limits(30_000, 183_600)
            .atomic(),
            Frame::verify(None, ApprovalScope::ExecutionAndPayment, Bytes::new()),
            Frame::proof(
                Address::repeat_byte(0x22),
                B256::repeat_byte(1),
                B256::ZERO,
                65,
            ),
            Frame::expiry(1_800_000_000),
        ];

        for frame in frames {
            let encoded = rlp::encode(&frame);
            assert_eq!(encoded.len(), frame.length());
            assert_eq!(Frame::decode(&mut encoded.as_slice()).unwrap(), frame);
        }
    }

    #[test]
    fn encodes_like_the_specification() {
        // First frame of the EIP's `no-proofs` transaction hash vector.
        let frame = Frame::verify(
            None,
            ApprovalScope::ExecutionAndPayment,
            Bytes::from_static(&hex!("12345678")),
        )
        .with_limits(80_000, 0);

        assert_eq!(
            rlp::encode(&frame),
            hex!("cf010380c58301388080808412345678")
        );
    }

    #[test]
    fn elision_replaces_the_proof_with_its_length() {
        let frame = Frame::proof(
            Address::repeat_byte(0x22),
            B256::repeat_byte(1),
            B256::ZERO,
            2,
        );
        let mut elided = Vec::new();
        frame.encode_with(&mut elided, true);

        assert_eq!(elided.len(), frame.encoded_length(true));
        // `[claim, 2]` in place of the 66-byte data string.
        assert!(
            elided.ends_with(&[&[0xf8, 0x43, 0xb8, 0x40][..], &frame.data[..64], &[0x02]].concat())
        );
    }

    #[test]
    fn elision_leaves_other_modes_untouched() {
        let frame = Frame::call(
            Address::repeat_byte(1),
            U256::ZERO,
            Bytes::from(vec![7; 80]),
        );
        let mut elided = Vec::new();
        frame.encode_with(&mut elided, true);

        assert_eq!(elided, rlp::encode(&frame));
    }

    #[test]
    fn decode_rejects_malformed_frames() {
        assert_eq!(rlp::encode(Frame::default()), hex!("c8808080c280808080"));

        let malformed = [
            // Mode 4.
            (
                &hex!("c8048080c280808080")[..],
                rlp::Error::Custom("invalid frame mode"),
            ),
            // Flags above a byte.
            (&hex!("ca8082010080c280808080"), rlp::Error::Overflow),
            // A 2-byte target.
            (
                &hex!("ca808082aaaac280808080"),
                rlp::Error::UnexpectedLength,
            ),
            // A third gas limit.
            (&hex!("c9808080c38080808080"), rlp::Error::UnexpectedLength),
            // A seventh field.
            (&hex!("c9808080c28080808080"), rlp::Error::UnexpectedLength),
        ];

        for (encoded, error) in malformed {
            assert_eq!(Frame::decode(&mut &*encoded), Err(error));
        }
    }

    #[test]
    fn claim_requires_a_proof_frame_with_a_full_claim() {
        let key = B256::repeat_byte(9);
        let msg = B256::repeat_byte(8);

        assert_eq!(
            Frame::proof(Address::ZERO, key, msg, 0).claim(),
            Some((key, msg))
        );
        assert_eq!(
            Frame {
                mode: FrameMode::Proof,
                data: Bytes::from(vec![1; 63]),
                ..Frame::default()
            }
            .claim(),
            None
        );
        assert_eq!(
            Frame::call(Address::ZERO, U256::ZERO, Bytes::from(vec![1; 64])).claim(),
            None
        );
    }

    #[test]
    fn allowed_scope_ignores_the_atomic_batch_flag() {
        let frame = Frame {
            flags: 0x6,
            ..Frame::default()
        };

        assert_eq!(frame.allowed_scope(), ApprovalScope::Execution);
        assert!(frame.is_atomic_batch());
    }
}
