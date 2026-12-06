//! Read-only basemap object store for `/api/geo/*` (`.pmtiles`, PBF glyphs, sprites).
//!
//! Physically separate from [`super::FileBackend`]: it never writes, deletes, or lists
//! into organization file reconciliation, `loose_objects`, or `org_usage` quotas. Every
//! read streams chunks directly from local disk or S3/R2 in strictly `O(1)` memory.

use std::fmt;
use std::io::SeekFrom;
use std::ops::Range;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use futures_util::{StreamExt as _, TryStreamExt as _};
use object_store::aws::{AmazonS3Builder, AmazonS3ConfigKey};
use object_store::path::Path as ObjectPath;
use object_store::{
    BackoffConfig, ClientConfigKey, GetOptions, GetRange, ObjectStore, ObjectStoreExt as _,
    RetryConfig,
};
use sha2::{Digest as _, Sha256};
use tokio::fs;
use tokio::io::{AsyncReadExt as _, AsyncSeekExt as _};
use tokio_util::io::ReaderStream;

use super::{FileStream, StorageError};
use crate::config::S3Config;
use crate::config::map_tiles::{MapTilesPlan, MapTilesStorageKind};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const READ_TIMEOUT: Duration = Duration::from_secs(15);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(60);
const MAX_RETRIES: usize = 2;
const RETRY_TIMEOUT: Duration = Duration::from_secs(10);

/// Metadata for one basemap asset returned by [`BasemapStore::head`] and [`BasemapStore::open`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BasemapMeta {
    /// Total byte length of the object.
    pub size: u64,
    /// Strong quoted HTTP `ETag` derived from object identity, length, and version stamp.
    pub etag: String,
    /// Raw backend entity tag sent as S3 `If-Match` when opening the object.
    pub(crate) raw_etag: Option<String>,
}

/// Streaming handle and observed metadata returned by [`BasemapStore::open`].
pub struct OpenedBasemap {
    /// Byte stream of the requested range or whole small asset.
    pub stream: FileStream,
    /// Metadata observed on the opened object for TOCTOU verification.
    pub meta: BasemapMeta,
}

impl fmt::Debug for OpenedBasemap {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OpenedBasemap")
            .field("meta", &self.meta)
            .finish_non_exhaustive()
    }
}

/// Read-only basemap storage isolated from organization files.
#[derive(Clone)]
pub struct BasemapStore {
    inner: BasemapBackend,
}

#[derive(Clone)]
enum BasemapBackend {
    Local(PathBuf),
    S3 {
        store: Arc<dyn ObjectStore>,
        prefix: String,
    },
}

impl fmt::Debug for BasemapStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.inner {
            BasemapBackend::Local(root) => {
                f.debug_tuple("BasemapStore::Local").field(root).finish()
            }
            BasemapBackend::S3 { prefix, .. } => f
                .debug_struct("BasemapStore::S3")
                .field("prefix", prefix)
                .finish_non_exhaustive(),
        }
    }
}

impl BasemapStore {
    /// Creates a read-only basemap store from the validated configuration plan, or `None`
    /// when server-side `/api/geo/*` basemap storage is disabled.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::Config`] if the S3/R2 basemap client cannot be constructed.
    pub fn from_plan(plan: &MapTilesPlan) -> Result<Option<Self>, StorageError> {
        match &plan.storage {
            MapTilesStorageKind::None => Ok(None),
            MapTilesStorageKind::Local(root) => Ok(Some(Self {
                inner: BasemapBackend::Local(root.clone()),
            })),
            MapTilesStorageKind::S3(s3) => Ok(Some(Self {
                inner: build_s3_basemap(s3)?,
            })),
        }
    }

    /// Reads object size and strong quoted `ETag` without streaming object bytes.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::InvalidPath`] for non-canonical keys or the underlying
    /// storage I/O error.
    pub async fn head(&self, key: &str) -> Result<Option<BasemapMeta>, StorageError> {
        match &self.inner {
            BasemapBackend::Local(root) => {
                let resolved = resolve_local(root, key)?;
                match fs::metadata(&resolved).await {
                    Ok(meta) if meta.is_file() => Ok(Some(local_meta(key, &meta)?)),
                    Ok(_) => Ok(None),
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
                    Err(error) => Err(error.into()),
                }
            }
            BasemapBackend::S3 { store, prefix } => {
                let path = object_key(prefix, key)?;
                match store.head(&path).await {
                    Ok(meta) => Ok(Some(s3_meta(key, &meta)?)),
                    Err(object_store::Error::NotFound { .. }) => Ok(None),
                    Err(error) => Err(StorageError::ObjectStore(error)),
                }
            }
        }
    }

    /// Opens a streaming reader for `range` (or the whole small asset) with `O(1)` memory.
    ///
    /// When `if_match` carries a raw backend `ETag` on S3, the store enforces it conditionally
    /// (`If-Match`) and returns `object_store::Error::Precondition` on concurrent replacement.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::NotFound`], [`StorageError::InvalidPath`], or the
    /// underlying storage error.
    pub async fn open(
        &self,
        key: &str,
        range: Option<Range<u64>>,
        if_match: Option<&str>,
    ) -> Result<OpenedBasemap, StorageError> {
        match &self.inner {
            BasemapBackend::Local(root) => {
                let resolved = resolve_local(root, key)?;
                let mut file = fs::File::open(&resolved).await.map_err(|error| {
                    if error.kind() == std::io::ErrorKind::NotFound {
                        StorageError::NotFound(key.to_owned())
                    } else {
                        StorageError::Io(error)
                    }
                })?;
                let file_meta = file.metadata().await?;
                if !file_meta.is_file() {
                    return Err(StorageError::NotFound(key.to_owned()));
                }
                let meta = local_meta(key, &file_meta)?;
                let stream = match range {
                    None => ReaderStream::new(file).map_err(StorageError::from).boxed(),
                    Some(bounds) => {
                        file.seek(SeekFrom::Start(bounds.start)).await?;
                        let length = bounds.end.saturating_sub(bounds.start);
                        ReaderStream::new(file.take(length))
                            .map_err(StorageError::from)
                            .boxed()
                    }
                };
                Ok(OpenedBasemap { stream, meta })
            }
            BasemapBackend::S3 { store, prefix } => {
                let path = object_key(prefix, key)?;
                let options = GetOptions {
                    if_match: if_match.map(str::to_owned),
                    range: range.map(GetRange::Bounded),
                    ..GetOptions::default()
                };
                let result = store
                    .get_opts(&path, options)
                    .await
                    .map_err(|error| match error {
                        object_store::Error::NotFound { .. } => {
                            StorageError::NotFound(key.to_owned())
                        }
                        other => StorageError::ObjectStore(other),
                    })?;
                let meta = s3_meta(key, &result.meta)?;
                let stream = result
                    .into_stream()
                    .map_err(StorageError::ObjectStore)
                    .boxed();
                Ok(OpenedBasemap { stream, meta })
            }
        }
    }
}

fn resolve_local(root: &Path, key: &str) -> Result<PathBuf, StorageError> {
    let relative = Path::new(key);
    let plain = fvoci_model::is_storage_path(key)
        && relative
            .components()
            .all(|component| matches!(component, Component::Normal(_)));
    if plain {
        Ok(root.join(relative))
    } else {
        Err(StorageError::InvalidPath(key.to_owned()))
    }
}

fn object_key(prefix: &str, key: &str) -> Result<ObjectPath, StorageError> {
    if !fvoci_model::is_storage_path(key) {
        return Err(StorageError::InvalidPath(key.to_owned()));
    }
    Ok(if prefix.is_empty() {
        ObjectPath::from(key)
    } else {
        ObjectPath::from(format!("{prefix}/{key}"))
    })
}

fn local_meta(key: &str, meta: &std::fs::Metadata) -> Result<BasemapMeta, StorageError> {
    let size = meta.len();
    let modified = meta.modified()?;
    let since_epoch = modified
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_err(|error| {
            StorageError::Io(std::io::Error::other(format!(
                "basemap asset {key:?} has modification time before UNIX_EPOCH: {error}"
            )))
        })?;
    Ok(BasemapMeta {
        size,
        etag: strong_etag(key, size, &since_epoch.as_nanos().to_le_bytes())?,
        raw_etag: None,
    })
}

fn s3_meta(key: &str, meta: &object_store::ObjectMeta) -> Result<BasemapMeta, StorageError> {
    let raw_etag = meta.e_tag.as_deref().filter(|tag| !tag.is_empty());
    let version = if let Some(tag) = raw_etag {
        tag.as_bytes().to_vec()
    } else {
        let nanos = meta.last_modified.timestamp_nanos_opt().ok_or_else(|| {
            StorageError::Io(std::io::Error::other(format!(
                "basemap asset {key:?} has no ETag and an out-of-range last_modified timestamp"
            )))
        })?;
        if nanos <= 0 {
            return Err(StorageError::Io(std::io::Error::other(format!(
                "basemap asset {key:?} has neither an ETag nor a valid last_modified timestamp"
            ))));
        }
        nanos.to_le_bytes().to_vec()
    };
    Ok(BasemapMeta {
        size: meta.size,
        etag: strong_etag(key, meta.size, &version)?,
        raw_etag: raw_etag.map(str::to_owned),
    })
}

fn strong_etag(key: &str, size: u64, version: &[u8]) -> Result<String, StorageError> {
    let mut hasher = Sha256::new();
    for part in [key.as_bytes(), &size.to_le_bytes(), version] {
        let len = u64::try_from(part.len()).map_err(|error| {
            StorageError::Io(std::io::Error::other(format!(
                "basemap ETag component length exceeds u64: {error}"
            )))
        })?;
        hasher.update(len.to_le_bytes());
        hasher.update(part);
    }
    Ok(format!(
        "\"{}\"",
        fvoci_model::lower_hex(&hasher.finalize())
    ))
}

fn build_s3_basemap(config: &S3Config) -> Result<BasemapBackend, StorageError> {
    if config.bucket.is_empty() {
        return Err(StorageError::Config(
            "map_tiles_s3_bucket is empty".to_owned(),
        ));
    }
    let mut builder = if config.access_key_id.is_empty() {
        AmazonS3Builder::from_env()
    } else {
        AmazonS3Builder::new()
            .with_access_key_id(&config.access_key_id)
            .with_secret_access_key(&config.secret_access_key)
    };
    builder = builder.with_bucket_name(&config.bucket);
    if !config.region.is_empty() {
        builder = builder.with_region(&config.region);
    }
    if !config.endpoint.is_empty() {
        let scheme = if config.https { "https" } else { "http" };
        builder = builder
            .with_endpoint(format!("{scheme}://{}", config.endpoint))
            .with_virtual_hosted_style_request(false);
    }
    builder = builder.with_allow_http(!config.https);
    let client = AmazonS3ConfigKey::Client;
    builder = builder
        .with_config(
            client(ClientConfigKey::ConnectTimeout),
            format!("{}ms", CONNECT_TIMEOUT.as_millis()),
        )
        .with_config(
            client(ClientConfigKey::ReadTimeout),
            format!("{}ms", READ_TIMEOUT.as_millis()),
        )
        .with_config(
            client(ClientConfigKey::Timeout),
            format!("{}ms", REQUEST_TIMEOUT.as_millis()),
        )
        .with_retry(RetryConfig {
            backoff: BackoffConfig::default(),
            max_retries: MAX_RETRIES,
            retry_timeout: RETRY_TIMEOUT,
        });
    let store: Arc<dyn ObjectStore> = Arc::new(
        builder
            .build()
            .map_err(|error| StorageError::Config(error.to_string()))?,
    );
    Ok(BasemapBackend::S3 {
        store,
        prefix: config.key_prefix.trim_matches('/').to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use object_store::ObjectMeta;

    use super::*;

    #[test]
    fn s3_meta_requires_etag_or_positive_last_modified() {
        let missing = ObjectMeta {
            location: ObjectPath::from("planet.pmtiles"),
            last_modified: SystemTime::UNIX_EPOCH.into(),
            size: 128,
            e_tag: None,
            version: None,
        };
        assert!(
            s3_meta("planet.pmtiles", &missing).is_err(),
            "missing both e_tag and last_modified must fail instead of hashing zero"
        );

        let with_etag = ObjectMeta {
            e_tag: Some("\"abc\"".to_owned()),
            ..missing.clone()
        };
        let meta = s3_meta("planet.pmtiles", &with_etag).expect("e_tag is a valid stamp");
        assert_eq!(meta.raw_etag.as_deref(), Some("\"abc\""));

        let with_time = ObjectMeta {
            last_modified: (SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000)).into(),
            ..missing
        };
        let time_meta = s3_meta("planet.pmtiles", &with_time).expect("positive mtime is valid");
        assert_eq!(time_meta.raw_etag, None);
        assert_ne!(time_meta.etag, meta.etag);
    }

    #[tokio::test]
    async fn local_meta_detects_same_size_replacement_and_rejects_pre_epoch_mtime() {
        let dir = std::env::temp_dir().join(format!("fvoci-basemap-{}", fvoci_model::new_id()));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        let file_path = dir.join("planet.pmtiles");
        std::fs::write(&file_path, b"PMTiles\x03aaaa").expect("write v1");

        let store = BasemapStore {
            inner: BasemapBackend::Local(dir.clone()),
        };
        let head1 = store
            .head("planet.pmtiles")
            .await
            .expect("head v1")
            .expect("exists");

        // Same-size replacement with distinct mtime produces a different ETag on open.
        std::fs::write(&file_path, b"PMTiles\x03bbbb").expect("write v2");
        let later = SystemTime::now() + Duration::from_secs(5);
        std::fs::File::options()
            .write(true)
            .open(&file_path)
            .expect("reopen")
            .set_modified(later)
            .expect("bump mtime");
        let opened = store
            .open("planet.pmtiles", Some(0..8), None)
            .await
            .expect("open v2");
        assert_eq!(opened.meta.size, head1.size);
        assert_ne!(opened.meta.etag, head1.etag);

        // Pre-UNIX_EPOCH mtime returns a StorageError instead of silently hashing 0.
        if let Some(before_epoch) = SystemTime::UNIX_EPOCH.checked_sub(Duration::from_secs(60))
            && std::fs::File::options()
                .write(true)
                .open(&file_path)
                .expect("reopen pre-epoch")
                .set_modified(before_epoch)
                .is_ok()
        {
            assert!(
                store.head("planet.pmtiles").await.is_err(),
                "pre-UNIX_EPOCH mtime must return StorageError"
            );
        }

        if let Err(error) = std::fs::remove_dir_all(&dir) {
            panic!("failed to remove temp dir {}: {error}", dir.display());
        }
    }
}
