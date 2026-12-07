#![doc = include_str!("../README.md")]

mod error;
mod note;
mod note_string;
mod types;

pub use error::TornadoError;
pub use note::Note;
pub use note_string::NoteString;

uniffi::setup_scaffolding!();
