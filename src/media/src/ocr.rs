//! Bounded OCR runner with hard timeout, concurrent stdin/stdout/stderr draining
//! (prevents pipe deadlocks), and secret/PII redaction via `eyes-on-me-core::privacy`.

use std::process::Stdio;
use std::time::Duration;

use anyhow::{Context, bail};
use eyes_on_me_core::privacy::redact_sensitive_text;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;
use tokio::time::timeout;

pub const DEFAULT_OCR_TIMEOUT: Duration = Duration::from_secs(30);
pub const DEFAULT_MAX_OCR_OUTPUT_BYTES: u64 = 2 * 1024 * 1024;
/// Tightened dHash Hamming distance threshold (64-bit hash; <=4 avoids reusing stale OCR
/// across minor page/tab edits).
pub const DEFAULT_OCR_SIMILARITY_DISTANCE: u32 = 4;

pub async fn run_ocr_bytes(
    command: &str,
    language: &str,
    image_bytes: &[u8],
    redact_terms: &[String],
    ocr_timeout: Duration,
) -> anyhow::Result<String> {
    let mut child = Command::new(command)
        .arg("stdin")
        .arg("stdout")
        .arg("-l")
        .arg(language)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .with_context(|| format!("failed to run OCR command {command}"))?;

    let mut stdin = child.stdin.take().context("failed to open OCR stdin")?;
    let stdout = child.stdout.take().context("failed to open OCR stdout")?;
    let stderr = child.stderr.take().context("failed to open OCR stderr")?;
    let payload = image_bytes.to_vec();

    let result = timeout(ocr_timeout, async move {
        let write_task = tokio::spawn(async move {
            let _ = stdin.write_all(&payload).await;
            let _ = stdin.shutdown().await;
        });
        let read_stdout = tokio::spawn(async move {
            let mut buf = Vec::new();
            let _ = stdout
                .take(DEFAULT_MAX_OCR_OUTPUT_BYTES)
                .read_to_end(&mut buf)
                .await;
            buf
        });
        let read_stderr = tokio::spawn(async move {
            let mut buf = Vec::new();
            let _ = stderr.take(64 * 1024).read_to_end(&mut buf).await;
            buf
        });

        let status = child.wait().await?;
        let _ = write_task.await;
        let out = read_stdout.await.unwrap_or_default();
        let err = read_stderr.await.unwrap_or_default();
        Ok::<_, anyhow::Error>((status, out, err))
    })
    .await;

    let (status, out, err) = match result {
        Ok(inner) => inner?,
        Err(_) => bail!("OCR command `{command}` timed out after {:?}", ocr_timeout),
    };

    if !status.success() {
        bail!(
            "OCR exited with {status}: {}",
            String::from_utf8_lossy(&err).trim()
        );
    }

    let raw = String::from_utf8(out).context("OCR output was not UTF-8")?;
    Ok(redact_sensitive_text(&raw, redact_terms))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn times_out_hanging_ocr_command() {
        #[cfg(unix)]
        {
            let result = run_ocr_bytes(
                "sleep",
                "eng",
                b"ignored",
                &[],
                Duration::from_millis(80),
            )
            .await;
            assert!(result.is_err());
        }
    }
}
