//! Images and files, named by media id: on local disk, or in an S3-compatible bucket (ADR-029). On disk, the
//! API and the worker must share the directory; with a bucket they may run on different machines.

use std::{io, path::PathBuf, pin::Pin, sync::Arc, time::Duration};

use bytes::Bytes;
use common::S3Settings;
use futures::{Stream, StreamExt, TryStreamExt};
use object_store::{
    BackoffConfig, ClientConfigKey, ClientOptions, GetOptions, GetRange, ObjectStore, ObjectStoreExt, RetryConfig,
    aws::AmazonS3Builder, buffered::BufWriter, path::Path,
};
use tokio::{
    fs::File,
    io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt},
};

pub const MAX_IMAGE_BYTES: usize = 10 * 1024 * 1024;
/// File or video sent by a customer. Copied in pieces, never held in memory.
pub const MAX_INBOUND_FILE_BYTES: usize = 50 * 1024 * 1024;
/// Voice message of a customer. Held in memory to convert it; AMR needs about 100 KB a minute.
pub const MAX_VOICE_BYTES: usize = 5 * 1024 * 1024;
/// File sent by an agent: Zalo's limit.
pub const MAX_OUTBOUND_FILE_BYTES: usize = 5 * 1024 * 1024;

/// Pieces of a file being sent to a browser.
const CHUNK_BYTES: usize = 64 * 1024;

pub type ByteStream = Pin<Box<dyn Stream<Item = io::Result<Bytes>> + Send>>;

#[derive(Debug, Clone)]
pub struct MediaStore {
    place: Place,
}

#[derive(Debug, Clone)]
enum Place {
    Disk(PathBuf),
    Bucket {
        /// Everything but sending a file to a browser: each request has a time limit.
        store: Arc<dyn ObjectStore>,
        /// Sending a file to a browser, which may read a long video slowly: no limit on the whole request.
        streaming: Arc<dyn ObjectStore>,
        prefix: String,
    },
}

/// How long the bucket may take. The defaults of the library allow 10 retries over 3 minutes: an agent sending a
/// picture would wait that long before seeing an error.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// To open a connection.
    pub connect: Duration,
    /// A whole request: a 10 MB upload part must fit.
    pub request: Duration,
    /// Without a byte while a file is sent to a browser.
    pub idle: Duration,
    /// Retries of a failed request (5xx, timeout, connection error), within `retry_window` from the first try.
    pub retries: usize,
    pub retry_window: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            connect: Duration::from_secs(5),
            request: Duration::from_secs(30),
            idle: Duration::from_secs(30),
            retries: 3,
            retry_window: Duration::from_secs(15),
        }
    }
}

impl MediaStore {
    /// On disk in `dir`.
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self {
            place: Place::Disk(dir.into()),
        }
    }

    /// In the bucket of `s3`. Nothing is checked here: [`MediaStore::check`] tells whether it can be reached.
    pub fn s3(s3: &S3Settings) -> io::Result<Self> {
        Self::s3_with(s3, Limits::default())
    }

    pub fn s3_with(s3: &S3Settings, limits: Limits) -> io::Result<Self> {
        let retry = RetryConfig {
            backoff: BackoffConfig {
                init_backoff: Duration::from_millis(200),
                max_backoff: Duration::from_secs(3),
                base: 2.0,
            },
            max_retries: limits.retries,
            retry_timeout: limits.retry_window,
        };
        let build = |client: ClientOptions| {
            let mut builder = AmazonS3Builder::new()
                .with_bucket_name(&s3.bucket)
                .with_region(&s3.region)
                .with_access_key_id(&s3.access_key_id)
                .with_secret_access_key(&s3.secret_access_key)
                .with_virtual_hosted_style_request(s3.virtual_hosted)
                .with_retry(retry.clone())
                .with_client_options(client.with_connect_timeout(limits.connect));
            if let Some(endpoint) = &s3.endpoint {
                builder = builder
                    .with_endpoint(endpoint)
                    .with_allow_http(endpoint.starts_with("http://"));
            }
            builder
                .build()
                .map(|s| Arc::new(s) as Arc<dyn ObjectStore>)
                .map_err(io::Error::other)
        };
        let store = build(ClientOptions::new().with_timeout(limits.request))?;
        // Only a stalled connection is cut: `idle` resets after every piece read.
        let streaming = build(
            ClientOptions::new()
                .with_timeout_disabled()
                .with_config(ClientConfigKey::ReadTimeout, format!("{}ms", limits.idle.as_millis())),
        )?;
        Ok(Self {
            place: Place::Bucket {
                store,
                streaming,
                prefix: s3.prefix.clone(),
            },
        })
    }

    /// From `MEDIA_STORE` and the settings that go with it.
    pub fn configured(cfg: &common::AppConfig) -> io::Result<Self> {
        match &cfg.s3 {
            Some(s3) => Self::s3(s3),
            None => Ok(Self::new(&cfg.media_dir)),
        }
    }

    /// Where the files are, for the logs. Never holds a secret.
    pub fn describe(&self) -> String {
        match &self.place {
            Place::Disk(dir) => format!("disk {}", dir.display()),
            Place::Bucket { store, prefix, .. } => format!("{store} prefix '{prefix}'"),
        }
    }

    /// Whether the files can be reached: the directory can be made, or the bucket answers with these keys.
    pub async fn check(&self) -> io::Result<()> {
        match &self.place {
            Place::Disk(dir) => tokio::fs::create_dir_all(dir).await,
            // A name nobody uses: "not found" is the good answer, a wrong key or bucket gives another error.
            Place::Bucket { store, .. } => match store.head(&Path::from("mtm-check-0")).await {
                Ok(_) | Err(object_store::Error::NotFound { .. }) => Ok(()),
                Err(e) => Err(io::Error::other(e)),
            },
        }
    }

    /// Ids are generated by us (ULID); anything else could escape the directory or the prefix.
    fn checked(id: &str) -> io::Result<&str> {
        if id.is_empty() || id.len() > 64 || !id.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "invalid media id"));
        }
        Ok(id)
    }

    fn key(prefix: &str, id: &str) -> io::Result<Path> {
        Ok(Path::from(format!("{prefix}{}", Self::checked(id)?)))
    }

    /// End it with [`MediaWriter::commit`] or [`MediaWriter::discard`]. Nobody sees the file before the commit.
    pub async fn create(&self, id: &str) -> io::Result<MediaWriter> {
        match &self.place {
            Place::Disk(dir) => {
                let path = dir.join(Self::checked(id)?);
                tokio::fs::create_dir_all(dir).await?;
                let tmp = dir.join(format!("{id}.{}.tmp", ulid::Ulid::generate()));
                Ok(MediaWriter::Disk {
                    file: File::create(&tmp).await?,
                    tmp,
                    path,
                })
            }
            // Sent in parts of 10 MB once it grows past one; the object exists only after the last part.
            Place::Bucket { store, prefix, .. } => Ok(MediaWriter::Bucket(BufWriter::new(
                store.clone(),
                Self::key(prefix, id)?,
            ))),
        }
    }

    pub async fn write(&self, id: &str, bytes: &[u8]) -> io::Result<()> {
        if let Place::Bucket { store, prefix, .. } = &self.place {
            store
                .put(&Self::key(prefix, id)?, Bytes::copy_from_slice(bytes).into())
                .await
                .map_err(io::Error::from)?;
            return Ok(());
        }
        let mut writer = self.create(id).await?;
        match writer.write(bytes).await {
            Ok(()) => writer.commit().await,
            Err(e) => {
                writer.discard().await;
                Err(e)
            }
        }
    }

    pub async fn read(&self, id: &str) -> io::Result<Vec<u8>> {
        match &self.place {
            Place::Disk(dir) => tokio::fs::read(dir.join(Self::checked(id)?)).await,
            Place::Bucket { store, prefix, .. } => {
                let got = store.get(&Self::key(prefix, id)?).await.map_err(io::Error::from)?;
                Ok(got.bytes().await.map_err(io::Error::from)?.to_vec())
            }
        }
    }

    /// For sending in pieces, a part only if asked. [`MediaFile::size`] first, then [`MediaFile::stream`].
    pub async fn open(&self, id: &str) -> io::Result<MediaFile> {
        match &self.place {
            Place::Disk(dir) => {
                let file = File::open(dir.join(Self::checked(id)?)).await?;
                let size = file.metadata().await?.len();
                Ok(MediaFile {
                    size,
                    source: Source::Disk(file),
                })
            }
            Place::Bucket {
                store,
                streaming,
                prefix,
            } => {
                let key = Self::key(prefix, id)?;
                let size = store.head(&key).await.map_err(io::Error::from)?.size;
                Ok(MediaFile {
                    size,
                    source: Source::Bucket {
                        store: streaming.clone(),
                        key,
                    },
                })
            }
        }
    }

    pub async fn remove(&self, id: &str) -> io::Result<()> {
        match &self.place {
            Place::Disk(dir) => tokio::fs::remove_file(dir.join(Self::checked(id)?)).await,
            Place::Bucket { store, prefix, .. } => store.delete(&Self::key(prefix, id)?).await.map_err(io::Error::from),
        }
    }

    pub async fn exists(&self, id: &str) -> io::Result<bool> {
        let found = match &self.place {
            Place::Disk(dir) => tokio::fs::metadata(dir.join(Self::checked(id)?)).await.map(|_| ()),
            Place::Bucket { store, prefix, .. } => store
                .head(&Self::key(prefix, id)?)
                .await
                .map(|_| ())
                .map_err(io::Error::from),
        };
        match found {
            Ok(()) => Ok(true),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(e),
        }
    }
}

/// A stored file opened for sending.
pub struct MediaFile {
    pub size: u64,
    source: Source,
}

enum Source {
    Disk(File),
    Bucket { store: Arc<dyn ObjectStore>, key: Path },
}

impl MediaFile {
    /// `len` bytes from `first`; within [`MediaFile::size`].
    pub async fn stream(self, first: u64, len: u64) -> io::Result<ByteStream> {
        match self.source {
            Source::Disk(mut file) => {
                file.seek(io::SeekFrom::Start(first)).await?;
                let part = file.take(len);
                Ok(Box::pin(futures::stream::try_unfold(part, |mut part| async move {
                    let mut chunk = bytes::BytesMut::with_capacity(CHUNK_BYTES);
                    let read = part.read_buf(&mut chunk).await?;
                    Ok((read > 0).then(|| (chunk.freeze(), part)))
                })))
            }
            Source::Bucket { store, key } => {
                if len == 0 {
                    return Ok(Box::pin(futures::stream::empty()));
                }
                let options = GetOptions {
                    range: Some(GetRange::Bounded(first..first + len)),
                    ..Default::default()
                };
                let got = store.get_opts(&key, options).await.map_err(io::Error::from)?;
                Ok(got.into_stream().map_err(io::Error::from).boxed())
            }
        }
    }
}

/// On disk: a temp file renamed at the end. In a bucket: an upload completed at the end.
pub enum MediaWriter {
    Disk { file: File, tmp: PathBuf, path: PathBuf },
    Bucket(BufWriter),
}

impl MediaWriter {
    pub async fn write(&mut self, bytes: &[u8]) -> io::Result<()> {
        match self {
            Self::Disk { file, .. } => file.write_all(bytes).await,
            Self::Bucket(upload) => upload.write_all(bytes).await,
        }
    }

    /// Stored when it returns.
    pub async fn commit(self) -> io::Result<()> {
        match self {
            Self::Disk { mut file, tmp, path } => {
                let synced = async {
                    // `sync_all` alone does not report the error of the last write.
                    file.flush().await?;
                    file.sync_all().await
                }
                .await;
                drop(file);
                let done = match synced {
                    Ok(()) => tokio::fs::rename(&tmp, &path).await,
                    e => e,
                };
                if done.is_err() {
                    let _ = tokio::fs::remove_file(&tmp).await;
                }
                done
            }
            Self::Bucket(mut upload) => {
                let done = upload.shutdown().await;
                if done.is_err() {
                    let _ = upload.abort().await;
                }
                done
            }
        }
    }

    pub async fn discard(self) {
        match self {
            Self::Disk { mut file, tmp, .. } => {
                let _ = file.flush().await;
                drop(file);
                let _ = tokio::fs::remove_file(&tmp).await;
            }
            // Parts already sent are dropped by the bucket.
            Self::Bucket(mut upload) => {
                let _ = upload.abort().await;
            }
        }
    }
}

/// Content type from the bytes, never from what the sender claims. Formats that can carry scripts (SVG)
/// are not accepted.
pub fn image_content_type(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("image/gif")
    } else if bytes.len() >= 12 && bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WEBP" {
        Some("image/webp")
    } else {
        None
    }
}

/// Container only: whether a browser has the codec inside shows when it plays.
pub fn video_content_type(bytes: &[u8]) -> Option<&'static str> {
    if bytes.len() >= 12 && &bytes[4..8] == b"ftyp" {
        Some(if &bytes[8..12] == b"qt  " {
            "video/quicktime"
        } else {
            "video/mp4"
        })
    } else if bytes.starts_with(&[0x1A, 0x45, 0xDF, 0xA3]) {
        Some("video/webm")
    } else {
        None
    }
}

pub const AMR: &str = "audio/amr";

/// Every type but [`AMR`] plays in browsers.
pub fn audio_content_type(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"#!AMR\n") || bytes.starts_with(b"#!AMR-WB\n") {
        Some(AMR)
    } else if bytes.len() >= 12 && &bytes[4..8] == b"ftyp" {
        Some("audio/mp4")
    } else if bytes.len() >= 12 && bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WAVE" {
        Some("audio/wav")
    } else if bytes.starts_with(b"OggS") {
        Some("audio/ogg")
    } else if bytes.len() >= 2 && bytes[0] == 0xFF && bytes[1] & 0xF6 == 0xF0 {
        // ADTS: the layer bits are 0, which MP3 never has.
        Some("audio/aac")
    } else if bytes.starts_with(b"ID3") || (bytes.len() >= 2 && bytes[0] == 0xFF && bytes[1] & 0xE6 == 0xE2) {
        Some("audio/mpeg")
    } else {
        None
    }
}

/// Type of a file an agent may send, `None` = refused. These four are all that Zalo takes. The content must fit
/// the extension, so a program renamed to .pdf is not passed on to a customer.
pub fn document_type(name: &str, bytes: &[u8]) -> Option<&'static str> {
    let (_, extension) = name.rsplit_once('.')?;
    match extension.to_ascii_lowercase().as_str() {
        "pdf" if bytes.starts_with(b"%PDF-") => Some("application/pdf"),
        "doc" if bytes.starts_with(&[0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1]) => Some("application/msword"),
        "docx" if bytes.starts_with(b"PK\x03\x04") => {
            Some("application/vnd.openxmlformats-officedocument.wordprocessingml.document")
        }
        "csv" if !bytes.is_empty() && !bytes.contains(&0) => Some("text/csv"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_images_by_content() {
        assert_eq!(image_content_type(&[0xFF, 0xD8, 0xFF, 0xE0]), Some("image/jpeg"));
        assert_eq!(image_content_type(b"\x89PNG\r\n\x1a\nrest"), Some("image/png"));
        assert_eq!(image_content_type(b"GIF89a..."), Some("image/gif"));
        assert_eq!(image_content_type(b"RIFF\0\0\0\0WEBPVP8 "), Some("image/webp"));
        for other in [&b""[..], b"RIFF", b"<svg onload=alert(1)>", b"<html>", b"%PDF-1.7"] {
            assert_eq!(image_content_type(other), None);
        }
    }

    #[test]
    fn detects_videos_by_content() {
        assert_eq!(video_content_type(b"\0\0\0\x20ftypisom...."), Some("video/mp4"));
        assert_eq!(video_content_type(b"\0\0\0\x14ftypqt  ...."), Some("video/quicktime"));
        assert_eq!(video_content_type(&[0x1A, 0x45, 0xDF, 0xA3, 1]), Some("video/webm"));
        for other in [&b""[..], b"\0\0\0\x20ftyp", b"<html>ftypisom", b"RIFF\0\0\0\0AVI LIST"] {
            assert_eq!(video_content_type(other), None);
        }
    }

    #[test]
    fn detects_voice_by_content() {
        for (bytes, expected) in [
            (&b"#!AMR\n\x3c"[..], AMR),
            (b"#!AMR-WB\n\x3c", AMR),
            (b"\0\0\0\x20ftypM4A ....", "audio/mp4"),
            (b"RIFF\0\0\0\0WAVEfmt ", "audio/wav"),
            (b"OggS\0", "audio/ogg"),
            (&[0xFF, 0xF1, 0x50], "audio/aac"),
            (b"ID3\x04", "audio/mpeg"),
            (&[0xFF, 0xFB, 0x90], "audio/mpeg"),
            (&[0xFF, 0xF3, 0x48], "audio/mpeg"),
        ] {
            assert_eq!(audio_content_type(bytes), Some(expected), "{bytes:?}");
        }
        for other in [
            &b""[..],
            b"#!AMR",
            b"<script>",
            &[0xFF, 0xD8, 0xFF],
            b"RIFF\0\0\0\0WEBPVP8 ",
        ] {
            assert_eq!(audio_content_type(other), None);
        }
    }

    #[test]
    fn documents_need_a_fitting_extension_and_content() {
        assert_eq!(document_type("Báo giá.PDF", b"%PDF-1.7 ..."), Some("application/pdf"));
        assert_eq!(document_type("a.csv", "tên,giá\n".as_bytes()), Some("text/csv"));
        assert!(document_type("a.docx", b"PK\x03\x04...").is_some());
        for (name, bytes) in [
            ("virus.pdf", &b"MZ\x90\0"[..]),
            ("a.pdf.exe", b"%PDF-1.7"),
            ("a.csv", b"a\0b"),
            ("a.csv", b""),
            ("pdf", b"%PDF-1.7"),
            ("a.xlsx", b"PK\x03\x04"),
        ] {
            assert_eq!(document_type(name, bytes), None, "{name}");
        }
    }

    #[tokio::test]
    async fn a_discarded_copy_leaves_nothing() {
        let dir = std::env::temp_dir().join(format!("mtm-media-{}", ulid::Ulid::generate()));
        let store = MediaStore::new(&dir);
        let mut writer = store.create("01ABC").await.unwrap();
        writer.write(b"half").await.unwrap();
        assert!(store.open("01ABC").await.is_err(), "not visible before commit");
        writer.discard().await;
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[tokio::test]
    async fn writes_reads_overwrites_and_refuses_paths() {
        let dir = std::env::temp_dir().join(format!("mtm-media-{}", ulid::Ulid::generate()));
        let store = MediaStore::new(&dir);
        store.write("01ABC", b"one").await.unwrap();
        store.write("01ABC", b"two").await.unwrap();
        assert_eq!(store.read("01ABC").await.unwrap(), b"two");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1, "temp files must not stay");
        for id in ["", "../x", "a/b", "a\\b", "a.b", "C:x"] {
            assert!(store.write(id, b"x").await.is_err(), "{id}");
            assert!(store.read(id).await.is_err(), "{id}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    async fn collect(file: MediaFile, first: u64, len: u64) -> Vec<u8> {
        let parts: Vec<Bytes> = file.stream(first, len).await.unwrap().try_collect().await.unwrap();
        parts.concat()
    }

    /// What every place must do: the API and the worker rely on it.
    async fn behaves_like_a_store(store: &MediaStore) {
        store.check().await.expect("reachable");
        let id = ulid::Ulid::generate().to_string();
        assert!(!store.exists(&id).await.unwrap());
        assert_eq!(
            store.open(&id).await.err().map(|e| e.kind()),
            Some(io::ErrorKind::NotFound)
        );

        store.write(&id, b"one").await.unwrap();
        store.write(&id, b"0123456789").await.unwrap();
        assert_eq!(store.read(&id).await.unwrap(), b"0123456789", "overwritten");
        let file = store.open(&id).await.unwrap();
        assert_eq!(file.size, 10);
        assert_eq!(collect(file, 0, 10).await, b"0123456789");
        assert_eq!(
            collect(store.open(&id).await.unwrap(), 3, 4).await,
            b"3456",
            "a range for video players"
        );
        assert_eq!(collect(store.open(&id).await.unwrap(), 9, 0).await, b"");

        // Larger than one upload part (10 MB), written in pieces like a customer's video.
        let big_id = ulid::Ulid::generate().to_string();
        let piece: Vec<u8> = (0..1024 * 1024).map(|i| (i % 251) as u8).collect();
        let mut writer = store.create(&big_id).await.unwrap();
        for _ in 0..12 {
            writer.write(&piece).await.unwrap();
        }
        assert!(!store.exists(&big_id).await.unwrap(), "not visible before commit");
        writer.commit().await.unwrap();
        let file = store.open(&big_id).await.unwrap();
        assert_eq!(file.size, 12 * 1024 * 1024);
        let tail = collect(file, 12 * 1024 * 1024 - 5, 5).await;
        assert_eq!(tail, piece[piece.len() - 5..]);

        let gone_id = ulid::Ulid::generate().to_string();
        let mut writer = store.create(&gone_id).await.unwrap();
        writer.write(b"half").await.unwrap();
        writer.discard().await;
        assert!(!store.exists(&gone_id).await.unwrap(), "discarded");

        for bad in ["", "../x", "a/b", "a\\b", "a.b", "C:x"] {
            assert!(store.write(bad, b"x").await.is_err(), "{bad}");
            assert!(store.read(bad).await.is_err(), "{bad}");
            assert!(store.create(bad).await.is_err(), "{bad}");
        }

        store.remove(&id).await.unwrap();
        store.remove(&big_id).await.unwrap();
        assert!(!store.exists(&id).await.unwrap() && !store.exists(&big_id).await.unwrap());
    }

    #[tokio::test]
    async fn disk_behaves_like_a_store() {
        let dir = std::env::temp_dir().join(format!("mtm-media-{}", ulid::Ulid::generate()));
        behaves_like_a_store(&MediaStore::new(&dir)).await;
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0, "temp files must not stay");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The bucket of `docker compose up s3`, or another through S3_TEST_* (never a production bucket: it writes).
    #[tokio::test]
    #[ignore = "needs the local S3: docker compose up -d s3 s3-bucket"]
    async fn s3_behaves_like_a_store() {
        let env = |key: &str, default: &str| std::env::var(key).unwrap_or_else(|_| default.to_string());
        let settings = S3Settings {
            endpoint: Some(env("S3_TEST_ENDPOINT", "http://127.0.0.1:59000")),
            region: "us-east-1".into(),
            bucket: env("S3_TEST_BUCKET", "mtm-test"),
            access_key_id: env("S3_TEST_ACCESS_KEY_ID", "mtm-local"),
            secret_access_key: env("S3_TEST_SECRET_ACCESS_KEY", "mtm-local-secret"),
            // Out of the way of the files the app keeps in the same bucket.
            prefix: format!("test-{}/", ulid::Ulid::generate()),
            virtual_hosted: false,
        };
        let store = MediaStore::s3(&settings).unwrap();
        assert!(!store.describe().contains("mtm-local-secret"));
        behaves_like_a_store(&store).await;

        let wrong = MediaStore::s3(&S3Settings {
            secret_access_key: "wrong".into(),
            ..settings.clone()
        })
        .unwrap();
        assert!(
            wrong.check().await.is_err(),
            "a wrong key shows at the start, not at the first picture"
        );

        // A browser reading a large file slowly: past the request limit, the file still comes whole. Written with
        // the usual limits: 12 MB going up in 500 ms depends on the machine, and the upload is not what is tested.
        let id = ulid::Ulid::generate().to_string();
        let big: Vec<u8> = (0..12 * 1024 * 1024).map(|i| (i % 253) as u8).collect();
        store.write(&id, &big).await.unwrap();
        let quick = Limits {
            request: Duration::from_millis(500),
            ..Limits::default()
        };
        let store = MediaStore::s3_with(&settings, quick).unwrap();
        let file = store.open(&id).await.unwrap();
        let size = file.size;
        let mut stream = file.stream(0, size).await.unwrap();
        let mut got = Vec::new();
        while let Some(piece) = stream.next().await {
            got.extend_from_slice(&piece.unwrap());
            if got.len() < 1024 * 1024 {
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }
        assert_eq!(got.len(), big.len(), "not cut by the request limit");
        assert!(got == big);
        store.remove(&id).await.unwrap();
    }

    /// A bucket that takes the connection but never answers: the error comes within the limits, not after minutes.
    #[tokio::test]
    async fn a_silent_bucket_fails_within_the_limits() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}", listener.local_addr().unwrap());
        // Accepts and holds every connection, says nothing.
        tokio::spawn(async move {
            let mut held = Vec::new();
            while let Ok((socket, _)) = listener.accept().await {
                held.push(socket);
            }
        });
        let settings = S3Settings {
            endpoint: Some(endpoint),
            region: "us-east-1".into(),
            bucket: "b".into(),
            access_key_id: "k".into(),
            secret_access_key: "s".into(),
            prefix: String::new(),
            virtual_hosted: false,
        };
        let limits = Limits {
            connect: Duration::from_millis(300),
            request: Duration::from_millis(300),
            idle: Duration::from_millis(300),
            retries: 2,
            retry_window: Duration::from_secs(2),
        };
        let store = MediaStore::s3_with(&settings, limits).unwrap();
        let started = std::time::Instant::now();
        assert!(store.write("01ABC", b"x").await.is_err());
        assert!(store.read("01ABC").await.is_err());
        assert!(store.check().await.is_err());
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "took {:?}",
            started.elapsed()
        );
    }

    #[test]
    fn default_limits_answer_an_agent_in_about_a_minute_at_most() {
        let l = Limits::default();
        // The first try, then retries started within the window: each can run for a whole request.
        let worst = l.retry_window + l.request * 2;
        assert!(worst <= Duration::from_secs(80), "{worst:?}");
        assert!(l.retries >= 1 && l.connect < l.request);
    }
}
