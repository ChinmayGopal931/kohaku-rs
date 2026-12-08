use alloy::primitives::{Address, B256};

use crate::{
    constants::{
        LEANSPHINCS_PROOF_LENGTH, LEANSPHINCS_VERIFIER, LEANSPHINCS_VERIFIER_GAS,
        P256_PROOF_LENGTH, P256_VERIFIER, P256_VERIFIER_GAS, SECP256K1_PROOF_LENGTH,
        SECP256K1_VERIFIER, SECP256K1_VERIFIER_GAS, WARM_ACCOUNT_ACCESS_COST,
    },
    tx::Frame,
};

/// A verifier the protocol evaluates natively, with a fixed proof encoding and gas cost.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ProtocolVerifier {
    Secp256k1,
    P256,
    LeanSphincs,
}

impl ProtocolVerifier {
    /// The protocol verifier at `address`, if it is one.
    #[must_use]
    pub fn from_address(address: Address) -> Option<Self> {
        [Self::Secp256k1, Self::P256, Self::LeanSphincs]
            .into_iter()
            .find(|verifier| verifier.address() == address)
    }

    #[must_use]
    pub const fn address(self) -> Address {
        match self {
            Self::Secp256k1 => SECP256K1_VERIFIER,
            Self::P256 => P256_VERIFIER,
            Self::LeanSphincs => LEANSPHINCS_VERIFIER,
        }
    }

    /// The exact length of the proofs the verifier accepts.
    #[must_use]
    pub const fn proof_len(self) -> usize {
        match self {
            Self::Secp256k1 => SECP256K1_PROOF_LENGTH,
            Self::P256 => P256_PROOF_LENGTH,
            Self::LeanSphincs => LEANSPHINCS_PROOF_LENGTH,
        }
    }

    /// The gas the verifier charges, whatever its input.
    #[must_use]
    pub const fn gas(self) -> u64 {
        match self {
            Self::Secp256k1 => SECP256K1_VERIFIER_GAS,
            Self::P256 => P256_VERIFIER_GAS,
            Self::LeanSphincs => LEANSPHINCS_VERIFIER_GAS,
        }
    }

    /// The execution gas of a proof frame for the verifier: its cost and the warm access
    /// charged at frame entry.
    ///
    /// A proof frame is charged its whole limit, so this is the limit to declare.
    #[must_use]
    pub const fn frame_gas(self) -> u64 {
        self.gas() + WARM_ACCOUNT_ACCESS_COST
    }

    /// An unsigned proof frame claiming that `key` authorizes `msg`.
    ///
    /// A zero `msg` stands for the transaction's signature hash.
    #[must_use]
    pub fn proof_frame(self, key: B256, msg: B256) -> Frame {
        Frame::proof(self.address(), key, msg, self.proof_len()).with_limits(self.frame_gas(), 0)
    }
}

#[cfg(test)]
mod tests {
    use alloy::primitives::U256;

    use super::*;

    #[test]
    fn protocol_verifiers_match_the_specification() {
        let table = [
            (ProtocolVerifier::Secp256k1, 0x81a1_u16, 65, 3_000, 3_100),
            (ProtocolVerifier::P256, 0x81a2, 128, 6_900, 7_000),
            (ProtocolVerifier::LeanSphincs, 0x81a3, 7_740, 13_200, 13_300),
        ];

        for (verifier, address, proof_len, gas, frame_gas) in table {
            let address = Address::left_padding_from(&address.to_be_bytes());
            assert_eq!(verifier.address(), address);
            assert_eq!(ProtocolVerifier::from_address(address), Some(verifier));
            assert_eq!(verifier.proof_len(), proof_len);
            assert_eq!(verifier.gas(), gas);
            assert_eq!(verifier.frame_gas(), frame_gas);
        }
        assert_eq!(ProtocolVerifier::from_address(Address::ZERO), None);
    }

    #[test]
    fn proof_frame_reserves_the_proof() {
        let key = B256::repeat_byte(7);
        let frame = ProtocolVerifier::LeanSphincs.proof_frame(key, B256::ZERO);

        assert!(frame.is_proof());
        assert_eq!(frame.target, Some(LEANSPHINCS_VERIFIER));
        assert_eq!(frame.claim(), Some((key, B256::ZERO)));
        assert_eq!(frame.data.len(), 64 + 7_740);
        assert_eq!((frame.limits.execution, frame.limits.state), (13_300, 0));
        assert_eq!((frame.flags, frame.value), (0, U256::ZERO));
    }
}
