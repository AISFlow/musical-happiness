//! Constant-memory streaming of staged external import assets into [`StreamingBlobSink`].
//!
//! Enforces Cloudflare R2's strict `10 MiB` equal non-trailing part invariant, incremental
//! SHA-256 content deduplication, and atomic organization storage reservations without
//! spilling bundle entries to temporary files. Any failure before or during the database
//! commit decrements every committed blob reference, restores `org_storage.used_bytes`,
//! and deletes newly-zeroed objects immediately.

use crate::app::App;
use crate::app::blob_sink::{BlobCapture, StreamingBlobSink};
use crate::app::files::apply_text_extraction;
use crate::error::{AppError, Reason};

use super::bundle_stream::EntryStream;
use super::staged::{FileOrigin, FileSource, PreparedFile};

/// Committed blobs staged for an atomic import; must be settled or given up.
#[must_use = "staged blobs must be settled on commit or given up on failure"]
pub(crate) struct StagedBlobs {
    app: App,
    committed: Vec<(String, i64)>,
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
            committed: Vec::with_capacity(files.len()),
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

    /// Releases every staged blob reference when `written` is [`Written::Settled`]; when
    /// [`Written::Unsettled`], keeps them untouched because the database may have committed
    /// the rows that refer to them.
    pub(crate) async fn give_up_with(self, written: crate::app::loose_objects::Written) {
        match written {
            crate::app::loose_objects::Written::Unsettled => {
                tracing::warn!(
                    count = self.committed.len(),
                    "keeping staged import blobs after an unknown commit outcome"
                );
                self.settle();
            }
            crate::app::loose_objects::Written::Settled => self.give_up().await,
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
        release_blobs(&self.app, &committed).await;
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
                release_blobs(&app, &committed).await;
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
    staged
        .committed
        .push((outcome.blob.blob_id, outcome.blob.size));
    Ok(())
}

async fn release_blobs(app: &App, committed: &[(String, i64)]) {
    if committed.is_empty() {
        return;
    }
    match app.store().release_staged_blobs(committed).await {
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
