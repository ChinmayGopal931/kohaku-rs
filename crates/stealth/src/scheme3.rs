pub use pqsa_core::{
    Error as StealthSchemeError, ExportableSpendKey, Keys, StealthScheme, keygen_seed,
};
pub use pqsa_per_payment::{
    Announcement, Master, Match, MetaAddress, Scanner, SchemeId3, SpendKey, Tracking,
};

#[derive(Debug)]
pub struct Account {
    meta_address: MetaAddress,
    master_key: Master,
    tracking_key: Tracking,
}

impl Account {
    pub fn from_secret(secret: &[u8; 32]) -> Result<Self, StealthSchemeError> {
        let seed = keygen_seed(
            secret,
            SchemeId3::SCHEME_ID,
            SchemeId3::NAME.as_bytes(),
            0,
            SchemeId3::KEYGEN_SEED_BYTES,
        )?;
        let (meta_address, master_key, tracking_key) = SchemeId3::keygen(&seed)?;
        Ok(Self {
            meta_address,
            master_key,
            tracking_key,
        })
    }

    #[must_use]
    pub fn meta_address(&self) -> &MetaAddress {
        &self.meta_address
    }

    #[must_use]
    pub fn master_key(&self) -> &Master {
        &self.master_key
    }

    #[must_use]
    pub fn tracking_key(&self) -> &Tracking {
        &self.tracking_key
    }

    pub fn spend_key(&self, matched: &Match) -> Result<SpendKey, StealthSchemeError> {
        SchemeId3::spend_key(&self.master_key, matched)
    }

    pub fn scanner(&self) -> Result<Scanner, StealthSchemeError> {
        SchemeId3::bind(&self.tracking_key, &self.meta_address)
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use alloy::primitives::hex;

    use super::*;

    #[test]
    fn from_secret_derives_expected_scheme3_account() {
        // seed derived from the secret [0xa5; 32] at index 0, from keygen_seed_golden in pqsa-core
        let expected_seed = hex!(
            "42bd3c7fd29ccc42e9f8a655995fbfd4699b7f53daf62c9142f591908ccbb03d"
            "a9c53cfc18d95955ed3222013bce036a8e6d2fe790d614f3ab86b8cb187c4b89"
            "447412f0c3d2978d6b1c1b1830907c82c214f889af40478f2b84efe79e9d15e1"
            "a4cb056acf428e47138a6520c4494ec7b3c244082e7d31f44ad1f24327a2fd6c"
        );

        let secret = [0xa5; 32];
        let account = Account::from_secret(&secret).unwrap();
        let (expected_meta_address, _, _) = SchemeId3::keygen(&expected_seed).unwrap();

        assert_eq!(
            SchemeId3::meta_to_bytes(account.meta_address()),
            SchemeId3::meta_to_bytes(&expected_meta_address),
        );
    }
}
