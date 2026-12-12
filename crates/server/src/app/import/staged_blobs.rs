//! Constant-memory streaming of staged external import assets into [`StreamingBlobSink`].
//!
//! Enforces Cloudflare R2's strict `10 MiB` equal non-trailing part invariant, incremental
//! SHA-256 content deduplication, and atomic organization storage reservations without
//! spilling bundle entries to temporary files. Each committed reference is listed under
//! its file (`fvoci_store::Store::release_staged_blobs`): the import's transaction takes
//! the listings as it records the files, and the import keeps them listed until then, for
//! as long as it goes on (`StagedBlobs::keep_listed`). Any failure before or during that transaction
//! gives back what is still listed, restores `org_storage.used_bytes`, and deletes
//! newly-zeroed objects immediately. A commit whose outcome is unknown leaves the
//! listings to the housekeeping, which gives back those still there once their time
//! has passed (`App::remove_doomed_objects`), also after a restart.

use crate::app::App;
use crate::app::blob_sink::{BlobCapture, StreamingBlobSink};
use crate::app::files::apply_text_extraction;
use crate::app::loose_objects::{WRITING_GRACE_MILLIS, Written};
use crate::error::{AppError, Reason};

use super::bundle_stream::EntryStream;
use super::staged::{FileOrigin, FileSource, PreparedFile};

/// Committed blobs staged for an atomic import; must be settled or given up.
#[must_use = "staged blobs must be settled on commit or given up on failure"]
pub(crate) struct StagedBlobs {
    app: App,
    /// The files whose blobs were committed, or may have been: what of their listings is
    /// still there is given back.
    staged: Vec<String>,
    /// How many of `staged`, from the first, are listed, and when the first of their
    /// listings lapses.
    listed: (usize, i64),
    settled: bool,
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
            staged: Vec::with_capacity(files.len()),
            listed: (0, i64::MAX),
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
        // The import's transaction comes next: it finds them listed for a while yet.
        if let Err(error) = staged.keep_listed().await {
            staged.give_up().await;
            return Err(error);
        }
        Ok(staged)
    }

    /// Lists for [`WRITING_GRACE_MILLIS`] from now the references listed so far, once
    /// less than half that time is left before the first of them lapses: an import that
    /// goes on, file by file and chunk by chunk, never leaves one to the housekeeping,
    /// however long it takes. One the housekeeping gave back already, while the import
    /// stood still for longer, fails it: its transaction would not find the listing.
    async fn keep_listed(&mut self) -> Result<(), AppError> {
        let (listed, lapses_at) = self.listed;
        let now = self.app.store().now_millis();
        if listed == 0 || now < lapses_at.saturating_sub(WRITING_GRACE_MILLIS / 2) {
            return Ok(());
        }
        let release_after = now.saturating_add(WRITING_GRACE_MILLIS);
        let files = &self.staged[..listed];
        let kept = self
            .app
            .store()
            .keep_staged_blobs(files, release_after)
            .await?;
        if kept < listed {
            return Err(AppError::internal(format_args!(
                "{} staged import files were given back before the import recorded them",
                listed - kept
            )));
        }
        self.listed = (listed, release_after);
        Ok(())
    }

    /// Notes that the last of the files staged is listed until `release_after`.
    fn note_listed(&mut self, release_after: i64) {
        let (_, lapses_at) = self.listed;
        self.listed = (self.staged.len(), lapses_at.min(release_after));
    }

    /// Marks the staged blobs as owned by the committed `files` rows.
    pub(crate) fn settle(mut self) {
        self.settled = true;
    }

    /// Releases what is still listed of the staged blob references when `written` is
    /// [`Written::Settled`]. When [`Written::Unsettled`] the import's transaction may have
    /// committed, and may still be taking the listings: what it left listed is given
    /// back by the housekeeping once its time has passed.
    pub(crate) async fn give_up_with(mut self, written: Written) {
        let Written::Unsettled = written else {
            return self.give_up().await;
        };
        self.settled = true;
        if !self.staged.is_empty() {
            tracing::warn!("leaving staged import blobs to the housekeeping");
        }
    }

    /// Releases every staged blob reference, restores `org_storage.used_bytes`, and removes
    /// any newly-zeroed objects from storage.
    pub(crate) async fn give_up(mut self) {
        if self.settled {
            return;
        }
        self.settled = true;
        let staged = std::mem::take(&mut self.staged);
        release_blobs(&self.app, &staged).await;
    }
}

impl Drop for StagedBlobs {
    fn drop(&mut self) {
        if self.settled || self.staged.is_empty() {
            return;
        }
        self.settled = true;
        let app = self.app.clone();
        let staged = std::mem::take(&mut self.staged);
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(async move {
                release_blobs(&app, &staged).await;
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
    // Listed before the commit: one whose outcome is not known may have listed it.
    staged.staged.push(prepared.record.id.clone());
    while let Some(chunk) = entry.next().await {
        // A failed write aborts the sink; the decompressor stops at its next chunk.
        sink.write(&chunk).await?;
        if let Err(error) = staged.keep_listed().await {
            sink.abort().await;
            return Err(error);
        }
    }
    // The channel closed: only a decompressor that read the whole entry makes it a blob.
    if let Err(error) = entry.finish().await {
        sink.abort().await;
        return Err(error);
    }
    let release_after = app
        .store()
        .now_millis()
        .saturating_add(WRITING_GRACE_MILLIS);
    let outcome = sink
        .finish_staged(&prepared.record.id, release_after)
        .await?;
    staged.note_listed(release_after);
    prepared.record.path = outcome.blob.path();
    prepared.record.size = outcome.blob.size;
    prepared.record.blob_id = Some(outcome.blob.blob_id.clone());
    apply_text_extraction(&mut prepared.record, outcome.extraction);
    Ok(())
}

/// Gives back what is still listed of the references staged for the files `staged`,
/// and removes the objects no reference holds any more.
async fn release_blobs(app: &App, staged: &[String]) {
    if staged.is_empty() {
        return;
    }
    match app.store().release_staged_blobs(staged).await {
        Ok(zeroed_paths) => {
            for path in zeroed_paths {
                if !app.remove_doomed_now(&path).await {
                    // Still doomed: the housekeeping removes it later.
                    tracing::debug!("a released staged import blob was not removed yet");
                }
            }
        }
        Err(error) => {
            // Still listed: the housekeeping gives them back once their time has passed.
            tracing::warn!(%error, count = staged.len(), "failed to release staged import blobs");
        }
    }
}
