//! Tornado Cash circuit artifacts for tests, read from the repository at compile time.

use std::sync::LazyLock;

const ARTIFACTS_BR: &[u8] = include_bytes!("../../tornadocash/circuit/data/artifacts.bin.br");

static ARTIFACTS: LazyLock<Result<Vec<u8>, String>> = LazyLock::new(|| {
    let mut bytes = Vec::new();
    brotli::BrotliDecompress(&mut &ARTIFACTS_BR[..], &mut bytes).map_err(|e| e.to_string())?;
    Ok(bytes)
});

/// Returns the encoded Tornado Cash circuit artifacts, decompressed once per test binary.
///
/// Decode with `CircuitArtifacts::from_bytes`.
pub fn tornado_artifacts() -> Result<&'static [u8], anyhow::Error> {
    ARTIFACTS
        .as_deref()
        .map_err(|e| anyhow::anyhow!("decompressing tornado artifacts: {e}"))
}
