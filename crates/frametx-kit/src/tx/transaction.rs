use alloy::{
    primitives::{Address, B256, Bytes, ChainId, U256, keccak256},
    rlp::{self, BufMut, Decodable, EMPTY_LIST_CODE, Encodable, Header},
};

use crate::{
    constants::FRAME_TX_TYPE,
    tx::frame::{Frame, ensure_consumed},
};

/// The fee parameters of a frame transaction.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct TransactionFees {
    /// Maximum total fee, in wei, for all execution, state and blob gas.
    pub max_fee: U256,
    pub max_priority_fee_per_gas: U256,
}

/// An EIP-8141 frame transaction.
///
/// The payload's reserved `nonce_keys` list is always empty, so it is not a field.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct FrameTransaction {
    pub chain_id: ChainId,
    pub nonce: u64,
    pub sender: Address,
    pub frames: Vec<Frame>,
    pub fees: TransactionFees,
    pub blob_versioned_hashes: Vec<B256>,
}

/// A failure decoding a frame transaction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum DecodeError {
    #[error("Expected transaction type 0x06, found {0:?}")]
    TransactionType(Option<u8>),
    #[error("RLP error: {0}")]
    Rlp(#[from] rlp::Error),
}

impl FrameTransaction {
    /// The EIP-2718 encoding: the type byte followed by the RLP payload.
    #[must_use]
    pub fn encoded_2718(&self) -> Bytes {
        let mut out = Vec::with_capacity(1 + self.encoded_length(false));
        out.push(FRAME_TX_TYPE);
        self.encode_with(&mut out, false);
        out.into()
    }

    /// Decodes an EIP-2718 encoded frame transaction.
    ///
    /// Decoding does not check the transaction's validity: see [`Self::validate`].
    ///
    /// # Errors
    /// Returns an error if `encoded` is not exactly one encoded frame transaction.
    pub fn decode_2718(encoded: &[u8]) -> Result<Self, DecodeError> {
        let Some((&FRAME_TX_TYPE, mut payload)) = encoded.split_first() else {
            return Err(DecodeError::TransactionType(encoded.first().copied()));
        };
        let tx = Self::decode(&mut payload)?;
        ensure_consumed(payload)?;
        Ok(tx)
    }

    /// The canonical signature hash, which commits to every proof's length but not its bytes.
    #[must_use]
    pub fn signature_hash(&self) -> B256 {
        let mut preimage = Vec::with_capacity(1 + self.encoded_length(true));
        preimage.push(FRAME_TX_TYPE);
        self.encode_with(&mut preimage, true);
        keccak256(preimage)
    }

    /// The hash of the proofs' digests, in frame order.
    #[must_use]
    pub fn witness_hash(&self) -> B256 {
        let digests: Vec<u8> = self
            .frames
            .iter()
            .filter(|frame| frame.is_proof())
            .flat_map(|frame| keccak256(frame.claim_and_proof().1).0)
            .collect();
        keccak256(digests)
    }

    /// The hash identifying the transaction over JSON-RPC and the network.
    #[must_use]
    pub fn tx_hash(&self) -> B256 {
        let mut preimage = vec![FRAME_TX_TYPE];
        rlp::encode_list::<B256, B256>(
            &[self.signature_hash(), self.witness_hash()],
            &mut preimage,
        );
        keccak256(preimage)
    }

    fn frames_payload_length(&self, elide: bool) -> usize {
        self.frames
            .iter()
            .map(|frame| frame.encoded_length(elide))
            .sum()
    }

    fn payload_length(&self, elide: bool) -> usize {
        self.chain_id.length()
            + 1
            + self.nonce.length()
            + self.sender.length()
            + Header {
                list: true,
                payload_length: self.frames_payload_length(elide),
            }
            .length_with_payload()
            + self.fees.length()
            + self.blob_versioned_hashes.length()
    }

    fn encoded_length(&self, elide: bool) -> usize {
        Header {
            list: true,
            payload_length: self.payload_length(elide),
        }
        .length_with_payload()
    }

    fn encode_with(&self, out: &mut dyn BufMut, elide: bool) {
        Header {
            list: true,
            payload_length: self.payload_length(elide),
        }
        .encode(out);
        self.chain_id.encode(out);
        out.put_u8(EMPTY_LIST_CODE);
        self.nonce.encode(out);
        self.sender.encode(out);
        Header {
            list: true,
            payload_length: self.frames_payload_length(elide),
        }
        .encode(out);
        for frame in &self.frames {
            frame.encode_with(out, elide);
        }
        self.fees.encode(out);
        self.blob_versioned_hashes.encode(out);
    }
}

impl Encodable for TransactionFees {
    fn encode(&self, out: &mut dyn BufMut) {
        Header {
            list: true,
            payload_length: self.max_fee.length() + self.max_priority_fee_per_gas.length(),
        }
        .encode(out);
        self.max_fee.encode(out);
        self.max_priority_fee_per_gas.encode(out);
    }

    fn length(&self) -> usize {
        Header {
            list: true,
            payload_length: self.max_fee.length() + self.max_priority_fee_per_gas.length(),
        }
        .length_with_payload()
    }
}

impl Decodable for TransactionFees {
    fn decode(buf: &mut &[u8]) -> rlp::Result<Self> {
        let mut payload = Header::decode_bytes(buf, true)?;
        let fees = Self {
            max_fee: Decodable::decode(&mut payload)?,
            max_priority_fee_per_gas: Decodable::decode(&mut payload)?,
        };
        ensure_consumed(payload)?;
        Ok(fees)
    }
}

/// The RLP payload, without the transaction type byte.
impl Encodable for FrameTransaction {
    fn encode(&self, out: &mut dyn BufMut) {
        self.encode_with(out, false);
    }

    fn length(&self) -> usize {
        self.encoded_length(false)
    }
}

impl Decodable for FrameTransaction {
    fn decode(buf: &mut &[u8]) -> rlp::Result<Self> {
        let mut payload = Header::decode_bytes(buf, true)?;
        let chain_id = Decodable::decode(&mut payload)?;
        if !Header::decode_bytes(&mut payload, true)?.is_empty() {
            return Err(rlp::Error::Custom("nonce_keys must be empty"));
        }
        let tx = Self {
            chain_id,
            nonce: Decodable::decode(&mut payload)?,
            sender: Decodable::decode(&mut payload)?,
            frames: Decodable::decode(&mut payload)?,
            fees: Decodable::decode(&mut payload)?,
            blob_versioned_hashes: Decodable::decode(&mut payload)?,
        };
        ensure_consumed(payload)?;
        Ok(tx)
    }
}

#[cfg(test)]
mod tests {
    use alloy::primitives::{address, b256, hex};

    use super::*;
    use crate::tx::frame::{ApprovalScope, FrameMode};

    /// A transaction hash vector of the specification:
    /// `assets/eip-8141/transaction-hash-vectors.json` at ethereum/EIPs commit
    /// `d44d2fd4d748a6b5620529e377349d865e9fc7f0`.
    struct Vector {
        raw: &'static [u8],
        sig_hash: B256,
        witness_hash: B256,
        tx_hash: B256,
    }

    const NO_PROOFS: Vector = Vector {
        raw: &hex!(
            "06f85b01c007941111111111111111111111111111111111111111f2cf010380c58301388080808412345678e10280943333333333333333333333333333333333333333c48275308080830080ffce880de0b6b3a7640000843b9aca00c0"
        ),
        sig_hash: b256!("0xafa279cff409f933fc1c7551c08bf7ec5f7cc35124f6d8ac62ccb7aa8578aa8d"),
        witness_hash: b256!("0xc5d2460186f7233c927e7db2dcc703c0e500b653ca82273b7bfad8045d85a470"),
        tx_hash: b256!("0x4a9d8f6d79d68cce3718e08df2317e39e5422098d54fbd4faa4fa37102d415a0"),
    };

    const EMPTY_PROOF: Vector = Vector {
        raw: &hex!(
            "06f8bd01c007941111111111111111111111111111111111111111f893f85f0380942222222222222222222222222222222222222222c4821f408080b84000000000000000000000000000000000000000000000000000000000000000010000000000000000000000000000000000000000000000000000000000000000cf010380c58301388080808412345678e10280943333333333333333333333333333333333333333c48275308080830080ffce880de0b6b3a7640000843b9aca00c0"
        ),
        sig_hash: b256!("0x4204634a76c3462cbf6e5f52c6dc7136f0ee942c0df47a21d669eb4827a1bca4"),
        witness_hash: b256!("0x10ca3eff73ebec87d2394fc58560afeab86dac7a21f5e402ea0a55e5c8a6758f"),
        tx_hash: b256!("0x0a120eec750116dcba2c8c001d20ea388199c761339319ae48f17847923ed974"),
    };

    const MIXED: Vector = Vector {
        raw: &hex!(
            "06f9014301c007941111111111111111111111111111111111111111f8f8f8610380942222222222222222222222222222222222222222c4821f408080b842000000000000000000000000000000000000000000000000000000000000000100000000000000000000000000000000000000000000000000000000000000000001f8610380942222222222222222222222222222222222222222c4821f408080b842000000000000000000000000000000000000000000000000000000000000000200000000000000000000000000000000000000000000000000000000000000030002cf010380c58301388080808412345678e10280943333333333333333333333333333333333333333c48275308080830080ffce880de0b6b3a7640000843b9aca00e1a0010657f37554c781402a22917dee2f75def7ab966d7b770905398eba3c444014"
        ),
        sig_hash: b256!("0x0359a55e5b1a9adf3d23ce51ddbcb28730d019f2baf784adc420c0f634871cd6"),
        witness_hash: b256!("0xef7e3d8196c47f96bce16b7384851b2f72df40e2ef39c1e3f778bc1e4e3dc9b2"),
        tx_hash: b256!("0x917901eaab808f576364c038681fc7b3ce5e222611c6e93ba8156b2dafb89095"),
    };

    const MIXED_SIGNING_PREIMAGE: &[u8] = &hex!(
        "06f9014501c007941111111111111111111111111111111111111111f8faf8620380942222222222222222222222222222222222222222c4821f408080f843b8400000000000000000000000000000000000000000000000000000000000000001000000000000000000000000000000000000000000000000000000000000000002f8620380942222222222222222222222222222222222222222c4821f408080f843b8400000000000000000000000000000000000000000000000000000000000000002000000000000000000000000000000000000000000000000000000000000000302cf010380c58301388080808412345678e10280943333333333333333333333333333333333333333c48275308080830080ffce880de0b6b3a7640000843b9aca00e1a0010657f37554c781402a22917dee2f75def7ab966d7b770905398eba3c444014"
    );

    const REPLACE_SIGHASH_PROOF: Vector = Vector {
        raw: &hex!(
            "06f9014301c007941111111111111111111111111111111111111111f8f8f8610380942222222222222222222222222222222222222222c4821f408080b842000000000000000000000000000000000000000000000000000000000000000100000000000000000000000000000000000000000000000000000000000000000002f8610380942222222222222222222222222222222222222222c4821f408080b842000000000000000000000000000000000000000000000000000000000000000200000000000000000000000000000000000000000000000000000000000000030002cf010380c58301388080808412345678e10280943333333333333333333333333333333333333333c48275308080830080ffce880de0b6b3a7640000843b9aca00e1a0010657f37554c781402a22917dee2f75def7ab966d7b770905398eba3c444014"
        ),
        sig_hash: MIXED.sig_hash,
        witness_hash: b256!("0x529e2c9a8c1a79af4f9a0896205a1504eecab91a5702bfe38a49c75495658272"),
        tx_hash: b256!("0x827665a287b0f8b41bd0627f4900f6fa63d77fecc6b450773d9208221001aef6"),
    };

    const REPLACE_EXPLICIT_PROOF: Vector = Vector {
        raw: &hex!(
            "06f9014301c007941111111111111111111111111111111111111111f8f8f8610380942222222222222222222222222222222222222222c4821f408080b842000000000000000000000000000000000000000000000000000000000000000100000000000000000000000000000000000000000000000000000000000000000001f8610380942222222222222222222222222222222222222222c4821f408080b842000000000000000000000000000000000000000000000000000000000000000200000000000000000000000000000000000000000000000000000000000000030001cf010380c58301388080808412345678e10280943333333333333333333333333333333333333333c48275308080830080ffce880de0b6b3a7640000843b9aca00e1a0010657f37554c781402a22917dee2f75def7ab966d7b770905398eba3c444014"
        ),
        sig_hash: MIXED.sig_hash,
        witness_hash: b256!("0xbaffc1e6f31bbe4c1f834a7777eaecaa1b8006fd6618056a95b7b9f2cab43773"),
        tx_hash: b256!("0xf757c8496517b98f9f179b953c0294f0ac24655095317a5c5c7a7728eb9372f0"),
    };

    const VECTORS: [&Vector; 5] = [
        &NO_PROOFS,
        &EMPTY_PROOF,
        &MIXED,
        &REPLACE_SIGHASH_PROOF,
        &REPLACE_EXPLICIT_PROOF,
    ];

    #[test]
    fn specification_vectors_round_trip() {
        for vector in VECTORS {
            let tx = FrameTransaction::decode_2718(vector.raw).unwrap();

            assert_eq!(tx.encoded_2718().as_ref(), vector.raw);
        }
    }

    #[test]
    fn specification_vectors_hash() {
        for vector in VECTORS {
            let tx = FrameTransaction::decode_2718(vector.raw).unwrap();

            assert_eq!(tx.signature_hash(), vector.sig_hash);
            assert_eq!(tx.witness_hash(), vector.witness_hash);
            assert_eq!(tx.tx_hash(), vector.tx_hash);
        }
    }

    #[test]
    fn signature_hash_preimage_elides_proofs() {
        let tx = FrameTransaction::decode_2718(MIXED.raw).unwrap();
        let mut preimage = vec![FRAME_TX_TYPE];
        tx.encode_with(&mut preimage, true);

        assert_eq!(preimage, MIXED_SIGNING_PREIMAGE);
        assert_eq!(preimage.len(), 1 + tx.encoded_length(true));
    }

    #[test]
    fn decodes_the_specification_fields() {
        let tx = FrameTransaction::decode_2718(MIXED.raw).unwrap();

        assert_eq!(tx.chain_id, 1);
        assert_eq!(tx.nonce, 7);
        assert_eq!(
            tx.sender,
            address!("0x1111111111111111111111111111111111111111")
        );
        assert_eq!(tx.fees.max_fee, U256::from(1_000_000_000_000_000_000_u64));
        assert_eq!(tx.fees.max_priority_fee_per_gas, U256::from(1_000_000_000));
        assert_eq!(tx.blob_versioned_hashes.len(), 1);
        assert_eq!(
            tx.frames.iter().map(|frame| frame.mode).collect::<Vec<_>>(),
            [
                FrameMode::Proof,
                FrameMode::Proof,
                FrameMode::Verify,
                FrameMode::Sender
            ]
        );
        assert_eq!(tx.frames[0].limits.execution, 8_000);
        assert_eq!(
            tx.frames[2].allowed_scope(),
            ApprovalScope::ExecutionAndPayment
        );
        assert_eq!(tx.frames[2].target, None);
        assert_eq!(tx.frames[3].limits.execution, 30_000);
    }

    #[test]
    fn replacing_a_proof_changes_only_the_transaction_hash() {
        let tx = FrameTransaction::decode_2718(MIXED.raw).unwrap();
        let mut replaced = tx.clone();
        let mut data = replaced.frames[0].data.to_vec();
        *data.last_mut().unwrap() ^= 1;
        replaced.frames[0].data = data.into();

        assert_eq!(replaced.signature_hash(), tx.signature_hash());
        assert_ne!(replaced.tx_hash(), tx.tx_hash());
    }

    #[test]
    fn signature_hash_commits_to_proof_lengths() {
        let tx = FrameTransaction::decode_2718(MIXED.raw).unwrap();
        let mut padded = tx.clone();
        let mut data = padded.frames[0].data.to_vec();
        data.push(0);
        padded.frames[0].data = data.into();

        assert_ne!(padded.signature_hash(), tx.signature_hash());
    }

    #[test]
    fn decode_rejects_other_transaction_types() {
        let mut raw = NO_PROOFS.raw.to_vec();
        raw[0] = 0x02;

        assert_eq!(
            FrameTransaction::decode_2718(&raw),
            Err(DecodeError::TransactionType(Some(0x02)))
        );
        assert_eq!(
            FrameTransaction::decode_2718(&[]),
            Err(DecodeError::TransactionType(None))
        );
    }

    #[test]
    fn decode_rejects_nonce_keys() {
        // The `no-proofs` vector with `nonce_keys = [0]`.
        let mut raw = NO_PROOFS.raw.to_vec();
        raw[2] += 1;
        raw.splice(4..5, [0xc1, 0x80]);

        assert_eq!(
            FrameTransaction::decode_2718(&raw),
            Err(DecodeError::Rlp(rlp::Error::Custom(
                "nonce_keys must be empty"
            )))
        );
    }

    #[test]
    fn decode_rejects_trailing_bytes() {
        let mut raw = NO_PROOFS.raw.to_vec();
        raw.push(0x00);

        assert_eq!(
            FrameTransaction::decode_2718(&raw),
            Err(DecodeError::Rlp(rlp::Error::UnexpectedLength))
        );
    }
}
