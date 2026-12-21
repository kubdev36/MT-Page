//! AMR to MP3 with ffmpeg (ADR-018). The bytes come from a customer: ffmpeg gets them on its standard input, with the
//! format fixed and no other protocol, so they cannot make it open a file or an address.

use std::{io, process::Stdio, time::Duration};

use tokio::{io::AsyncWriteExt, process::Command};

pub const TIMEOUT: Duration = Duration::from_secs(10);
/// A tiny file can claim days of silence.
const MAX_SECONDS: &str = "3600";

/// Whether the program is there.
pub async fn check(ffmpeg: &str) -> io::Result<()> {
    Command::new(ffmpeg)
        .arg("-version")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .await?;
    Ok(())
}

pub async fn to_mp3(ffmpeg: &str, amr: &[u8]) -> Result<Vec<u8>, String> {
    let mut child = Command::new(ffmpeg)
        .args([
            "-v",
            "error",
            "-protocol_whitelist",
            "pipe",
            "-f",
            "amr",
            "-i",
            "pipe:0",
            "-t",
            MAX_SECONDS,
        ])
        // Constant bit rate: without a header in front (a pipe cannot go back to write it) it still gives the right
        // duration. 8 kHz, the rate of AMR, is not an MP3 rate that every player knows.
        .args([
            "-ac",
            "1",
            "-ar",
            "16000",
            "-c:a",
            "libmp3lame",
            "-b:a",
            "48k",
            "-write_xing",
            "0",
        ])
        // No tag: nothing at all comes out when there is no sound.
        .args(["-id3v2_version", "0", "-f", "mp3", "pipe:1"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| format!("cannot start {ffmpeg}: {e}"))?;
    let mut stdin = child.stdin.take().expect("piped");
    let feed = async move {
        // It may stop reading early; its exit code says whether that was an error.
        let _ = stdin.write_all(amr).await;
        let _ = stdin.shutdown().await;
    };
    let (_, output) = tokio::time::timeout(TIMEOUT, async { tokio::join!(feed, child.wait_with_output()) })
        .await
        .map_err(|_| format!("not done after {} s", TIMEOUT.as_secs()))?;
    let output = output.map_err(|e| e.to_string())?;
    if !output.status.success() || output.stdout.is_empty() {
        let error: String = String::from_utf8_lossy(&output.stderr)
            .trim()
            .chars()
            .take(300)
            .collect();
        return Err(format!("{}: {error}", output.status));
    }
    Ok(output.stdout)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_missing_program_is_an_error() {
        assert!(check("no-such-ffmpeg").await.is_err());
        assert!(
            to_mp3("no-such-ffmpeg", b"#!AMR\n")
                .await
                .unwrap_err()
                .contains("no-such-ffmpeg")
        );
    }
}
