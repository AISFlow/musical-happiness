//! The S3 file backend.

use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use bytes::Bytes;
use futures_util::StreamExt as _;
use object_store::aws::{AmazonS3, AmazonS3Builder, AmazonS3ConfigKey, S3CopyIfNotExists};
use object_store::buffered::BufWriter;
use object_store::path::Path;
use object_store::{
    BackoffConfig, ClientConfigKey, GetOptions, GetRange, ObjectStore, ObjectStoreExt as _,
    PutMode, PutOptions, PutPayload, RetryConfig,
};
use sha2::{Digest as _, Sha256};
use tokio::io::{AsyncRead, AsyncReadExt as _, AsyncWriteExt as _};

use self::r2_guard::{
    ActiveWritePaths, PartLengthTracker, UnfinishedMultipartWrite, convert, millis,
};
use self::requests::{BucketRequests, Reach};
use self::watched::{WatchedStream, WatchedWriter};
use super::{ObjectListing, OpenedFile, StorageError, StoredObject, UNANSWERED_FOR};
use crate::config::{PublicBucket, S3Config};
use crate::metrics::Metrics;

pub use self::presign::{SIGNED_REQUEST_LIFETIME, SignedRequest};
pub use self::r2_guard::validate_r2_part_sizes;
pub use self::requests::OpenMultipartUpload;

mod multipart;
mod presign;
mod r2_guard;
mod requests;
#[cfg(test)]
mod tests;
mod watched;

/// Request and retry timeouts for S3 operations.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const DEFAULT_READ_TIMEOUT: Duration = Duration::from_secs(30);
const DEFAULT_REQUEST_TIMEOUT: Duration = Duration::from_hours(1);
const MAX_RETRIES: usize = 2;
const RETRY_TIMEOUT: Duration = Duration::from_secs(10);

/// S3 / Cloudflare R2 object-storage backend with strict R2 equal-part-length checks.
#[derive(Debug, Clone)]
pub struct S3Files {
    store: Arc<dyn ObjectStore>,
    multipart: Arc<AmazonS3>,
    prefix: String,
    pub(super) metrics: Metrics,
    multipart_metrics: Metrics,
    failure_epoch: Arc<AtomicU64>,
    part_lengths: PartLengthTracker,
    active_writes: ActiveWritePaths,
    requests: Arc<BucketRequests>,
    /// The bucket as a browser reaches it, for the uploads the server signs.
    public: Option<Arc<PublicBucket>>,
    /// The region requests are signed for.
    region: String,
    /// Whether a new object is asked to be encrypted (`server_side_encryption`).
    encrypts: bool,
    commits: multipart::CommitRoom,
}

impl S3Files {
    /// Creates a backend from the S3 settings.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::Config`] if no bucket is set or the client cannot be built.
    pub fn new(config: &S3Config) -> Result<Self, StorageError> {
        let builder = if config.access_key_id.is_empty() {
            AmazonS3Builder::from_env()
        } else {
            AmazonS3Builder::new()
                .with_access_key_id(&config.access_key_id)
                .with_secret_access_key(&config.secret_access_key)
        };
        Self::with_builder(builder, config)
    }

    /// [`S3Files::new`] from `builder`, which holds the key and what the environment
    /// says; the configuration's settings go over it.
    fn with_builder(mut builder: AmazonS3Builder, config: &S3Config) -> Result<Self, StorageError> {
        if config.bucket.is_empty() {
            return Err(StorageError::Config(
                "file_storage_s3.bucket is empty".to_owned(),
            ));
        }
        builder = builder.with_bucket_name(&config.bucket);
        if !config.region.is_empty() {
            builder = builder.with_region(&config.region);
        }
        if !config.endpoint.is_empty() {
            // A custom endpoint means an S3-compatible server, which is addressed by path
            // (`host/bucket/key`), not by a bucket subdomain.
            let scheme = if config.https { "https" } else { "http" };
            builder = builder
                .with_endpoint(format!("{scheme}://{}", config.endpoint))
                .with_virtual_hosted_style_request(false);
        }
        builder = builder.with_allow_http(!config.https);
        if config.server_side_encryption {
            // Server-side encryption with keys managed by the object store (SSE-S3).
            let key: AmazonS3ConfigKey = "aws_server_side_encryption"
                .parse()
                .map_err(|error: object_store::Error| StorageError::Config(error.to_string()))?;
            builder = builder.with_config(key, "AES256");
        }
        // Set key by key: client options set as a whole would drop those the
        // environment and `with_allow_http` gave.
        let client = |key| AmazonS3ConfigKey::Client(key);
        builder = builder.with_config(
            client(ClientConfigKey::ConnectTimeout),
            millis(CONNECT_TIMEOUT),
        );
        builder = match u64::try_from(config.timeout_ms) {
            Ok(timeout @ 1..) => {
                builder.with_config(client(ClientConfigKey::Timeout), format!("{timeout}ms"))
            }
            _ => builder
                .with_config(
                    client(ClientConfigKey::Timeout),
                    millis(DEFAULT_REQUEST_TIMEOUT),
                )
                .with_config(
                    client(ClientConfigKey::ReadTimeout),
                    millis(DEFAULT_READ_TIMEOUT),
                ),
        };
        // A copy completes an upload in parts of one part with `If-None-Match: *`, which
        // the store refuses where an object is: a copy never replaces one.
        builder = builder.with_copy_if_not_exists(S3CopyIfNotExists::Multipart);
        builder = builder.with_retry(RetryConfig {
            backoff: BackoffConfig::default(),
            max_retries: MAX_RETRIES,
            retry_timeout: RETRY_TIMEOUT,
        });

        // The region and the endpoint of the store's requests, the environment's when
        // the configuration names none, for the requests and signatures it does not make.
        let reach = Reach::of(&builder);
        let store = builder
            .build()
            .map_err(|error| StorageError::Config(error.to_string()))?;
        let multipart = Arc::new(store);
        let store: Arc<dyn ObjectStore> = Arc::<AmazonS3>::clone(&multipart);
        let prefix = config.key_prefix.trim_matches('/').to_owned();
        let public = PublicBucket::parse(&config.public_url)
            .map_err(|error| StorageError::Config(error.to_string()))?
            .map(Arc::new);
        let region = reach.region.clone();
        let credentials = Some(Arc::clone(multipart.credentials()));
        let requests = Arc::new(BucketRequests::new(
            config,
            reach,
            prefix.clone(),
            credentials,
        )?);
        Ok(Self {
            store,
            multipart,
            prefix,
            metrics: Metrics::none(),
            multipart_metrics: Metrics::none(),
            failure_epoch: Arc::new(AtomicU64::new(0)),
            part_lengths: PartLengthTracker::default(),
            active_writes: ActiveWritePaths::default(),
            requests,
            public,
            region,
            encrypts: config.server_side_encryption,
            commits: multipart::CommitRoom::default(),
        })
    }

    /// Current failure epoch, incremented on every real storage or transport error.
    pub(crate) fn failure_epoch(&self) -> u64 {
        self.failure_epoch.load(Ordering::Acquire)
    }

    /// Records a real S3 storage or transport failure, bumping [`Self::failure_epoch`].
    pub(crate) fn note_failure(&self) {
        self.failure_epoch.fetch_add(1, Ordering::Release);
    }

    /// Records a failure if `result` is a real storage or transport error.
    fn record_result<T>(&self, result: &Result<T, StorageError>) {
        if let Err(error) = result
            && super::is_storage_failure(error)
        {
            self.note_failure();
        }
    }

    /// Runs one S3 request, noting failure early if unanswered for [`UNANSWERED_FOR`].
    async fn watched<T>(
        &self,
        request: impl Future<Output = Result<T, StorageError>>,
    ) -> Result<T, StorageError> {
        let mut request = std::pin::pin!(request);
        if let Ok(answer) = tokio::time::timeout(UNANSWERED_FOR, &mut request).await {
            return answer;
        }
        tracing::warn!(
            after = ?UNANSWERED_FOR,
            "a request of the object store has no answer yet"
        );
        self.note_failure();
        request.await
    }

    /// The same backend, measuring its operations into `metrics`.
    pub(super) fn measured(self, metrics: Metrics) -> Self {
        Self {
            multipart_metrics: metrics.clone(),
            metrics,
            ..self
        }
    }

    /// The object key of a stored path: the configured prefix followed by the path.
    ///
    /// Characters that are not allowed in a key segment are percent-encoded by `object_store`.
    fn key(&self, path: &str) -> Result<Path, StorageError> {
        // One spelling of a place: the key of `a//b` would be that of `a/b`.
        if !fvoci_model::is_storage_path(path) {
            return Err(StorageError::InvalidPath(path.to_owned()));
        }
        Ok(if self.prefix.is_empty() {
            Path::from(path)
        } else {
            Path::from(format!("{}/{path}", self.prefix))
        })
    }

    pub(super) async fn put_bytes(&self, path: &str, bytes: Bytes) -> Result<(), StorageError> {
        let key = self.key(path)?;
        self.watched(self.put_new(&key, path, PutPayload::from_bytes(bytes)))
            .await
    }

    /// Puts `bytes` at `path`, replacing any object there ([`super::FileBackend::replace`]).
    #[cfg(feature = "test-util")]
    pub(super) async fn replace(&self, path: &str, bytes: Bytes) -> Result<(), StorageError> {
        let key = self.key(path)?;
        let put = self
            .store
            .put_opts(&key, PutPayload::from_bytes(bytes), PutOptions::default());
        self.watched(async { put.await.map(|_| ()).map_err(StorageError::ObjectStore) })
            .await
    }

    /// Puts `payload` at `key` only if no object is there (`If-None-Match: *`). The store
    /// may have taken a write whose answer was lost: the request sent again, by
    /// `object_store` after a fault or by a caller after a failure, is then refused for
    /// the object the first one made. So an object found there is read back, and one
    /// that is `payload` byte for byte ([`S3Files::holds`]) is the write done. Any other
    /// object is kept and refused.
    async fn put_new(
        &self,
        key: &Path,
        path: &str,
        payload: PutPayload,
    ) -> Result<(), StorageError> {
        let sent = payload.clone();
        match self
            .store
            .put_opts(key, payload, PutOptions::from(PutMode::Create))
            .await
        {
            Ok(_) => Ok(()),
            Err(object_store::Error::AlreadyExists { .. }) if self.holds(key, &sent).await? => {
                Ok(())
            }
            Err(object_store::Error::AlreadyExists { .. }) => {
                Err(StorageError::AlreadyExists(path.to_owned()))
            }
            Err(error) => Err(StorageError::ObjectStore(error)),
        }
    }

    /// Whether the object at `key` is `sent`: of its exact length, and of its SHA-256,
    /// which is read from the bytes themselves (no store's `ETag` is trusted for it).
    async fn holds(&self, key: &Path, sent: &PutPayload) -> Result<bool, StorageError> {
        let found = match self.store.get(key).await {
            Ok(found) => found,
            Err(object_store::Error::NotFound { .. }) => return Ok(false),
            Err(error) => return Err(StorageError::ObjectStore(error)),
        };
        if u64::try_from(sent.content_length()).ok() != Some(found.meta.size) {
            return Ok(false);
        }
        let (mut stored, mut ours) = (Sha256::new(), Sha256::new());
        let mut stream = found.into_stream();
        while let Some(chunk) = stream.next().await {
            stored.update(chunk.map_err(StorageError::ObjectStore)?);
        }
        sent.iter().for_each(|chunk| ours.update(chunk));
        Ok(stored.finalize() == ours.finalize())
    }

    /// Stores what `reader` yields at `path`, where no object may be. What fits in one
    /// part is put whole on the condition; a longer object goes up in parts through
    /// `object_store`'s writer, which completes them unconditioned: its paths are new by
    /// construction (each a fresh identifier), so no object is there to replace.
    pub(super) async fn write(
        &self,
        path: &str,
        reader: &mut (dyn AsyncRead + Send + Unpin),
    ) -> Result<u64, StorageError> {
        let key = self.key(path)?;
        let part = fvoci_model::BLOB_PART_BYTES;
        let mut head = Vec::with_capacity(part);
        let limit = u64::try_from(part).unwrap_or(u64::MAX).saturating_add(1);
        (&mut *reader).take(limit).read_to_end(&mut head).await?;
        if head.len() <= part {
            let written = u64::try_from(head.len()).unwrap_or(u64::MAX);
            let payload = PutPayload::from_bytes(Bytes::from(head));
            self.watched(self.put_new(&key, path, payload)).await?;
            return Ok(written);
        }
        let writer =
            BufWriter::with_capacity(Arc::clone(&self.store), key, part).with_max_concurrency(2);
        let mut guard = UnfinishedMultipartWrite::new(writer, path.to_owned(), &self.active_writes);
        // The waits on the bucket are watched, not the time the reader takes.
        let writer = guard.writer.as_mut().expect("writer just initialized");
        let mut writer = WatchedWriter::new(writer, Arc::clone(&self.failure_epoch));
        let mut reader = head.as_slice().chain(reader);
        let written = match tokio::io::copy(&mut reader, &mut writer).await {
            Ok(written) => written,
            Err(error) => {
                // A large object is uploaded in parts; without this they would stay in
                // the bucket.
                if let Some(mut w) = guard.writer.take()
                    && let Err(abort) = w.abort().await
                {
                    tracing::warn!(error = %abort, path, "cannot abort the unfinished upload");
                }
                return Err(error.into());
            }
        };
        let mut writer = guard.writer.take().expect("writer still held");
        // A writer whose end failed has nothing left to abort: `object_store` aborts an
        // upload in parts itself when its end fails, and `BufWriter::abort` panics once the
        // writer was shut down.
        WatchedWriter::new(&mut writer, Arc::clone(&self.failure_epoch))
            .shutdown()
            .await?;
        Ok(written)
    }

    /// Writes `bytes` at `path`, reads them back, and removes them for readiness checks.
    pub(super) async fn check(
        &self,
        path: &str,
        bytes: &'static [u8],
    ) -> Result<Bytes, StorageError> {
        let key = self.key(path)?;
        // The one write that replaces: a probe left by a check that stopped half-way, or
        // one of another server's at the same time, is written over.
        self.store
            .put_opts(
                &key,
                PutPayload::from_static(bytes),
                PutOptions::from(PutMode::Overwrite),
            )
            .await
            .map_err(StorageError::ObjectStore)?;
        let read = async { self.store.get(&key).await?.bytes().await }
            .await
            .map_err(StorageError::ObjectStore);
        // Removed also when it could not be read.
        let removed = self.remove(&key).await;
        let read = read?;
        removed?;
        Ok(read)
    }

    pub(super) async fn size(&self, path: &str) -> Result<Option<u64>, StorageError> {
        let key = self.key(path)?;
        self.watched(async {
            match self.store.head(&key).await {
                Ok(meta) => Ok(Some(meta.size)),
                Err(object_store::Error::NotFound { .. }) => Ok(None),
                Err(error) => Err(StorageError::ObjectStore(error)),
            }
        })
        .await
    }

    /// Opens the object at `path` (whole or bounded `range`) and returns stream + total size.
    pub(super) async fn open(
        &self,
        path: &str,
        range: Option<Range<u64>>,
    ) -> Result<OpenedFile, StorageError> {
        let key = self.key(path)?;
        let options = GetOptions {
            range: range.map(GetRange::Bounded),
            ..GetOptions::default()
        };
        let result = self
            .watched(async {
                self.store
                    .get_opts(&key, options)
                    .await
                    .map_err(|error| convert(error, path))
            })
            .await?;
        let (size, etag) = (result.meta.size, result.meta.e_tag.clone());
        let stream =
            WatchedStream::new(result.into_stream(), Arc::clone(&self.failure_epoch)).boxed();
        Ok(OpenedFile { stream, size, etag })
    }

    pub(super) async fn copy(&self, from: &str, to: &str) -> Result<(), StorageError> {
        let (source, target) = (self.key(from)?, self.key(to)?);
        self.watched(async {
            self.store
                .copy_if_not_exists(&source, &target)
                .await
                .map_err(|error| convert_new(error, from, to))
        })
        .await
    }

    pub(super) async fn delete(&self, path: &str) -> Result<(), StorageError> {
        let key = self.key(path)?;
        self.watched(self.remove(&key)).await
    }

    /// Removes the object `key`, unwatched: the readiness check's own probe removes its
    /// object with it. What is gone is removed.
    async fn remove(&self, key: &Path) -> Result<(), StorageError> {
        match self.store.delete(key).await {
            Ok(()) | Err(object_store::Error::NotFound { .. }) => Ok(()),
            Err(error) => Err(StorageError::ObjectStore(error)),
        }
    }

    pub(super) fn list(&self) -> ObjectListing {
        let prefix = (!self.prefix.is_empty()).then(|| Path::from(self.prefix.as_str()));
        // The listing names keys as the object store encodes them: the prefix too.
        let strip = prefix
            .as_ref()
            .map_or_else(String::new, |prefix| format!("{}/", prefix.as_ref()));
        let failure_epoch = Arc::clone(&self.failure_epoch);
        self.store
            .list(prefix.as_ref())
            .map(move |meta| {
                let meta = meta.map_err(|error| {
                    let error = StorageError::ObjectStore(error);
                    if super::is_storage_failure(&error) {
                        failure_epoch.fetch_add(1, Ordering::Release);
                    }
                    error
                })?;
                let key = meta.location.as_ref();
                Ok(StoredObject {
                    path: key.strip_prefix(&strip).unwrap_or(key).to_owned(),
                    modified_at: meta.last_modified.timestamp_millis(),
                })
            })
            .boxed()
    }

    pub(super) async fn rename(&self, from: &str, to: &str) -> Result<(), StorageError> {
        let (source, target) = (self.key(from)?, self.key(to)?);
        self.watched(async {
            self.store
                .rename_if_not_exists(&source, &target)
                .await
                .map_err(|error| convert_new(error, from, to))
        })
        .await
    }
}

/// [`convert`] of the error of a copy from `from` to `to`, which an object at `to` refuses.
fn convert_new(error: object_store::Error, from: &str, to: &str) -> StorageError {
    match error {
        object_store::Error::AlreadyExists { .. } => StorageError::AlreadyExists(to.to_owned()),
        other => convert(other, from),
    }
}
