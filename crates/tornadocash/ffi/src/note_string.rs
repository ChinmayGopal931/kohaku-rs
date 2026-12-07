use std::fmt;

use alloy::primitives::Bytes;
use kohaku_tornadocash::{Field, NoteString as CoreNoteString, Nullifier, Secret};

use crate::{TornadoError, note::Note};

/// A portable tornadocash deposit note.
///
/// See [`kohaku_tornadocash::NoteString`] for more details.
#[derive(PartialEq, Eq, Hash, uniffi::Object)]
#[uniffi::export(Debug, Display, Eq, Hash)]
pub struct NoteString {
    pub(crate) inner: CoreNoteString,
}

#[uniffi::export]
impl NoteString {
    /// Construct a displayable note.
    #[uniffi::constructor]
    #[must_use]
    pub fn new(note: &Note, symbol: &str, amount: &str, chain_id: u64) -> Self {
        Self {
            inner: CoreNoteString::new(note.inner.clone(), symbol, amount, chain_id),
        }
    }

    /// Parse a note in the standard Tornado note format.
    ///
    /// # Errors
    ///
    /// Returns an error if the core parser rejects the input.
    #[uniffi::constructor]
    pub fn parse(text: &str) -> Result<Self, TornadoError> {
        Ok(Self {
            inner: text.parse()?,
        })
    }

    /// Return the asset symbol.
    #[must_use]
    pub fn symbol(&self) -> String {
        self.inner.symbol.clone()
    }

    /// Return the amount as text.
    #[must_use]
    pub fn amount(&self) -> String {
        self.inner.amount.clone()
    }

    /// Return the chain Id.
    #[must_use]
    pub fn chain_id(&self) -> u64 {
        self.inner.chain_id
    }

    /// Return the contained note's nullifier encoded as hex.
    #[must_use]
    pub fn nullifier(&self) -> Nullifier {
        self.inner.note.nullifier
    }

    /// Return the contained note's secret encoded as hex.
    #[must_use]
    pub fn secret(&self) -> Secret {
        self.inner.note.secret
    }

    /// Return the contained note's 62-byte preimage encoded as hex.
    #[must_use]
    pub fn preimage(&self) -> Bytes {
        Bytes::copy_from_slice(&self.inner.preimage())
    }

    /// Compute the contained note's commitment encoded as hex.
    #[must_use]
    pub fn commitment(&self) -> Field {
        self.inner.commitment()
    }

    /// Compute the contained note's nullifier hash encoded as hex.
    ///
    /// This does not check whether the note has been spent.
    #[must_use]
    pub fn nullifier_hash(&self) -> Field {
        self.inner.nullifier_hash()
    }
}

impl fmt::Display for NoteString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.inner.fmt(f)
    }
}

impl fmt::Debug for NoteString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.inner.fmt(f)
    }
}
