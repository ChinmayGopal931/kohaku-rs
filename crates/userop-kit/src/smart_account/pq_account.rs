//! ZKNOX hybrid accounts that verify both a pre-quantum (ECDSA) and a
//! post-quantum (ML-DSA or Falcon) signature on every UserOperation.
//!
//! See the [kohaku pq-account](https://github.com/ethereum/kohaku/tree/master/packages/pq-account).

use alloy::{
    primitives::{Address, Bytes, U256, keccak256},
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
    /// Returns a stub signature that the scheme's verifier checks in full.
    ///
    /// The ML-DSA verifiers return early on a malformed hint or an
    /// out-of-range `z`, so the stub is well-formed and only fails the final
    /// challenge comparison. The bytes are pseudo-random, so the stub's
    /// calldata costs and compresses like a real signature's.
    fn stub_signature(self) -> Vec<u8> {
        match self {
            Self::MlDsa | Self::MlDsaEth => ml_dsa_stub(),
            Self::Falcon | Self::EthFalcon => falcon_stub(),
        }
    }
}

// ML-DSA-44 parameters (FIPS 204).
const ML_DSA_GAMMA1: u32 = 1 << 17;
const ML_DSA_BETA: u32 = 78;
const ML_DSA_OMEGA: usize = 80;
const ML_DSA_K: usize = 4;
const ML_DSA_Z_COEFFICIENTS: usize = 4 * 256;
const ML_DSA_SIGNATURE_LEN: usize = 2420;
const ML_DSA_STUB_HINTS_PER_POLY: usize = 10;

// Falcon-512 modulus and ZKNOX's compacted signature length.
const FALCON_Q: u32 = 12289;
const FALCON_SIGNATURE_LEN: usize = 1064;

/// An ML-DSA-44 signature `c_tilde (32) || z (2304) || h (84)` that passes
/// the verifier's format checks.
fn ml_dsa_stub() -> Vec<u8> {
    let mut words = stub_words();
    let mut signature = Vec::with_capacity(ML_DSA_SIGNATURE_LEN);

    // c_tilde
    signature.extend(words.by_ref().take(8).flat_map(u32::to_be_bytes));

    // z: each coefficient is `gamma1 - z` in 18 bits, least significant bit
    // first, with |z| <= gamma1 - beta.
    let span = 2 * (ML_DSA_GAMMA1 - ML_DSA_BETA) + 1;
    let (mut packed, mut bits) = (0u64, 0u32);
    for word in words.take(ML_DSA_Z_COEFFICIENTS) {
        packed |= u64::from(ML_DSA_BETA + word % span) << bits;
        bits += 18;
        while bits >= 8 {
            signature.push(packed as u8);
            packed >>= 8;
            bits -= 8;
        }
    }

    // h: increasing hint indices for each polynomial, zeroed unused indices,
    // then the cumulative hint counts.
    for poly in 0..ML_DSA_K {
        signature.extend((0..ML_DSA_STUB_HINTS_PER_POLY).map(|i| (1 + 25 * i + poly) as u8));
    }
    signature.resize(
        signature.len() + ML_DSA_OMEGA - ML_DSA_K * ML_DSA_STUB_HINTS_PER_POLY,
        0,
    );
    signature.extend((1..=ML_DSA_K).map(|poly| (poly * ML_DSA_STUB_HINTS_PER_POLY) as u8));

    signature
}

/// A compacted Falcon-512 signature `salt (40) || s2 (32 words)` whose
/// 16-bit `s2` coefficients are all below `q`.
fn falcon_stub() -> Vec<u8> {
    let mut words = stub_words();
    let mut signature = Vec::with_capacity(FALCON_SIGNATURE_LEN);
    signature.extend(words.by_ref().take(10).flat_map(u32::to_be_bytes));
    signature.extend(
        words
            .take(512)
            .flat_map(|word| ((word % FALCON_Q) as u16).to_be_bytes()),
    );
    signature
}

/// Deterministic pseudo-random words for stub signatures.
fn stub_words() -> impl Iterator<Item = u32> {
    (0u64..).flat_map(|counter| {
        let block = keccak256(counter.to_be_bytes());
        (0..8).map(move |i| {
            u32::from_be_bytes([
                block[4 * i],
                block[4 * i + 1],
                block[4 * i + 2],
                block[4 * i + 3],
            ])
        })
    })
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
/// The pq-account contract checks the ECDSA signature first and returns
/// early if it fails, so bundler estimates made with a stub signature skip
/// the post-quantum verifier, which costs millions of gas. With that
/// contract, set the gas limits explicitly with
/// [`UserOperationRequest::with_gas_limits`](crate::UserOperationRequest::with_gas_limits).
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
        // The 65-byte ECDSA stub also fits P-256 verifiers, which read the first 64 bytes.
        encode_hybrid_signature(&ECDSA_STUB_SIGNATURE, &self.scheme.stub_signature())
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
            (PostQuantumScheme::MlDsa, ML_DSA_SIGNATURE_LEN),
            (PostQuantumScheme::MlDsaEth, ML_DSA_SIGNATURE_LEN),
            (PostQuantumScheme::Falcon, FALCON_SIGNATURE_LEN),
            (PostQuantumScheme::EthFalcon, FALCON_SIGNATURE_LEN),
        ] {
            let account = PqAccount::new(&provider, ACCOUNT, 1, scheme);

            let (pre, post) =
                <(Bytes, Bytes)>::abi_decode_params(&account.stub_signature()).unwrap();

            assert_eq!(pre, ECDSA_STUB_SIGNATURE);
            assert_eq!(post.len(), len);
            assert_eq!(post, scheme.stub_signature());
        }
    }

    /// Mirrors the ZKNOX ML-DSA verifier's `unpackH` and `z` bound checks.
    fn passes_ml_dsa_format_checks(signature: &[u8]) -> bool {
        const Q: u64 = 8_380_417;
        let (z, h) = signature[32..].split_at(2304);

        let bound = u64::from(ML_DSA_GAMMA1 - ML_DSA_BETA);
        let z_in_bounds = (0..ML_DSA_Z_COEFFICIENTS).all(|i| {
            let offset = i * 18;
            let value = (0..3).fold(0u64, |value, j| {
                value | u64::from(z.get(offset / 8 + j).copied().unwrap_or(0)) << (8 * j)
            });
            let encoded = (value >> (offset % 8)) & ((1 << 18) - 1);
            let coefficient = (u64::from(ML_DSA_GAMMA1) + Q - encoded) % Q;
            coefficient <= bound || Q - coefficient <= bound
        });

        let mut start = 0;
        for poly in 0..ML_DSA_K {
            let end = usize::from(h[ML_DSA_OMEGA + poly]);
            if end < start
                || end > ML_DSA_OMEGA
                || !h[start..end].windows(2).all(|pair| pair[0] < pair[1])
            {
                return false;
            }
            start = end;
        }

        z_in_bounds && h[start..ML_DSA_OMEGA].iter().all(|&index| index == 0)
    }

    #[test]
    fn ml_dsa_stub_passes_verifier_format_checks() {
        let stub = ml_dsa_stub();
        let mut bad_hint_count = stub.clone();
        bad_hint_count[ML_DSA_SIGNATURE_LEN - 1] = 0xff;
        let mut bad_z = stub.clone();
        bad_z[32..35].fill(0);

        assert!(passes_ml_dsa_format_checks(&stub));
        assert!(!passes_ml_dsa_format_checks(&bad_hint_count));
        assert!(!passes_ml_dsa_format_checks(&bad_z));
        assert!(!passes_ml_dsa_format_checks(&[0xff; ML_DSA_SIGNATURE_LEN]));
    }

    #[test]
    fn falcon_stub_coefficients_are_below_q() {
        let signature = falcon_stub();

        assert_eq!(signature.len(), FALCON_SIGNATURE_LEN);
        assert!((40..FALCON_SIGNATURE_LEN).step_by(2).all(|i| {
            u32::from(u16::from_be_bytes([signature[i], signature[i + 1]])) < FALCON_Q
        }));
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
