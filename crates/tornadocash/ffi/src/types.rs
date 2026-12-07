//! Foreign types that cross the FFI as `0x`-prefixed hex strings, in the same
//! formats as the wasm crate.

use std::array::TryFromSliceError;

use alloy::primitives::{B256, Bytes};
use kohaku_tornadocash::{Field, Nullifier, Secret};

#[derive(Debug, thiserror::Error)]
pub(crate) enum HexError {
    #[error("Hex must start with 0x")]
    MissingPrefix,

    #[error("Invalid hex: {0}")]
    InvalidHex(#[from] hex::FromHexError),

    #[error("Invalid byte length: {0}")]
    InvalidLength(#[from] TryFromSliceError),

    #[error("Field not in range")]
    InvalidField,
}

fn encode(bytes: &[u8]) -> String {
    format!("0x{}", hex::encode(bytes))
}

fn decode(text: &str) -> Result<Vec<u8>, HexError> {
    let text = text.strip_prefix("0x").ok_or(HexError::MissingPrefix)?;
    Ok(hex::decode(text)?)
}

fn decode_field(text: &str) -> Result<Field, HexError> {
    let bytes: [u8; 32] = decode(text)?.as_slice().try_into()?;
    Field::try_from(B256::from(bytes)).map_err(|_| HexError::InvalidField)
}

fn decode_bytes31<T>(text: &str) -> Result<T, HexError>
where
    T: for<'a> TryFrom<&'a [u8], Error = TryFromSliceError>,
{
    Ok(T::try_from(decode(text)?.as_slice())?)
}

uniffi::custom_type!(Bytes, String, {
    remote,
    lower: |value| encode(&value),
    try_lift: |text| Ok(decode(&text).map(Bytes::from)?),
});

uniffi::custom_type!(Field, String, {
    remote,
    lower: |value| value.to_string(),
    try_lift: |text| Ok(decode_field(&text)?),
});

uniffi::custom_type!(Nullifier, String, {
    remote,
    lower: |value| encode(value.as_bytes()),
    try_lift: |text| Ok(decode_bytes31(&text)?),
});

uniffi::custom_type!(Secret, String, {
    remote,
    lower: |value| encode(value.as_bytes()),
    try_lift: |text| Ok(decode_bytes31(&text)?),
});

#[cfg(test)]
mod tests {
    use alloy::primitives::U256;
    use kohaku_tornadocash::{Field, Secret};

    use super::{HexError, decode, decode_bytes31, decode_field, encode};

    #[test]
    fn rejects_hex_without_prefix() {
        assert!(matches!(decode("00"), Err(HexError::MissingPrefix)));
    }

    #[test]
    fn rejects_secret_with_incorrect_byte_length() {
        for length in [30, 32] {
            let text = encode(&vec![0; length]);

            assert!(matches!(
                decode_bytes31::<Secret>(&text),
                Err(HexError::InvalidLength(_))
            ));
        }
    }

    #[test]
    fn rejects_field_with_incorrect_byte_length() {
        for length in [0, 31, 33] {
            let text = encode(&vec![0; length]);

            assert!(matches!(
                decode_field(&text),
                Err(HexError::InvalidLength(_))
            ));
        }
    }

    #[test]
    fn rejects_field_out_of_core_range() {
        assert!(matches!(
            decode_field(&encode(&[0xff; 32])),
            Err(HexError::InvalidField)
        ));
    }

    #[test]
    fn decodes_field_with_leading_zeros() {
        let text = format!("0x{}AB", "00".repeat(31));

        assert_eq!(
            decode_field(&text).unwrap(),
            Field::try_from(U256::from(0xab)).unwrap()
        );
    }
}
