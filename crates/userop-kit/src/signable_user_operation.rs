use alloy::{
    dyn_abi::{Eip712Domain, TypedData},
    primitives::{Address, B256, Signature},
    signers::Signer,
    sol_types::SolStruct,
};
use serde::{Deserialize, Serialize};

use crate::{
    entry_point::entry_point_domain,
    signed_user_operation::SignedUserOperation,
    user_operation::{Eip7702Auth, PackedUserOperation, UserOperation},
};

/// A signable `UserOperation`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SignableUserOperation {
    pub user_op: UserOperation,
    entry_point: Address,
    chain_id: u64,
}

#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum SignableUserOperationError {
    #[error("Signer Error: {0}")]
    Signer(#[from] alloy::signers::Error),
    #[error("Signature Error: {0}")]
    Signature(#[from] alloy::primitives::SignatureError),
    #[error("EIP-7702 authorization is not signed")]
    UnsignedAuthorization,
    #[error("Recovered address {recovered} does not match owner {owner}")]
    SignatureOwnerMismatch { owner: Address, recovered: Address },
}

impl SignableUserOperation {
    pub fn new(
        user_op: UserOperation,
        entry_point: Address,
        chain_id: u64,
    ) -> SignableUserOperation {
        SignableUserOperation {
            user_op,
            entry_point,
            chain_id,
        }
    }

    /// Returns the 4337 EntryPoint address for this `UserOperation`.
    pub fn entry_point(&self) -> Address {
        self.entry_point
    }

    /// Computes the EIP-712 signing hash for this `UserOperation`.
    pub fn signing_hash(&self) -> B256 {
        PackedUserOperation::for_hash(&self.user_op).eip712_signing_hash(&self.domain())
    }

    /// Returns the EIP-712 payload for external `UserOperation` signing.
    pub fn typed_data(&self) -> TypedData {
        TypedData::from_struct(
            &PackedUserOperation::for_hash(&self.user_op),
            Some(self.domain()),
        )
    }

    /// Signs the `UserOperation` with the provided signer.
    pub async fn sign<S: Signer + ?Sized>(
        &self,
        signer: &S,
    ) -> Result<SignedUserOperation, SignableUserOperationError> {
        let mut user_op = self.user_op.clone();

        user_op.signature = signer
            .sign_hash(&self.signing_hash())
            .await?
            .as_bytes()
            .into();

        user_op.authorization = match user_op.authorization {
            Eip7702Auth::Unsigned(auth) => {
                let auth_hash = auth.signature_hash();
                let auth_sig = signer.sign_hash(&auth_hash).await?;
                Eip7702Auth::Signed(auth.into_signed(auth_sig))
            }
            Eip7702Auth::Signed(auth) => Eip7702Auth::Signed(auth),
            Eip7702Auth::None => Eip7702Auth::None,
        };

        Ok(SignedUserOperation::new_unchecked(
            user_op,
            self.entry_point,
            self.chain_id,
        ))
    }

    /// Attaches the owner's signature to this operation.
    ///
    /// For EIP-7702 operations, the authorization must already be signed.
    ///
    /// # Errors
    /// Returns an error if recovery fails, the signature belongs to a different
    /// owner, or an EIP-7702 authorization remains unsigned.
    pub fn into_signed(
        mut self,
        owner: Address,
        signature: Signature,
    ) -> Result<SignedUserOperation, SignableUserOperationError> {
        if signature.recover_address_from_prehash(&self.signing_hash())? != owner {
            return Err(SignableUserOperationError::SignatureOwnerMismatch {
                owner,
                recovered: signature.recover_address_from_prehash(&self.signing_hash())?,
            });
        }

        if matches!(self.user_op.authorization, Eip7702Auth::Unsigned(_)) {
            return Err(SignableUserOperationError::UnsignedAuthorization);
        }

        self.user_op.signature = signature.as_bytes().into();

        Ok(SignedUserOperation::new_unchecked(
            self.user_op,
            self.entry_point,
            self.chain_id,
        ))
    }

    fn domain(&self) -> Eip712Domain {
        entry_point_domain(self.entry_point, self.chain_id)
    }
}

#[cfg(all(test, native))]
mod tests {
    use alloy::{
        primitives::{Bytes, U256, address, b256},
        signers::{Signature, SignerSync, local::PrivateKeySigner},
    };

    use super::*;
    use crate::entry_point::{ENTRY_POINT_08, ENTRY_POINT_09};

    #[test]
    fn test_pack() {
        let op = test_user_operation();

        let packed = PackedUserOperation::from(&op.user_op);
        insta::assert_debug_snapshot!(packed);
    }

    #[test]
    fn test_hash() {
        let op = test_user_operation();
        let hash = op.signing_hash();
        insta::assert_debug_snapshot!(hash);
    }

    #[tokio::test]
    async fn test_sign() {
        let op = test_user_operation();
        let signer = PrivateKeySigner::from_bytes(&b256!(
            "0x00000000000000000000000000000000000000000000000000000000DEADBEEF"
        ))
        .unwrap();

        let signing_hash = op.signing_hash();
        let signed = op.sign(&signer).await.unwrap();
        let signature = signed.user_op().signature.clone();
        let signature = Signature::try_from(signature.as_ref()).expect("Invalid signature");
        insta::assert_debug_snapshot!(signature);

        let recovered = signature
            .recover_address_from_prehash(&signing_hash)
            .unwrap();
        assert_eq!(
            recovered,
            signer.address(),
            "Recovered address does not match signer address"
        );
    }

    #[test]
    fn typed_data_hash_matches_user_operation_signing_hash() {
        let operation = test_user_operation();

        assert_eq!(
            operation.typed_data().eip712_signing_hash().unwrap(),
            operation.signing_hash()
        );
    }

    #[test]
    fn v09_hash_leaves_out_the_paymaster_signature() {
        let mut operation = test_user_operation();
        operation.entry_point = ENTRY_POINT_09;
        operation.user_op.paymaster_signature = Some(Bytes::from_static(b"paymaster signature"));
        let hash = operation.signing_hash();

        // `getUserOpHash` of the v0.9 EntryPoint on mainnet.
        assert_eq!(
            hash,
            b256!("0xdb4c2b4214925956cc4e5597222bf36e9c3a8d7f7d72ac32195093b899fb8628")
        );
        assert_eq!(operation.typed_data().eip712_signing_hash().unwrap(), hash);

        operation.user_op.paymaster_signature = Some(Bytes::from_static(b"another signature"));
        assert_eq!(operation.signing_hash(), hash);
    }

    #[test]
    fn into_signed_preserves_the_separate_account_sender() {
        let operation = test_user_operation();
        let sender = operation.user_op.sender;
        let owner = owner();
        let hash = operation.signing_hash();
        let signature = owner.sign_hash_sync(&hash).unwrap();

        let signed = operation.into_signed(owner.address(), signature).unwrap();

        assert_eq!(signed.user_op().sender, sender);
        assert_ne!(signed.user_op().sender, owner.address());
        assert_eq!(signed.user_op().signature.as_ref(), signature.as_bytes());
    }

    #[test]
    fn into_signed_rejects_a_different_owner() {
        let operation = test_user_operation();
        let signer = owner();
        let signature = signer.sign_hash_sync(&operation.signing_hash()).unwrap();

        assert!(matches!(
            operation.into_signed(Address::ZERO, signature).unwrap_err(),
            SignableUserOperationError::SignatureOwnerMismatch { recovered, owner }
                if recovered == signer.address() && owner == Address::ZERO
        ));
    }

    #[test]
    fn into_signed_rejects_an_unsigned_authorization() {
        let mut operation = test_user_operation();
        operation.user_op.authorization = Eip7702Auth::Unsigned(alloy::rpc::types::Authorization {
            chain_id: U256::from(1),
            address: Address::repeat_byte(0x77),
            nonce: 9,
        });
        let owner = owner();
        let signature = owner.sign_hash_sync(&operation.signing_hash()).unwrap();

        assert!(matches!(
            operation
                .into_signed(owner.address(), signature)
                .unwrap_err(),
            SignableUserOperationError::UnsignedAuthorization,
        ));
    }

    #[test]
    fn into_signed_preserves_a_signed_authorization() {
        let mut operation = test_user_operation();
        let owner = owner();
        let authorization = alloy::rpc::types::Authorization {
            chain_id: U256::from(1),
            address: Address::repeat_byte(0x77),
            nonce: 9,
        };
        let signature = owner
            .sign_hash_sync(&authorization.signature_hash())
            .unwrap();
        operation.user_op.authorization = Eip7702Auth::Signed(authorization.into_signed(signature));
        let signature = owner.sign_hash_sync(&operation.signing_hash()).unwrap();

        let signed = operation.into_signed(owner.address(), signature).unwrap();

        assert!(matches!(
            signed.user_op().authorization,
            Eip7702Auth::Signed(_)
        ));
    }

    fn owner() -> PrivateKeySigner {
        PrivateKeySigner::from_bytes(&B256::repeat_byte(7)).unwrap()
    }

    fn test_user_operation() -> SignableUserOperation {
        SignableUserOperation {
            user_op: UserOperation {
                sender: address!("0x000000000000000000000000000000000000DEAD"),
                signature: Bytes::new(),
                nonce: U256::from(42),
                factory: Some(address!("0x000000000000000000000000000000000000BEEF")),
                factory_data: Some(Bytes::from_static(b"factory data")),
                call_data: Bytes::from_static(b"call data"),
                call_gas_limit: 100_000,
                verification_gas_limit: 50_000,
                pre_verification_gas: 10_000,
                max_fee_per_gas: 200,
                max_priority_fee_per_gas: 50,
                paymaster: Some(address!("0x000000000000000000000000000000000000FEED")),
                paymaster_verification_gas_limit: Some(20_000),
                paymaster_post_op_gas_limit: Some(30_000),
                paymaster_data: Some(Bytes::from_static(b"paymaster data")),
                paymaster_signature: None,
                authorization: Default::default(),
            },
            entry_point: ENTRY_POINT_08,
            chain_id: 1,
        }
    }
}
