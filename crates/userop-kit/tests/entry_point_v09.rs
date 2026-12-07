#![cfg(not(target_arch = "wasm32"))]

use alloy::{
    primitives::{Address, B256, Bytes, U256},
    sol,
};
use kohaku_fork_kit::Fork;
use kohaku_userop_kit::{SignedUserOperation, UserOperation};

sol! {
    #[sol(rpc)]
    contract EntryPoint {
        struct PackedUserOperation {
            address sender;
            uint256 nonce;
            bytes initCode;
            bytes callData;
            bytes32 accountGasLimits;
            uint256 preVerificationGas;
            bytes32 gasFees;
            bytes paymasterAndData;
            bytes signature;
        }

        function getUserOpHash(PackedUserOperation calldata userOp) external view returns (bytes32);
    }
}

#[tokio::test]
async fn hash_matches_entry_point_v09_user_op_hash() -> anyhow::Result<()> {
    let fork = Fork::spawn().await?;
    let entry_point = EntryPoint::new(fork.entry_point_v09().await?, fork.provider());
    let user_op = UserOperation {
        sender: Address::repeat_byte(0x11),
        nonce: U256::from(1),
        factory: Some(Address::repeat_byte(0x22)),
        factory_data: Some(Bytes::from_static(b"factory data")),
        call_data: Bytes::from_static(b"call data"),
        call_gas_limit: 2,
        verification_gas_limit: 3,
        pre_verification_gas: 4,
        max_fee_per_gas: 5,
        max_priority_fee_per_gas: 6,
        paymaster: Some(Address::repeat_byte(0x33)),
        paymaster_verification_gas_limit: Some(7),
        paymaster_post_op_gas_limit: Some(8),
        paymaster_data: Some(Bytes::from_static(b"paymaster data")),
        signature: Bytes::from_static(b"signature"),
        ..UserOperation::default()
    };
    let paymaster_signatures = [
        None,
        Some(Bytes::new()),
        Some(Bytes::from_static(b"paymaster signature")),
    ];

    for paymaster_signature in paymaster_signatures {
        let user_op = UserOperation {
            paymaster_signature: paymaster_signature.clone(),
            ..user_op.clone()
        };
        let packed = user_op.to_packed();
        let packed = EntryPoint::PackedUserOperation {
            sender: packed.sender,
            nonce: packed.nonce,
            initCode: packed.initCode,
            callData: packed.callData,
            accountGasLimits: packed.accountGasLimits,
            preVerificationGas: packed.preVerificationGas,
            gasFees: packed.gasFees,
            paymasterAndData: packed.paymasterAndData,
            signature: user_op.signature.clone(),
        };
        let expected: B256 = entry_point.getUserOpHash(packed).call().await?;
        let signed =
            SignedUserOperation::new_unchecked(user_op, *entry_point.address(), fork.chain_id());

        assert_eq!(
            signed.hash(),
            expected,
            "paymaster signature {paymaster_signature:?}"
        );
    }

    Ok(())
}
