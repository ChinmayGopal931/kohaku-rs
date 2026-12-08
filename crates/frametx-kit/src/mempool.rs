//! Static checks of the public mempool's rules for frame transactions.
//!
//! A node also verifies every proof and simulates the validation prefix against its state.
//! These checks cover what the transaction alone decides, so a transaction that fails them is
//! never relayed.

use crate::{
    constants::{MAX_VERIFY_GAS, MAX_VERIFY_STATE_GAS, WARM_ACCOUNT_ACCESS_COST},
    prefix::PrefixShape,
    proof::ProtocolVerifier,
    tx::{ApprovalScope, Frame, FrameMode, FrameTransaction, ValidationError},
};

/// The validation prefix of a transaction that passed [`check`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CheckedPrefix {
    pub shape: PrefixShape,
    /// Number of frames in the prefix. The execution body starts at this index.
    pub frames: usize,
    /// Execution gas the prefix declares, proof frames included.
    pub execution_gas: u64,
    /// State gas the prefix declares.
    pub state_gas: u64,
}

/// A public mempool rule that a frame transaction breaks.
///
/// Frames are named by their index.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum MempoolError {
    /// The transaction is invalid, whatever the mempool.
    #[error("Invalid transaction: {0}")]
    Invalid(#[from] ValidationError),
    #[error("Proof frame {index} holds a {actual}-byte proof, its verifier takes {expected}")]
    ProofLength {
        index: usize,
        expected: usize,
        actual: usize,
    },
    #[error("Proof frame {index} declares {declared} execution gas, its verifier needs {required}")]
    ProofGas {
        index: usize,
        required: u64,
        declared: u64,
    },
    #[error("Expiry verifier frame {0} is not the first frame after the proof frames")]
    MisplacedExpiryVerifier(usize),
    #[error("Deploy frame {0} is not the first frame after the proof and expiry verifier frames")]
    MisplacedDeploy(usize),
    #[error("Frame {0} sets the atomic batch flag in the validation prefix")]
    AtomicBatchInPrefix(usize),
    #[error("Frame {0} is not the self_verify or only_verify frame of a recognized prefix")]
    UnrecognizedPrefix(usize),
    #[error("Frame {0} follows only_verify but is not a pay frame")]
    MissingPay(usize),
    #[error("No frame of the validation prefix approves payment")]
    NoPayer,
    #[error("Frame {0} targets a protocol verifier outside PROOF mode")]
    VerifierTarget(usize),
    #[error(
        "Frame {index} declares {declared} execution gas, below the entry access charge of {min}",
        min = WARM_ACCOUNT_ACCESS_COST
    )]
    EntryGas { index: usize, declared: u64 },
    #[error(
        "Validation prefix declares {0} execution gas, above the limit of {max}",
        max = MAX_VERIFY_GAS
    )]
    VerifyGas(u64),
    #[error(
        "Validation prefix declares {0} state gas, above the limit of {max}",
        max = MAX_VERIFY_STATE_GAS
    )]
    VerifyStateGas(u64),
    #[error("VERIFY frame {0} follows the validation prefix")]
    VerifyAfterPrefix(usize),
}

/// Checks the rules of the public mempool that need no chain state: the transaction's static
/// validity, the shape of its validation prefix, the proof lengths and gas of protocol
/// verifiers, prefix frames that cannot run, and the prefix's gas limits.
///
/// No proof is verified.
///
/// # Errors
/// Returns the first rule the transaction breaks.
pub fn check(tx: &FrameTransaction) -> Result<CheckedPrefix, MempoolError> {
    tx.validate()?;

    let frames = &tx.frames;
    let mut index = 0;
    while let Some(frame) = frames.get(index).filter(|frame| frame.is_proof()) {
        check_proof(tx, index, frame)?;
        index += 1;
    }
    if frames.get(index).is_some_and(Frame::is_expiry_verifier) {
        index += 1;
    }
    let deploy = frames
        .get(index)
        .filter(|frame| frame.mode == FrameMode::Default);
    if let Some(deploy) = deploy {
        if deploy.is_atomic_batch() {
            return Err(MempoolError::AtomicBatchInPrefix(index));
        }
        if deploy.flags != 0 {
            return Err(MempoolError::UnrecognizedPrefix(index));
        }
        index += 1;
    }

    let verify = frames.get(index).ok_or(MempoolError::NoPayer)?;
    let payer = match (verify.mode, verify.allowed_scope()) {
        (FrameMode::Verify, ApprovalScope::ExecutionAndPayment) => index,
        (FrameMode::Verify, ApprovalScope::Execution) => {
            let pay = frames.get(index + 1).ok_or(MempoolError::NoPayer)?;
            if pay.mode != FrameMode::Verify || pay.allowed_scope() != ApprovalScope::Payment {
                return Err(MempoolError::MissingPay(index + 1));
            }
            index + 1
        }
        _ if verify.is_expiry_verifier() => {
            return Err(MempoolError::MisplacedExpiryVerifier(index));
        }
        (FrameMode::Default, _) => return Err(MempoolError::MisplacedDeploy(index)),
        _ => return Err(MempoolError::UnrecognizedPrefix(index)),
    };

    let (prefix, body) = frames.split_at(payer + 1);
    for (index, frame) in prefix.iter().enumerate() {
        check_entry(tx, index, frame)?;
    }
    let prefix = CheckedPrefix {
        shape: match (deploy.is_some(), payer == index) {
            (false, true) => PrefixShape::SelfRelay,
            (true, true) => PrefixShape::SelfRelayDeploy,
            (false, false) => PrefixShape::Paymaster,
            (true, false) => PrefixShape::PaymasterDeploy,
        },
        frames: prefix.len(),
        // `validate` bounds the sum of every frame's limits.
        execution_gas: prefix.iter().map(|frame| frame.limits.execution).sum(),
        state_gas: prefix.iter().map(|frame| frame.limits.state).sum(),
    };
    if prefix.execution_gas > MAX_VERIFY_GAS {
        return Err(MempoolError::VerifyGas(prefix.execution_gas));
    }
    if prefix.state_gas > MAX_VERIFY_STATE_GAS {
        return Err(MempoolError::VerifyStateGas(prefix.state_gas));
    }
    if let Some(verify) = body
        .iter()
        .position(|frame| frame.mode == FrameMode::Verify)
    {
        return Err(MempoolError::VerifyAfterPrefix(prefix.frames + verify));
    }
    Ok(prefix)
}

/// A prefix frame halts at entry if it calls a protocol verifier outside `PROOF` mode or cannot
/// pay for the access to its target, which makes the transaction invalid or leaves the prefix
/// with a failed frame.
fn check_entry(tx: &FrameTransaction, index: usize, frame: &Frame) -> Result<(), MempoolError> {
    let target = frame.resolved_target(tx.sender);
    if !frame.is_proof() && ProtocolVerifier::from_address(target).is_some() {
        return Err(MempoolError::VerifierTarget(index));
    }
    if frame.limits.execution < WARM_ACCOUNT_ACCESS_COST {
        return Err(MempoolError::EntryGas {
            index,
            declared: frame.limits.execution,
        });
    }
    Ok(())
}

/// A protocol verifier rejects a proof of another length and a frame that cannot pay it.
fn check_proof(tx: &FrameTransaction, index: usize, frame: &Frame) -> Result<(), MempoolError> {
    let Some(verifier) = ProtocolVerifier::from_address(frame.resolved_target(tx.sender)) else {
        return Ok(());
    };

    let actual = frame.claim_and_proof().1.len();
    if actual != verifier.proof_len() {
        return Err(MempoolError::ProofLength {
            index,
            expected: verifier.proof_len(),
            actual,
        });
    }
    if frame.limits.execution < verifier.frame_gas() {
        return Err(MempoolError::ProofGas {
            index,
            required: verifier.frame_gas(),
            declared: frame.limits.execution,
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use alloy::primitives::{Address, B256, Bytes, U256};

    use super::*;
    use crate::{
        constants::{ATOMIC_BATCH_FLAG, NEW_ACCOUNT_STATE_GAS},
        prefix::ValidationPrefix,
        tx::FrameLimits,
    };

    const SENDER: Address = Address::repeat_byte(0x11);
    const PAYMASTER: Address = Address::repeat_byte(0x44);
    const OWNER: Address = Address::repeat_byte(0x45);
    const FACTORY: Address = Address::repeat_byte(0x55);

    fn tx(frames: impl IntoIterator<Item = Frame>) -> FrameTransaction {
        FrameTransaction {
            chain_id: 1,
            sender: SENDER,
            frames: frames.into_iter().collect(),
            ..FrameTransaction::default()
        }
    }

    fn call() -> Frame {
        Frame::call(Address::repeat_byte(0x33), U256::from(1), Bytes::new()).with_limits(21_000, 0)
    }

    fn proof() -> Frame {
        ProtocolVerifier::Secp256k1.proof_frame(SENDER.into_word(), B256::ZERO)
    }

    fn self_verify() -> Frame {
        Frame::verify(None, ApprovalScope::ExecutionAndPayment, Bytes::new()).with_limits(100, 0)
    }

    fn only_verify() -> Frame {
        Frame::verify(None, ApprovalScope::Execution, Bytes::new()).with_limits(100, 0)
    }

    fn pay() -> Frame {
        Frame::verify(Some(PAYMASTER), ApprovalScope::Payment, Bytes::new()).with_limits(30_000, 0)
    }

    fn deploy() -> Frame {
        Frame::entry_point(FACTORY, Bytes::from_static(&[1, 2, 3])).with_limits(50_000, 300_000)
    }

    fn deploy_limits() -> FrameLimits {
        FrameLimits::new(50_000, 300_000)
    }

    #[test]
    fn recognizes_the_four_prefixes() {
        let self_relay = ValidationPrefix::self_relay().with_default_code(SENDER);
        let paymaster = ValidationPrefix::canonical_paymaster(PAYMASTER, OWNER)
            .with_default_code(SENDER)
            .with_pay_limits(FrameLimits::new(30_000, NEW_ACCOUNT_STATE_GAS));
        let deploying = |prefix: ValidationPrefix| {
            prefix.with_deploy(FACTORY, Bytes::from_static(&[1, 2, 3]), deploy_limits())
        };
        let cases = [
            (self_relay.clone(), PrefixShape::SelfRelay, 2, 3_200, 0),
            (
                deploying(self_relay),
                PrefixShape::SelfRelayDeploy,
                3,
                53_200,
                300_000,
            ),
            (
                paymaster.clone(),
                PrefixShape::Paymaster,
                4,
                36_300,
                183_600,
            ),
            (
                deploying(paymaster),
                PrefixShape::PaymasterDeploy,
                5,
                86_300,
                483_600,
            ),
        ];

        for (prefix, shape, frames, execution_gas, state_gas) in cases {
            assert_eq!(prefix.shape(), shape);
            let tx = tx(prefix.into_frames().into_iter().chain([call(), call()]));

            assert_eq!(
                check(&tx),
                Ok(CheckedPrefix {
                    shape,
                    frames,
                    execution_gas,
                    state_gas
                })
            );
        }
    }

    #[test]
    fn prefix_frames_follow_the_mempool_order() {
        let frames = ValidationPrefix::canonical_paymaster(PAYMASTER, OWNER)
            .with_default_code(SENDER)
            .with_deploy(FACTORY, Bytes::new(), deploy_limits())
            .with_expiry(1_800_000_000, 2_500)
            .with_pay_limits(FrameLimits::new(30_000, 0))
            .into_frames();

        assert_eq!(frames[0].claim(), Some((OWNER.into_word(), B256::ZERO)));
        assert_eq!(frames[1].claim(), Some((SENDER.into_word(), B256::ZERO)));
        assert!(frames[2].is_expiry_verifier());
        assert_eq!(frames[2].data.as_ref(), 1_800_000_000_u64.to_be_bytes());
        assert_eq!(
            (frames[3].mode, frames[3].target),
            (FrameMode::Default, Some(FACTORY))
        );
        assert_eq!(frames[4], only_verify());
        assert_eq!(frames[5], pay());
        assert_eq!(check(&tx(frames)).map(|prefix| prefix.frames), Ok(6));
    }

    #[test]
    fn skips_proof_and_expiry_frames_when_matching_the_shape() {
        let contract_proof = Frame::proof(
            Address::repeat_byte(0x77),
            B256::repeat_byte(1),
            B256::ZERO,
            900,
        )
        .with_limits(40_000, 0);
        let frames = [
            proof(),
            contract_proof,
            Frame::expiry(1_800_000_000).with_limits(2_500, 0),
            self_verify(),
            call(),
        ];

        assert_eq!(
            check(&tx(frames)),
            Ok(CheckedPrefix {
                shape: PrefixShape::SelfRelay,
                frames: 4,
                execution_gas: 3_100 + 40_000 + 2_500 + 100,
                state_gas: 0
            })
        );
    }

    #[test]
    fn reports_static_invalidity() {
        assert_eq!(
            check(&tx([self_verify(), proof()])),
            Err(MempoolError::Invalid(ValidationError::ProofNotLeading(1)))
        );
        assert_eq!(
            check(&tx([])),
            Err(MempoolError::Invalid(ValidationError::FrameCount(0)))
        );
    }

    #[test]
    fn rejects_protocol_verifier_proofs_that_cannot_hold() {
        let short = Frame::proof(
            ProtocolVerifier::Secp256k1.address(),
            SENDER.into_word(),
            B256::ZERO,
            64,
        )
        .with_limits(3_100, 0);
        assert_eq!(
            check(&tx([short, self_verify()])),
            Err(MempoolError::ProofLength {
                index: 0,
                expected: 65,
                actual: 64
            })
        );

        let underpaid = proof().with_limits(3_099, 0);
        assert_eq!(
            check(&tx([proof(), underpaid, self_verify()])),
            Err(MempoolError::ProofGas {
                index: 1,
                required: 3_100,
                declared: 3_099
            })
        );
    }

    #[test]
    fn rejects_unrecognized_prefixes() {
        let no_scope = Frame::verify(None, ApprovalScope::None, Bytes::new());
        let pay_first = [proof(), pay(), only_verify()];
        let scoped_deploy = Frame {
            flags: ApprovalScope::Payment as u8,
            ..deploy()
        };

        assert_eq!(
            check(&tx([proof(), call()])),
            Err(MempoolError::UnrecognizedPrefix(1))
        );
        assert_eq!(
            check(&tx([proof(), no_scope, self_verify()])),
            Err(MempoolError::UnrecognizedPrefix(1))
        );
        assert_eq!(
            check(&tx(pay_first)),
            Err(MempoolError::UnrecognizedPrefix(1))
        );
        assert_eq!(
            check(&tx([proof(), scoped_deploy, self_verify()])),
            Err(MempoolError::UnrecognizedPrefix(1))
        );
    }

    #[test]
    fn rejects_prefixes_that_never_approve_payment() {
        assert_eq!(check(&tx([proof()])), Err(MempoolError::NoPayer));
        assert_eq!(check(&tx([proof(), deploy()])), Err(MempoolError::NoPayer));
        assert_eq!(
            check(&tx([proof(), only_verify()])),
            Err(MempoolError::NoPayer)
        );
        assert_eq!(
            check(&tx([proof(), only_verify(), call()])),
            Err(MempoolError::MissingPay(2))
        );
        assert_eq!(
            check(&tx([proof(), only_verify(), self_verify()])),
            Err(MempoolError::MissingPay(2))
        );
    }

    #[test]
    fn rejects_misplaced_deploy_and_expiry_frames() {
        let expiry = Frame::expiry(1_800_000_000).with_limits(2_500, 0);

        assert_eq!(
            check(&tx([proof(), deploy(), deploy(), self_verify()])),
            Err(MempoolError::MisplacedDeploy(2))
        );
        assert_eq!(
            check(&tx([proof(), deploy(), expiry.clone(), self_verify()])),
            Err(MempoolError::MisplacedExpiryVerifier(2))
        );
        assert_eq!(
            check(&tx([proof(), only_verify(), deploy(), pay()])),
            Err(MempoolError::MissingPay(2))
        );
        assert_eq!(
            check(&tx([proof(), self_verify(), expiry])),
            Err(MempoolError::VerifyAfterPrefix(2))
        );
    }

    #[test]
    fn rejects_an_atomic_batch_in_the_prefix() {
        let batched = Frame {
            flags: ATOMIC_BATCH_FLAG,
            ..deploy()
        };

        // The batch runs into the execution body, which the static constraints allow.
        assert_eq!(
            check(&tx([proof(), batched.clone(), call(), self_verify()])),
            Err(MempoolError::AtomicBatchInPrefix(1))
        );
        assert_eq!(
            tx([proof(), batched, call(), self_verify()]).validate(),
            Ok(())
        );
    }

    #[test]
    fn rejects_prefix_frames_that_target_a_protocol_verifier() {
        let verifier = Some(ProtocolVerifier::Secp256k1.address());
        let to_verifier = |frame: Frame| Frame {
            target: verifier,
            ..frame
        };

        assert_eq!(
            check(&tx([proof(), only_verify(), to_verifier(pay())])),
            Err(MempoolError::VerifierTarget(2))
        );
        assert_eq!(
            check(&tx([proof(), to_verifier(deploy()), self_verify()])),
            Err(MempoolError::VerifierTarget(1))
        );
        // Outside the prefix the frame fails, but the transaction stays valid.
        assert!(check(&tx([proof(), self_verify(), to_verifier(call())])).is_ok());
    }

    #[test]
    fn rejects_prefix_frames_that_cannot_pay_their_entry_access() {
        let contract_proof = Frame::proof(
            Address::repeat_byte(0x77),
            B256::repeat_byte(1),
            B256::ZERO,
            900,
        );
        let expiry = Frame::expiry(1_800_000_000);
        let cases = [
            (vec![contract_proof, self_verify()], 0),
            (vec![proof(), expiry, self_verify()], 1),
            (
                vec![proof(), deploy().with_limits(0, 300_000), self_verify()],
                1,
            ),
            (vec![proof(), self_verify().with_limits(0, 0)], 1),
            (vec![proof(), only_verify().with_limits(0, 0), pay()], 1),
            (
                vec![proof(), only_verify(), pay().with_limits(0, 183_600)],
                2,
            ),
        ];

        for (frames, index) in cases {
            assert_eq!(
                check(&tx(frames)),
                Err(MempoolError::EntryGas { index, declared: 0 })
            );
        }
        assert_eq!(
            check(&tx([proof(), self_verify().with_limits(99, 0)])),
            Err(MempoolError::EntryGas {
                index: 1,
                declared: 99
            })
        );
        assert!(check(&tx([proof(), self_verify(), call().with_limits(0, 0)])).is_ok());
    }

    #[test]
    fn bounds_the_gas_of_the_prefix() {
        let at_limit = [
            proof(),
            self_verify().with_limits(MAX_VERIFY_GAS - 3_100, MAX_VERIFY_STATE_GAS),
            call().with_limits(1_000_000, 1_000_000),
        ];
        assert_eq!(
            check(&tx(at_limit.clone())).map(|prefix| (prefix.execution_gas, prefix.state_gas)),
            Ok((MAX_VERIFY_GAS, MAX_VERIFY_STATE_GAS))
        );

        let mut execution = at_limit.clone();
        execution[1].limits.execution += 1;
        assert_eq!(
            check(&tx(execution)),
            Err(MempoolError::VerifyGas(MAX_VERIFY_GAS + 1))
        );

        let mut state = at_limit;
        state[1].limits.state += 1;
        assert_eq!(
            check(&tx(state)),
            Err(MempoolError::VerifyStateGas(MAX_VERIFY_STATE_GAS + 1))
        );
    }

    #[test]
    fn rejects_verify_frames_after_the_prefix() {
        assert_eq!(
            check(&tx([proof(), self_verify(), call(), pay()])),
            Err(MempoolError::VerifyAfterPrefix(3))
        );
        assert_eq!(
            check(&tx([proof(), only_verify(), pay(), pay()])),
            Err(MempoolError::VerifyAfterPrefix(3))
        );
    }
}
