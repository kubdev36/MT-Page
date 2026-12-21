//! `mtm-api media check`: whether the place of images and files (ADR-029) can be reached with these settings.
//! `mtm-api media upload-local [DIR]`: copies the files kept on disk (default `MEDIA_DIR`) into the bucket of
//! `MEDIA_STORE=s3`, once, when moving to S3. Files already there with the same size are skipped, so it can be
//! run again after a failure. The files on disk are left alone: remove them after checking the app.

use anyhow::{Context, Result, bail};
use common::AppConfig;
use media::MediaStore;

const USAGE: &str = "Use: mtm-api media check | mtm-api media upload-local [DIR]";

pub async fn run(cfg: &AppConfig, args: &[String]) -> Result<()> {
    let store = MediaStore::configured(cfg)?;
    match args.first().map(String::as_str) {
        Some("check") => {
            store
                .check()
                .await
                .with_context(|| format!("cannot reach {}", store.describe()))?;
            println!("ok: {}", store.describe());
            Ok(())
        }
        Some("upload-local") => {
            if cfg.s3.is_none() {
                bail!("set MEDIA_STORE=s3 and the S3_* settings first: they say where to copy to");
            }
            store
                .check()
                .await
                .with_context(|| format!("cannot reach {}", store.describe()))?;
            let dir = args.get(1).cloned().unwrap_or_else(|| cfg.media_dir.clone());
            upload_local(&store, &dir).await
        }
        _ => bail!("{USAGE}"),
    }
}

async fn upload_local(store: &MediaStore, dir: &str) -> Result<()> {
    let disk = MediaStore::new(dir);
    let mut entries = tokio::fs::read_dir(dir)
        .await
        .with_context(|| format!("cannot read {dir}"))?;
    let (mut copied, mut skipped, mut failed) = (0usize, 0usize, 0usize);
    while let Some(entry) = entries.next_entry().await? {
        let name = entry.file_name().to_string_lossy().to_string();
        // Media ids are letters and digits only; anything else (an unfinished `.tmp`) is not a stored file.
        if !entry.file_type().await?.is_file() || !name.bytes().all(|b| b.is_ascii_alphanumeric()) {
            continue;
        }
        let size = entry.metadata().await?.len();
        let already = match store.open(&name).await {
            Ok(file) => file.size == size,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
            Err(e) => return Err(e).with_context(|| format!("cannot look up {name}")),
        };
        if already {
            skipped += 1;
            continue;
        }
        let done = async { store.write(&name, &disk.read(&name).await?).await }.await;
        match done {
            Ok(()) => copied += 1,
            Err(e) => {
                failed += 1;
                eprintln!("{name}: {e}");
            }
        }
        if (copied + skipped + failed) % 100 == 0 {
            println!("{copied} copied, {skipped} already there, {failed} failed so far");
        }
    }
    println!(
        "done: {copied} copied, {skipped} already there, {failed} failed, into {}",
        store.describe()
    );
    if failed > 0 {
        bail!("{failed} files were not copied: run it again");
    }
    Ok(())
}
