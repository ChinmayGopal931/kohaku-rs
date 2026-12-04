use tokio::io::{AsyncBufReadExt, AsyncRead, BufReader};

/// Forwards every line from `stream` to `tracing` for as long as the process runs.
pub async fn forward_lines(stream: impl AsyncRead + Unpin, label: &'static str) {
    let mut lines = BufReader::new(stream).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        tracing::info!("{label}: {line}");
    }
}
