//! ZKNOX hybrid accounts that verify both a pre-quantum (ECDSA) and a
//! post-quantum (ML-DSA or Falcon) signature on every UserOperation.
//!
//! See the [kohaku pq-account](https://github.com/ethereum/kohaku/tree/master/packages/pq-account).

use alloy::{
    primitives::{Address, Bytes, U256},
    providers::Provider,
    sol_types::SolValue,
};
use alloy_sol_types::SolCall;

use crate::{
    abis::zknox_account_factory::ZknoxAccountFactory,
    entry_point::ENTRY_POINT_08,
    smart_account::{
        AccountInit, Call, ECDSA_STUB_SIGNATURE, SmartAccount, SmartAccountError,
        shared::{encode_execute_batch, entry_point_nonce, factory_init},
    },
};

/// The post-quantum signature scheme a [`PqAccount`] verifies.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum PostQuantumScheme {
    /// ML-DSA-44 (FIPS 204).
    MlDsa,
    /// ZKNOX's EVM-friendly ML-DSA-44 variant (MLDSAETH).
    MlDsaEth,
    /// Falcon-512.
    Falcon,
    /// ZKNOX's EVM-friendly Falcon-512 variant (ETHFALCON).
    EthFalcon,
}

impl PostQuantumScheme {
    /// Returns the length of a signature accepted by the scheme's verifier.
    ///
    /// ML-DSA signatures are `c_tilde (32) || z (2304) || h (84)`. Falcon
    /// signatures are ZKNOX's compacted `salt (40) || s2 (32 words)`.
    #[must_use]
    pub const fn signature_len(self) -> usize {
        match self {
            Self::MlDsa | Self::MlDsaEth => 2420,
            Self::Falcon | Self::EthFalcon => 1064,
        }
    }
}

/// Encodes a hybrid signature as `abi.encode(preQuantumSig, postQuantumSig)`.
///
/// `pre_quantum` is a 65-byte `r || s || v` secp256k1 signature or a 64-byte
/// `r || s` P-256 signature. Both signatures sign the UserOperation's signing
/// hash.
#[must_use]
pub fn encode_hybrid_signature(pre_quantum: &[u8], post_quantum: &[u8]) -> Bytes {
    (
        Bytes::copy_from_slice(pre_quantum),
        Bytes::copy_from_slice(post_quantum),
    )
        .abi_encode_params()
        .into()
}

/// A ZKNOX hybrid post-quantum account for the v0.8 EntryPoint.
///
/// UserOperations must carry an ECDSA and a post-quantum signature, combined
/// with [`encode_hybrid_signature`].
///
/// Bundler gas estimates undercount this account's verification gas. The stub
/// signature fails the ECDSA check, so the account returns before running the
/// post-quantum verifier, which costs millions of gas. Set the gas limits
/// explicitly with [`UserOperationRequest::with_gas_limits`](crate::UserOperationRequest::with_gas_limits).
#[derive(Debug, Clone)]
pub struct PqAccount<P: Provider> {
    provider: P,
    address: Address,
    chain_id: u64,
    scheme: PostQuantumScheme,
    deployment: Option<(Address, Bytes)>,
}

impl<P: Provider> PqAccount<P> {
    /// Uses an account already deployed at `address`.
    pub fn new(provider: P, address: Address, chain_id: u64, scheme: PostQuantumScheme) -> Self {
        Self {
            provider,
            address,
            chain_id,
            scheme,
            deployment: None,
        }
    }

    /// Resolves an account address from a ZKNOX account factory.
    ///
    /// Keys use the encoding the factory's verifiers expect. The pre-quantum
    /// key is the owner's 20-byte address for secp256k1, or the 64-byte
    /// `x || y` point for P-256. The post-quantum key is the verifier's
    /// encoded public key.
    ///
    /// Includes `createAccount(preQuantumPubKey, postQuantumPubKey)` during
    /// initialization while the resolved address has no code.
    ///
    /// # Errors
    /// Returns an error if a factory lookup fails or cannot be decoded, or if
    /// the factory deploys accounts for an EntryPoint other than v0.8.
    pub async fn from_factory(
        provider: P,
        factory: Address,
        pre_quantum_key: Bytes,
        post_quantum_key: Bytes,
        scheme: PostQuantumScheme,
        chain_id: u64,
    ) -> Result<Self, SmartAccountError> {
        let contract = ZknoxAccountFactory::new(factory, &provider);
        let entry_point = contract.ENTRY_POINT().call().await?;
        if entry_point != ENTRY_POINT_08 {
            return Err(SmartAccountError::UnsupportedEntryPoint(entry_point));
        }

        let address = contract
            .getAddress(pre_quantum_key.clone(), post_quantum_key.clone())
            .call()
            .await?;
        let data = ZknoxAccountFactory::createAccountCall::new((pre_quantum_key, post_quantum_key))
            .abi_encode()
            .into();

        Ok(Self {
            provider,
            address,
            chain_id,
            scheme,
            deployment: Some((factory, data)),
        })
    }
}

#[cfg_attr(native, async_trait::async_trait)]
#[cfg_attr(wasm, async_trait::async_trait(?Send))]
impl<P: Provider> SmartAccount for PqAccount<P> {
    type Call = Call;

    fn address(&self) -> Address {
        self.address
    }

    fn entry_point(&self) -> Address {
        ENTRY_POINT_08
    }

    fn chain_id(&self) -> u64 {
        self.chain_id
    }

    async fn nonce(&self) -> Result<U256, SmartAccountError> {
        entry_point_nonce(&self.provider, ENTRY_POINT_08, self.address).await
    }

    async fn init(&self) -> Result<AccountInit, SmartAccountError> {
        factory_init(&self.provider, self.address, self.deployment.as_ref()).await
    }

    fn stub_signature(&self) -> Bytes {
        // Nonzero bytes, so calldata gas matches a real signature's.
        // The 65-byte ECDSA stub also fits P-256 verifiers, which read the first 64 bytes.
        encode_hybrid_signature(
            &ECDSA_STUB_SIGNATURE,
            &vec![0xff; self.scheme.signature_len()],
        )
    }

    fn encode_calls(calls: &[Self::Call]) -> Bytes {
        encode_execute_batch(calls)
    }
}

#[cfg(all(test, native))]
mod tests {
    use alloy::{providers::ProviderBuilder, transports::mock::Asserter};

    use super::*;
    use crate::entry_point::ENTRY_POINT_07;

    const FACTORY: Address = Address::repeat_byte(0x88);
    const ACCOUNT: Address = Address::repeat_byte(0x99);

    fn keys() -> (Bytes, Bytes) {
        (
            Bytes::copy_from_slice(Address::repeat_byte(0x44).as_slice()),
            Bytes::from(vec![0x55; 1024]),
        )
    }

    async fn factory_account(mock: &Asserter) -> PqAccount<impl Provider> {
        let provider = ProviderBuilder::new().connect_mocked_client(mock.clone());
        mock.push_success(&Bytes::from(ENTRY_POINT_08.abi_encode()));
        mock.push_success(&Bytes::from(ACCOUNT.abi_encode()));
        let (pre, post) = keys();
        PqAccount::from_factory(provider, FACTORY, pre, post, PostQuantumScheme::Falcon, 1)
            .await
            .unwrap()
    }

    #[test]
    fn hybrid_signature_matches_solidity_abi_encode() {
        let pre = [0x11; 65];
        let post = [0x22; 3];
        let mut expected = Vec::new();
        expected.extend(U256::from(0x40).to_be_bytes::<32>());
        expected.extend(U256::from(0x40 + 0x20 + 0x60).to_be_bytes::<32>());
        expected.extend(U256::from(pre.len()).to_be_bytes::<32>());
        expected.extend(pre);
        expected.extend([0; 31]);
        expected.extend(U256::from(post.len()).to_be_bytes::<32>());
        expected.extend(post);
        expected.extend([0; 29]);

        assert_eq!(encode_hybrid_signature(&pre, &post), Bytes::from(expected));
    }

    #[test]
    fn stub_signature_fits_scheme_verifier() {
        let provider = ProviderBuilder::new().connect_mocked_client(Asserter::new());
        for (scheme, len) in [
            (PostQuantumScheme::MlDsa, 2420),
            (PostQuantumScheme::MlDsaEth, 2420),
            (PostQuantumScheme::Falcon, 1064),
            (PostQuantumScheme::EthFalcon, 1064),
        ] {
            let account = PqAccount::new(&provider, ACCOUNT, 1, scheme);

            let (pre, post) =
                <(Bytes, Bytes)>::abi_decode_params(&account.stub_signature()).unwrap();

            assert_eq!(pre, ECDSA_STUB_SIGNATURE);
            assert_eq!(post.len(), len);
        }
    }

    #[tokio::test]
    async fn from_factory_resolves_address_from_factory() {
        let mock = Asserter::new();

        let account = factory_account(&mock).await;

        assert_eq!(account.address(), ACCOUNT);
        assert_eq!(account.entry_point(), ENTRY_POINT_08);
    }

    #[tokio::test]
    async fn from_factory_rejects_other_entry_points() {
        let mock = Asserter::new();
        let provider = ProviderBuilder::new().connect_mocked_client(mock.clone());
        mock.push_success(&Bytes::from(ENTRY_POINT_07.abi_encode()));
        let (pre, post) = keys();

        let error =
            PqAccount::from_factory(provider, FACTORY, pre, post, PostQuantumScheme::MlDsa, 1)
                .await
                .unwrap_err();

        assert!(matches!(
            error,
            SmartAccountError::UnsupportedEntryPoint(entry_point) if entry_point == ENTRY_POINT_07
        ));
    }

    #[tokio::test]
    async fn init_returns_factory_deployment_when_no_code() {
        let mock = Asserter::new();
        let account = factory_account(&mock).await;
        mock.push_success(&Bytes::new());

        let AccountInit::Factory { factory, data } = account.init().await.unwrap() else {
            panic!("Expected account deployment");
        };

        let call = ZknoxAccountFactory::createAccountCall::abi_decode(&data).unwrap();
        assert_eq!(factory, FACTORY);
        assert_eq!((call.preQuantumPubKey, call.postQuantumPubKey), keys());
    }

    #[tokio::test]
    async fn init_returns_none_when_code_exists() {
        let mock = Asserter::new();
        let account = factory_account(&mock).await;
        mock.push_success(&Bytes::from_static(&[0x60, 0x00]));

        assert!(matches!(account.init().await.unwrap(), AccountInit::None));
    }

    #[tokio::test]
    async fn init_skips_lookup_for_existing_account() {
        let provider = ProviderBuilder::new().connect_mocked_client(Asserter::new());
        let account = PqAccount::new(provider, ACCOUNT, 1, PostQuantumScheme::MlDsa);

        assert!(matches!(account.init().await.unwrap(), AccountInit::None));
    }
}
