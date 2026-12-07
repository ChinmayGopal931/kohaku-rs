use std::error::Error;

use kohaku_tornadocash::NoteError;
use rand::rngs::SysError;

/// An error returned by an exported function.
#[derive(Debug, thiserror::Error, uniffi::Error)]
#[non_exhaustive]
pub enum TornadoError {
    /// An error with no variant of its own.
    #[error("{message}")]
    Generic { message: String },
}

impl TornadoError {
    fn generic(error: &impl Error) -> Self {
        Self::Generic {
            message: error.to_string(),
        }
    }
}

impl From<NoteError> for TornadoError {
    fn from(error: NoteError) -> Self {
        Self::generic(&error)
    }
}

impl From<SysError> for TornadoError {
    fn from(error: SysError) -> Self {
        Self::generic(&error)
    }
}
