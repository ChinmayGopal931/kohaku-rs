use crate::{
    constants::{
        APPROVE_EXECUTION, APPROVE_SCOPE_MASK, ATOMIC_BATCH_FLAG, EXPIRY_DATA_LENGTH, MAX_FRAMES,
        PROOF_CLAIM_LENGTH, TX_MAX_GAS_LIMIT, VERSIONED_HASH_VERSION_KZG,
    },
    tx::{Frame, FrameMode, FrameTransaction},
};

/// A static validity constraint that a frame transaction breaks.
///
/// Frames are named by their index.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ValidationError {
    #[error("Nonce must be below 2^64 - 1")]
    NonceTooHigh,
    #[error("Expected 1 to {max} frames, found {0}", max = MAX_FRAMES)]
    FrameCount(usize),
    #[error("Blob versioned hash {0} is not a KZG versioned hash")]
    BlobVersion(usize),
    #[error("Gas limits overflow at frame {0}")]
    GasOverflow(usize),
    #[error("Frame {0} carries value outside SENDER mode")]
    ValueOutsideSender(usize),
    #[error("Proof frame {0} follows a frame of another mode")]
    ProofNotLeading(usize),
    #[error("Frame {index} sets flags {flags:#04x}, which its mode does not allow")]
    InvalidFlags { index: usize, flags: u8 },
    #[error("Proof frame {0} has a state gas limit")]
    ProofStateGas(usize),
    #[error("Proof frame {0} holds no claim")]
    MissingClaim(usize),
    #[error("Proof frame {0} has a zero key")]
    ZeroKey(usize),
    #[error("Frame {0} may approve execution but does not target the sender")]
    ApprovalTarget(usize),
    #[error("Frame {0} is a VERIFY frame in an atomic batch")]
    AtomicBatchVerify(usize),
    #[error("Frame {0} starts an atomic batch but is the last frame")]
    AtomicBatchUnterminated(usize),
    #[error("Frame {0} is in an atomic batch and has an approval scope")]
    AtomicBatchApproval(usize),
    #[error("Expiry verifier frame {0} must have no flags, no state gas and 8 bytes of data")]
    ExpiryVerifier(usize),
    #[error("Frame {0} is a second expiry verifier frame")]
    MultipleExpiryVerifiers(usize),
    #[error("Execution gas {0} exceeds the transaction gas cap {cap}", cap = TX_MAX_GAS_LIMIT)]
    GasCap(u64),
}

impl FrameTransaction {
    /// Checks the validity constraints that need no chain state.
    ///
    /// Blob count limits depend on the active fork and are not checked.
    ///
    /// # Errors
    /// Returns the first constraint the transaction breaks.
    pub fn validate(&self) -> Result<(), ValidationError> {
        if self.nonce == u64::MAX {
            return Err(ValidationError::NonceTooHigh);
        }
        if self.frames.is_empty() || self.frames.len() > MAX_FRAMES {
            return Err(ValidationError::FrameCount(self.frames.len()));
        }
        if let Some(index) = self
            .blob_versioned_hashes
            .iter()
            .position(|hash| hash[0] != VERSIONED_HASH_VERSION_KZG)
        {
            return Err(ValidationError::BlobVersion(index));
        }

        let mut total_gas = 0_u64;
        let mut expiry_verifier = false;
        for (index, frame) in self.frames.iter().enumerate() {
            total_gas = total_gas
                .checked_add(frame.limits.execution)
                .and_then(|gas| gas.checked_add(frame.limits.state))
                .ok_or(ValidationError::GasOverflow(index))?;
            self.validate_frame(index, frame)?;

            if frame.is_expiry_verifier() {
                if expiry_verifier {
                    return Err(ValidationError::MultipleExpiryVerifiers(index));
                }
                expiry_verifier = true;
            }
        }

        let used = self.execution_gas_cap_usage();
        if used > TX_MAX_GAS_LIMIT {
            return Err(ValidationError::GasCap(used));
        }
        Ok(())
    }

    fn validate_frame(&self, index: usize, frame: &Frame) -> Result<(), ValidationError> {
        let previous = index.checked_sub(1).map(|previous| &self.frames[previous]);
        let invalid_flags = ValidationError::InvalidFlags {
            index,
            flags: frame.flags,
        };

        if frame.mode != FrameMode::Sender && !frame.value.is_zero() {
            return Err(ValidationError::ValueOutsideSender(index));
        }

        if frame.is_proof() {
            if previous.is_some_and(|previous| !previous.is_proof()) {
                return Err(ValidationError::ProofNotLeading(index));
            }
            if frame.flags != 0 {
                return Err(invalid_flags);
            }
            if frame.limits.state != 0 {
                return Err(ValidationError::ProofStateGas(index));
            }
            if frame.data.len() < PROOF_CLAIM_LENGTH {
                return Err(ValidationError::MissingClaim(index));
            }
            if frame.data[..32] == [0; 32] {
                return Err(ValidationError::ZeroKey(index));
            }
        } else if frame.flags & !(APPROVE_SCOPE_MASK | ATOMIC_BATCH_FLAG) != 0 {
            return Err(invalid_flags);
        }

        if frame.flags & APPROVE_EXECUTION != 0 && frame.resolved_target(self.sender) != self.sender
        {
            return Err(ValidationError::ApprovalTarget(index));
        }

        if frame.is_atomic_batch() {
            if frame.mode == FrameMode::Verify {
                return Err(ValidationError::AtomicBatchVerify(index));
            }
            match self.frames.get(index + 1) {
                None => return Err(ValidationError::AtomicBatchUnterminated(index)),
                Some(next) if next.mode == FrameMode::Verify => {
                    return Err(ValidationError::AtomicBatchVerify(index + 1));
                }
                Some(_) => {}
            }
        }
        let in_batch = frame.is_atomic_batch() || previous.is_some_and(Frame::is_atomic_batch);
        if in_batch && frame.flags & APPROVE_SCOPE_MASK != 0 {
            return Err(ValidationError::AtomicBatchApproval(index));
        }

        if frame.is_expiry_verifier()
            && (frame.flags != 0
                || frame.limits.state != 0
                || frame.data.len() != EXPIRY_DATA_LENGTH)
        {
            return Err(ValidationError::ExpiryVerifier(index));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use alloy::primitives::{Address, B256, Bytes, U256};

    use super::*;
    use crate::{
        constants::{EXPIRY_VERIFIER, SECP256K1_VERIFIER},
        tx::ApprovalScope,
    };

    const SENDER: Address = Address::repeat_byte(0x11);

    fn proof() -> Frame {
        Frame::proof(SECP256K1_VERIFIER, SENDER.into_word(), B256::ZERO, 65).with_limits(3_100, 0)
    }

    fn self_verify() -> Frame {
        Frame::verify(None, ApprovalScope::ExecutionAndPayment, Bytes::new()).with_limits(100, 0)
    }

    fn call() -> Frame {
        Frame::call(Address::repeat_byte(0x33), U256::ZERO, Bytes::new()).with_limits(21_000, 0)
    }

    fn tx(frames: impl IntoIterator<Item = Frame>) -> FrameTransaction {
        FrameTransaction {
            chain_id: 1,
            sender: SENDER,
            frames: frames.into_iter().collect(),
            ..FrameTransaction::default()
        }
    }

    /// `[proof, self_verify, call]` with `edit` applied to the frame at `index`.
    fn edited(index: usize, edit: impl FnOnce(&mut Frame)) -> FrameTransaction {
        let mut tx = tx([proof(), self_verify(), call()]);
        edit(&mut tx.frames[index]);
        tx
    }

    #[test]
    fn accepts_the_specification_examples() {
        let sponsor = Address::repeat_byte(0x44);
        let examples = [
            // Example 1: simple transaction.
            vec![proof(), self_verify(), call()],
            // Example 1b: account deployment.
            vec![
                proof(),
                Frame::entry_point(Address::repeat_byte(0x55), Bytes::from_static(&[1])),
                self_verify(),
                call(),
            ],
            // Example 2: atomic approve and swap.
            vec![proof(), self_verify(), call().atomic(), call()],
            // Example 3: sponsored transaction with a post-op.
            vec![
                proof(),
                Frame::verify(None, ApprovalScope::Execution, Bytes::new()),
                Frame::verify(Some(sponsor), ApprovalScope::Payment, Bytes::new()),
                call(),
                Frame::entry_point(sponsor, Bytes::new()),
            ],
            // An expiry verifier frame, and the sender named explicitly.
            vec![
                proof(),
                Frame::expiry(1_800_000_000),
                Frame::verify(
                    Some(SENDER),
                    ApprovalScope::ExecutionAndPayment,
                    Bytes::new(),
                ),
            ],
        ];

        for frames in examples {
            assert_eq!(tx(frames).validate(), Ok(()));
        }
    }

    #[test]
    fn rejects_transaction_level_violations() {
        let valid = tx([proof(), self_verify(), call()]);

        let mut nonce = valid.clone();
        nonce.nonce = u64::MAX;
        assert_eq!(nonce.validate(), Err(ValidationError::NonceTooHigh));

        assert_eq!(tx([]).validate(), Err(ValidationError::FrameCount(0)));
        assert_eq!(
            tx(vec![call(); 65]).validate(),
            Err(ValidationError::FrameCount(65))
        );
        assert_eq!(tx(vec![call(); 64]).validate(), Ok(()));

        let mut blob = valid.clone();
        blob.blob_versioned_hashes = vec![B256::with_last_byte(1), B256::ZERO];
        blob.blob_versioned_hashes[0].0[0] = 0x01;
        assert_eq!(blob.validate(), Err(ValidationError::BlobVersion(1)));

        let mut overflow = valid.clone();
        overflow.frames[1].limits.state = u64::MAX;
        assert_eq!(overflow.validate(), Err(ValidationError::GasOverflow(1)));

        let mut cap = valid;
        cap.frames[2].limits.execution = TX_MAX_GAS_LIMIT;
        assert_eq!(
            cap.validate(),
            Err(ValidationError::GasCap(cap.execution_gas_cap_usage()))
        );
    }

    #[test]
    fn state_gas_is_exempt_from_the_gas_cap() {
        let tx = edited(2, |frame| frame.limits.state = 10 * TX_MAX_GAS_LIMIT);

        assert_eq!(tx.validate(), Ok(()));
    }

    #[test]
    fn rejects_value_outside_sender_frames() {
        for index in [0, 1] {
            let tx = edited(index, |frame| frame.value = U256::from(1));
            assert_eq!(
                tx.validate(),
                Err(ValidationError::ValueOutsideSender(index))
            );
        }
        assert_eq!(
            edited(2, |frame| frame.value = U256::from(1)).validate(),
            Ok(())
        );
    }

    #[test]
    fn rejects_malformed_proof_frames() {
        assert_eq!(
            tx([self_verify(), proof()]).validate(),
            Err(ValidationError::ProofNotLeading(1))
        );
        assert_eq!(
            edited(0, |frame| frame.flags = 0x1).validate(),
            Err(ValidationError::InvalidFlags {
                index: 0,
                flags: 0x1
            })
        );
        assert_eq!(
            edited(0, |frame| frame.limits.state = 1).validate(),
            Err(ValidationError::ProofStateGas(0))
        );
        assert_eq!(
            edited(0, |frame| frame.data = Bytes::from(vec![1; 63])).validate(),
            Err(ValidationError::MissingClaim(0))
        );
        assert_eq!(
            edited(0, |frame| frame.data = Bytes::from(vec![0; 64])).validate(),
            Err(ValidationError::ZeroKey(0))
        );
        // A claim needs no proof bytes to be well formed.
        let mut claim = vec![0; 64];
        claim[31] = 1;
        assert_eq!(
            edited(0, |frame| frame.data = claim.into()).validate(),
            Ok(())
        );
    }

    #[test]
    fn rejects_reserved_flags() {
        assert_eq!(
            edited(2, |frame| frame.flags = 0x8).validate(),
            Err(ValidationError::InvalidFlags {
                index: 2,
                flags: 0x8
            })
        );
    }

    #[test]
    fn execution_approval_requires_the_sender_as_target() {
        let other = Some(Address::repeat_byte(0x99));

        assert_eq!(
            edited(1, |frame| frame.target = other).validate(),
            Err(ValidationError::ApprovalTarget(1))
        );
        // Payment alone may be approved by any target.
        assert_eq!(
            tx([
                proof(),
                Frame::verify(None, ApprovalScope::Execution, Bytes::new()),
                Frame::verify(other, ApprovalScope::Payment, Bytes::new()),
            ])
            .validate(),
            Ok(())
        );
    }

    #[test]
    fn rejects_malformed_atomic_batches() {
        assert_eq!(
            tx([proof(), self_verify(), call().atomic()]).validate(),
            Err(ValidationError::AtomicBatchUnterminated(2))
        );
        assert_eq!(
            edited(1, |frame| frame.flags |= ATOMIC_BATCH_FLAG).validate(),
            Err(ValidationError::AtomicBatchVerify(1))
        );
        assert_eq!(
            tx([
                Frame::entry_point(Address::repeat_byte(0x55), Bytes::new()).atomic(),
                self_verify()
            ])
            .validate(),
            Err(ValidationError::AtomicBatchVerify(1))
        );

        let scoped = |frame: Frame| Frame {
            flags: frame.flags | ApprovalScope::Payment as u8,
            ..frame
        };
        assert_eq!(
            tx([proof(), self_verify(), scoped(call().atomic()), call()]).validate(),
            Err(ValidationError::AtomicBatchApproval(2))
        );
        assert_eq!(
            tx([proof(), self_verify(), call().atomic(), scoped(call())]).validate(),
            Err(ValidationError::AtomicBatchApproval(3))
        );
    }

    #[test]
    fn rejects_malformed_expiry_verifier_frames() {
        let expiry = |edit: fn(&mut Frame)| {
            let mut frame = Frame::expiry(1_800_000_000);
            edit(&mut frame);
            tx([proof(), frame, self_verify()])
        };

        assert_eq!(
            expiry(|frame| frame.flags = 0x1).validate(),
            Err(ValidationError::ExpiryVerifier(1))
        );
        assert_eq!(
            expiry(|frame| frame.limits.state = 1).validate(),
            Err(ValidationError::ExpiryVerifier(1))
        );
        assert_eq!(
            expiry(|frame| frame.data = Bytes::from(vec![0; 9])).validate(),
            Err(ValidationError::ExpiryVerifier(1))
        );
        assert_eq!(
            tx([Frame::expiry(1), Frame::expiry(2), self_verify()]).validate(),
            Err(ValidationError::MultipleExpiryVerifiers(1))
        );
        // Only VERIFY frames are expiry verifier frames.
        assert_eq!(
            tx([
                proof(),
                self_verify(),
                Frame::call(EXPIRY_VERIFIER, U256::ZERO, Bytes::new())
            ])
            .validate(),
            Ok(())
        );
    }
}
