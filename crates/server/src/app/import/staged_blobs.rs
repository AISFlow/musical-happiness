//! Constant-memory streaming of staged external import assets into [`StreamingBlobSink`].
//!
//! Enforces Cloudflare R2's strict `10 MiB` equal non-trailing part invariant, incremental
//! SHA-256 content deduplication, and atomic organization storage reservations without
//! spilling bundle entries to temporary files. Any failure before or during the database
//! commit decrements every committed blob reference, restores `org_storage.used_bytes`,
//! and deletes newly-zeroed objects immediately. A commit whose outcome is unknown leaves
//! them to be judged ([`UnsettledStaged`]).

use std::sync::Mutex;

use fvoci_store::Store;

use crate::app::App;
use crate::app::blob_sink::{BlobCapture, StreamingBlobSink};
use crate::app::files::apply_text_extraction;
use crate::app::loose_objects::{WRITE_SETTLE_MILLIS, Written};
use crate::auth::now_millis;
use crate::error::{AppError, Reason};

use super::bundle_stream::EntryStream;
use super::staged::{FileOrigin, FileSource, PreparedFile};

/// Committed blobs staged for an atomic import; must be settled or given up.
#[must_use = "staged blobs must be settled on commit or given up on failure"]
pub(crate) struct StagedBlobs {
    app: App,
    committed: Vec<(String, i64)>,
    /// The first file the blobs are staged for: whether its row is recorded says
    /// whether the import's transaction committed.
    witness: Option<Witness>,
    settled: bool,
}

/// A file of an import by what identifies its row: its board and stored name, which
/// never change, and its identifier.
struct Witness {
    file_id: String,
    container_id: String,
    name: String,
}

impl StagedBlobs {
    /// Streams every `PreparedFile` from `origin` directly into [`StreamingBlobSink`],
    /// updating each record's `path`, `size`, `blob_id`, and extracted search text.
    /// Gives up every previously committed blob on the first error. No parse deadline
    /// runs here: the time it takes is the storage's, bounded by the archive's byte,
    /// ratio and entry limits.
    pub(crate) async fn stream_files(
        app: &App,
        origin: FileOrigin<'_>,
        files: &mut [PreparedFile],
        max_file_bytes: u64,
    ) -> Result<Self, AppError> {
        let mut staged = Self {
            app: app.clone(),
            committed: Vec::with_capacity(files.len()),
            witness: None,
            settled: false,
        };
        for prepared in files {
            if let Err(error) =
                stream_one_file(app, origin, prepared, max_file_bytes, &mut staged).await
            {
                staged.give_up().await;
                return Err(error);
            }
        }
        Ok(staged)
    }

    /// Marks the staged blobs as owned by the committed `files` rows.
    pub(crate) fn settle(mut self) {
        self.settled = true;
    }

    /// Releases every staged blob reference when `written` is [`Written::Settled`]. When
    /// [`Written::Unsettled`] the import's rows may have been committed: the blobs are
    /// kept while that is judged ([`UnsettledStaged`]), and released only if its first
    /// file is not recorded by the end of the settle window.
    pub(crate) async fn give_up_with(mut self, written: Written) {
        let Written::Unsettled = written else {
            return self.give_up().await;
        };
        self.settled = true;
        let committed = std::mem::take(&mut self.committed);
        let Some(witness) = self.witness.take().filter(|_| !committed.is_empty()) else {
            return;
        };
        let unsettled = Unsettled {
            store: self.app.store().clone(),
            committed,
            witness,
            due: now_millis().saturating_add(WRITE_SETTLE_MILLIS),
        };
        if !matches!(unsettled.seen().await, Seen::Recorded) {
            tracing::warn!("keeping staged import blobs until their commit is judged");
            self.app
                .upload_concurrency()
                .unsettled_staged()
                .keep(unsettled);
        }
    }

    /// Releases every staged blob reference, restores `org_storage.used_bytes`, and removes
    /// any newly-zeroed objects from storage.
    pub(crate) async fn give_up(mut self) {
        if self.settled {
            return;
        }
        self.settled = true;
        let committed = std::mem::take(&mut self.committed);
        release_blobs(&self.app, self.app.store(), &committed).await;
    }
}

impl Drop for StagedBlobs {
    fn drop(&mut self) {
        if self.settled || self.committed.is_empty() {
            return;
        }
        self.settled = true;
        let app = self.app.clone();
        let committed = std::mem::take(&mut self.committed);
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(async move {
                release_blobs(&app, app.store(), &committed).await;
            });
        }
    }
}

/// The bytes of `source`, read from `origin` as a stream of at most `limit` bytes.
fn open_source(
    origin: FileOrigin<'_>,
    source: &FileSource,
    limit: u64,
) -> Result<EntryStream, AppError> {
    match (origin, source) {
        (FileOrigin::Bundle(bundle), FileSource::Entry(entry)) => {
            Ok(bundle.stream_entry(entry, limit))
        }
        (FileOrigin::Upload(path), FileSource::Base64(span)) => Ok(span.stream(path, limit)),
        _ => Err(AppError::internal(
            "a staged import file is not where the import's files are read from",
        )),
    }
}

async fn stream_one_file(
    app: &App,
    origin: FileOrigin<'_>,
    prepared: &mut PreparedFile,
    max_file_bytes: u64,
    staged: &mut StagedBlobs,
) -> Result<(), AppError> {
    let declared = prepared.source.unpacked_bytes();
    if declared > max_file_bytes {
        return Err(AppError::too_large(
            format_args!("staged file exceeds {max_file_bytes} bytes"),
            max_file_bytes,
        )
        .with_reason(Reason::ArchiveEntryTooLarge));
    }
    let mut entry = open_source(origin, &prepared.source, max_file_bytes)?;
    let mut sink =
        StreamingBlobSink::begin(app.clone(), Some(declared), BlobCapture::Enabled).await?;
    while let Some(chunk) = entry.next().await {
        // A failed write aborts the sink; the decompressor stops at its next chunk.
        sink.write(&chunk).await?;
    }
    // The channel closed: only a decompressor that read the whole entry makes it a blob.
    if let Err(error) = entry.finish().await {
        sink.abort().await;
        return Err(error);
    }
    let outcome = sink.finish_staged().await?;
    prepared.record.path = outcome.blob.path();
    prepared.record.size = outcome.blob.size;
    prepared.record.blob_id = Some(outcome.blob.blob_id.clone());
    apply_text_extraction(&mut prepared.record, outcome.extraction);
    let record = &prepared.record;
    staged.witness.get_or_insert_with(|| Witness {
        file_id: record.id.clone(),
        container_id: record.container_id.clone(),
        name: record.name.clone(),
    });
    staged
        .committed
        .push((outcome.blob.blob_id, outcome.blob.size));
    Ok(())
}

/// Gives the references of `committed` back through `store`, which staged them, and
/// removes through `app` the objects no reference holds any more.
async fn release_blobs(app: &App, store: &Store, committed: &[(String, i64)]) {
    if committed.is_empty() {
        return;
    }
    match store.release_staged_blobs(committed).await {
        Ok(zeroed_paths) => {
            for path in zeroed_paths {
                if !app.remove_doomed_now(&path).await {
                    // Still doomed: the housekeeping removes it later.
                    tracing::debug!("a released staged import blob was not removed yet");
                }
            }
        }
        Err(error) => {
            tracing::warn!(%error, count = committed.len(), "failed to release staged import blobs");
        }
    }
}

/// The staged blobs of this process's imports whose `COMMIT` has an unknown outcome,
/// until each is judged.
///
/// The store ends a transaction left idle for a minute, so within the settle window
/// ([`WRITE_SETTLE_MILLIS`]) the import's rows are either recorded or never will be.
/// Whether its first file's row is there is asked at once and at each run of the sweep
/// ([`App::remove_doomed_objects`]): once it is seen the rows hold the blobs, and if it
/// is still missing when the window ends the references are given back. A read that
/// fails decides nothing. What a process held when it stopped stays held: the store
/// keeps no record of it.
#[derive(Default)]
pub(crate) struct UnsettledStaged(Mutex<Vec<Unsettled>>);

impl std::fmt::Debug for UnsettledStaged {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let imports = self.0.lock().map_or(0, |held| held.len());
        f.debug_struct("UnsettledStaged")
            .field("imports", &imports)
            .finish()
    }
}

/// The staged blobs of one import whose commit is not known.
struct Unsettled {
    store: Store,
    committed: Vec<(String, i64)>,
    witness: Witness,
    /// When the settle window ends, in milliseconds.
    due: i64,
}

/// Whether the witness of an import is recorded.
enum Seen {
    Recorded,
    Missing,
    Unread,
}

impl Unsettled {
    async fn seen(&self) -> Seen {
        let Witness {
            file_id,
            container_id,
            name,
        } = &self.witness;
        match self.store.get_file_record(container_id, name).await {
            Ok(record) if record.id == *file_id => Seen::Recorded,
            Ok(_) => Seen::Missing,
            Err(error) if error.is_not_found() => Seen::Missing,
            Err(error) => {
                tracing::warn!(%error, "whether an import's commit went through could not be read");
                Seen::Unread
            }
        }
    }
}

impl UnsettledStaged {
    fn keep(&self, unsettled: Unsettled) {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(unsettled);
    }

    /// Judges every import kept at `now`: drops those whose rows are recorded, gives
    /// back the references of those still missing past their window, and keeps the rest.
    pub(crate) async fn judge(&self, app: &App, now: i64) {
        let pending = std::mem::take(
            &mut *self
                .0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        );
        for unsettled in pending {
            match unsettled.seen().await {
                Seen::Recorded => {}
                Seen::Missing if now >= unsettled.due => {
                    release_blobs(app, &unsettled.store, &unsettled.committed).await;
                }
                Seen::Missing | Seen::Unread => self.keep(unsettled),
            }
        }
    }
}
