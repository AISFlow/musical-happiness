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

use super::{OpenedFile, StorageError};
use crate::config::S3Config;
use crate::config::map_tiles::{MapTilesPlan, MapTilesStorageKind};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const READ_TIMEOUT: Duration = Duration::from_secs(15);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(60);
const MAX_RETRIES: usize = 2;
const RETRY_TIMEOUT: Duration = Duration::from_secs(10);

/// Metadata for one basemap asset returned by [`BasemapStore::head`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BasemapMeta {
    /// Total byte length of the object.
    pub size: u64,
    /// Strong quoted HTTP `ETag` derived from object identity, length, and version stamp.
    pub etag: String,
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
                    Ok(meta) if meta.is_file() => {
                        let size = meta.len();
                        let stamp = meta
                            .modified()
                            .ok()
                            .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
                            .map_or(0_u128, |d| d.as_nanos());
                        Ok(Some(BasemapMeta {
                            size,
                            etag: strong_etag(key, size, &stamp.to_le_bytes()),
                        }))
                    }
                    Ok(_) => Ok(None),
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
                    Err(error) => Err(error.into()),
                }
            }
            BasemapBackend::S3 { store, prefix } => {
                let path = object_key(prefix, key)?;
                match store.head(&path).await {
                    Ok(meta) => {
                        let stamp = meta.e_tag.as_deref().map_or(&[][..], str::as_bytes);
                        let fallback = meta.last_modified.timestamp_nanos_opt().unwrap_or(0);
                        let version = if stamp.is_empty() {
                            fallback.to_le_bytes().to_vec()
                        } else {
                            stamp.to_vec()
                        };
                        Ok(Some(BasemapMeta {
                            size: meta.size,
                            etag: strong_etag(key, meta.size, &version),
                        }))
                    }
                    Err(object_store::Error::NotFound { .. }) => Ok(None),
                    Err(error) => Err(StorageError::ObjectStore(error)),
                }
            }
        }
    }

    /// Opens a streaming reader for `range` (or the whole small asset) with `O(1)` memory.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::NotFound`], [`StorageError::InvalidPath`], or the
    /// underlying storage error.
    pub async fn open(
        &self,
        key: &str,
        range: Option<Range<u64>>,
    ) -> Result<OpenedFile, StorageError> {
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
                let size = file.metadata().await?.len();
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
                Ok(OpenedFile { stream, size })
            }
            BasemapBackend::S3 { store, prefix } => {
                let path = object_key(prefix, key)?;
                let options = GetOptions {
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
                let size = result.meta.size;
                let stream = result
                    .into_stream()
                    .map_err(StorageError::ObjectStore)
                    .boxed();
                Ok(OpenedFile { stream, size })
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

fn strong_etag(key: &str, size: u64, version: &[u8]) -> String {
    let mut hasher = Sha256::new();
    for part in [key.as_bytes(), &size.to_le_bytes(), version] {
        hasher.update(u64::try_from(part.len()).unwrap_or(u64::MAX).to_le_bytes());
        hasher.update(part);
    }
    format!("\"{}\"", fvoci_model::lower_hex(&hasher.finalize()))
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
