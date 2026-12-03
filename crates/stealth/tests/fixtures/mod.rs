use alloy::primitives::{Address, Bytes};
use kohaku_stealth::scheme3::{Announcement, Keys, SchemeId3, StealthScheme};
use serde::Deserialize;

#[derive(Deserialize)]
pub struct Payment {
    pub meta_address: Bytes,
    pub stealth_address: Address,
    pub ephemeral_pub_key: Bytes,
    pub metadata: Bytes,
}

impl Payment {
    pub fn load() -> Self {
        serde_json::from_str(include_str!("payment.json")).unwrap()
    }

    pub fn keys() -> Keys<SchemeId3> {
        let seed: [u8; 128] = std::array::from_fn(|i| (i as u8).wrapping_mul(7).wrapping_add(3));
        SchemeId3::keygen(&seed).unwrap()
    }

    pub fn announcement(&self) -> Announcement {
        SchemeId3::announcement_from_bytes(
            &self.stealth_address.into_array(),
            &self.ephemeral_pub_key,
            &self.metadata,
        )
        .unwrap()
    }
}
