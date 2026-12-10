//! Durable PostgreSQL background worker draining `library_ingest_jobs` (`FOR UPDATE SKIP
//! LOCKED`) and reindexing stale `analyzer_version` pages.

use std::time::Duration;

use futures_util::StreamExt as _;
use futures_util::stream::FuturesUnordered;
use fvoci_model::BlobKey;
use fvoci_model::dav::library_item::{
    LibraryVisibility, UpsertLibraryItem, ZoteroItemKey, ZoteroLibraryId,
};
use fvoci_model::dav::{DavNode, DavRootKind};
use fvoci_model::paper::passages::PieceKind;
use fvoci_model::paper::{SkipReason, is_os_junk_filename};
use fvoci_pdf_text::ExtractError;
use fvoci_store::Tenant;
use fvoci_store::paper::{
    ClaimedIngestJob, IngestFailure, IngestJobKind, ReadPieces, prepare_pages_for_storage,
};
use tokio_util::sync::CancellationToken;

use super::App;
use super::paper_zotero::{
    MAX_ZOTERO_PROP_BYTES, ZoteroZipError, extract_pdf_from_zotero_zip, parse_zotero_prop,
};
use crate::auth::now_millis;
use crate::error::AppError;

mod office;
mod upkeep;

pub(crate) use office::requeue_plan_limited;
pub(crate) use upkeep::{Upkeep, start_upkeep};

/// Jobs claimed per batch (matches `fvoci_pdf_text::Limits::concurrent_children = 2` so no
/// leased job sits idle waiting for an extraction slot).
const CLAIM_BATCH: i64 = 2;

/// Maximum batches drained in one upkeep sweep (`CLAIM_BATCH * MAX_BATCHES_PER_SWEEP = 8`).
const MAX_BATCHES_PER_SWEEP: usize = 4;

/// Lease duration while extracting a single PDF or Zotero archive (3 minutes, > 2x `wall_time`).
const LEASE_MILLIS: i64 = 180_000;

/// Per-archive timeout when unpacking a Zotero `.zip`.
const ZOTERO_ZIP_TIMEOUT: Duration = Duration::from_secs(10);

/// Base retry delay for transient failures (30 seconds, exponential up to 1 hour).
const FIRST_RETRY_MILLIS: i64 = 30_000;
const MAX_RETRY_MILLIS: i64 = 60 * 60 * 1000;

/// Readies the papers at start: warms the analyzer's dictionary on a blocking thread, and
/// says so if the owner of the search helpers is one the row-level security policies hold.
pub(crate) async fn ready(app: &App) {
    let _ = tokio::task::spawn_blocking(fvoci_analyzer::load).await;
    match app.store().paper_search_owner_under_the_wall().await {
        Ok(None) => {}
        Ok(Some(owner)) => tracing::warn!(
            owner,
            "the owner of the paper search functions is not a superuser and has no \
             BYPASSRLS, so the row-level security policies hold them and their indexes go \
             unused: every search reads all the pages of its organization. Searches stay \
             right; give the role that owns the tables BYPASSRLS for them to be fast"
        ),
        Err(error) => tracing::warn!(%error, "reading the owner of the paper search functions"),
    }
}

impl App {
    /// Sandboxed child-process PDF text extractor (`fvoci-pdf-text`).
    pub fn pdf_extractor(&self) -> &fvoci_pdf_text::Extractor {
        &self.inner.pdf_extractor
    }
}

/// Drains due `library_ingest_jobs` once (also called directly by integration tests).
///
/// # Errors
///
/// Returns an error if claiming jobs fails.
pub async fn tend(app: &App, stop: &CancellationToken) -> Result<usize, AppError> {
    let Ok(_turn) = app.inner.paper_upkeep.turn.try_lock() else {
        return Ok(0);
    };
    office::requeue_when_unbounded(app).await;
    #[expect(
        clippy::disallowed_methods,
        reason = "cross-org background job queue drain"
    )]
    let everyone = app.housekeeping();

    let mut total = 0_usize;
    for _ in 0..MAX_BATCHES_PER_SWEEP {
        if stop.is_cancelled() {
            break;
        }
        let now = now_millis();
        let jobs = everyone
            .store()
            .claim_library_ingest_jobs(now, now.saturating_add(LEASE_MILLIS), CLAIM_BATCH)
            .await?;
        let batch_len = jobs.len();
        if batch_len == 0 {
            break;
        }
        total += batch_len;
        let mut in_flight = FuturesUnordered::new();
        for job in jobs {
            in_flight.push(process_job(app.clone(), job, stop.clone()));
        }
        while in_flight.next().await.is_some() {}
        if i64::try_from(batch_len).unwrap_or(i64::MAX) < CLAIM_BATCH {
            break;
        }
    }
    Ok(total)
}

async fn process_job(app: App, job: ClaimedIngestJob, stop: CancellationToken) {
    if stop.is_cancelled() {
        return;
    }
    let Ok(tenant) = Tenant::org(&job.org_id) else {
        return;
    };
    let org_app = app.scoped(tenant);
    let outcome = match job.job_kind {
        IngestJobKind::Extract => run_extract_job(&org_app, &job).await,
        IngestJobKind::Reindex => run_reindex_job(&org_app, &job).await,
    };
    let store = org_app.store();
    let settled = match outcome {
        JobResult::Done(page_count) => {
            // A PDF's pages, read now; a reindex keeps what its file's reading said.
            let read = (job.job_kind == IngestJobKind::Extract).then_some(ReadPieces {
                kind: PieceKind::Page,
                truncated: false,
            });
            store
                .complete_library_ingest_job(&job, page_count, read)
                .await
        }
        JobResult::Read(count, read) => {
            store
                .complete_library_ingest_job(&job, count, Some(read))
                .await
        }
        JobResult::Skip(reason) => store.skip_library_ingest_job(&job, reason).await,
        JobResult::DeadLetter(reason) => {
            let at = IngestFailure::DeadLetter(now_millis());
            store.fail_library_ingest_job(&job, at, &reason).await
        }
        JobResult::Retry(reason) => {
            let at = IngestFailure::RetryAt(retry_backoff_millis(now_millis(), job.attempts));
            store.fail_library_ingest_job(&job, at, &reason).await
        }
        JobResult::Stale => {
            requeue_moved_on(&org_app, &job).await;
            Ok(true)
        }
    };
    if let Err(error) = settled {
        tracing::warn!(%error, job_id = %job.id, "settling a paper job failed");
    }
}

/// Queues `job` again for its file as the file is now, if the file moved on from the etag
/// the job was for: a `PROPPATCH` gives the file a new etag without a new body, and the
/// Windows WebDAV client sends one after every `PUT`. The job would otherwise stay
/// `running` until its lease ran out, and go to the dead letters.
async fn requeue_moved_on(org_app: &App, job: &ClaimedIngestJob) {
    let Ok(Some(node)) = org_app.store().get_dav_node(&job.dav_node_id).await else {
        return;
    };
    if node.etag != job.node_etag {
        let store = org_app.store();
        let queued = store.enqueue_library_ingest_job(&node.id, &node.etag, job.job_kind);
        if let Err(error) = queued.await {
            tracing::warn!(%error, dav_node_id = %node.id, "requeueing a paper job failed");
        }
    }
}

enum JobResult {
    Done(u32),
    /// An office document read into this many passages.
    Read(u32, ReadPieces),
    Skip(SkipReason),
    DeadLetter(String),
    Retry(String),
    Stale,
}

async fn run_reindex_job(org_app: &App, job: &ClaimedIngestJob) -> JobResult {
    let node = match org_app.store().get_dav_node(&job.dav_node_id).await {
        Ok(Some(node)) => node,
        Ok(None) => return JobResult::Stale,
        Err(err) => return JobResult::Retry(format!("read the file: {err}")),
    };
    if node.etag != job.node_etag || node.is_metadata_hidden || is_os_junk_filename(&node.name) {
        return JobResult::Stale;
    }
    let stored = match org_app
        .store()
        .load_stored_pages_for_reindex(&job.dav_node_id)
        .await
    {
        Ok(pages) => pages,
        Err(err) => return JobResult::Retry(format!("load pages for reindex: {err}")),
    };
    let prepared =
        match tokio::task::spawn_blocking(move || prepare_pages_for_storage(&stored)).await {
            Ok(pages) => pages,
            Err(err) => return JobResult::Retry(format!("analyze task: {err}")),
        };
    let count = u32::try_from(prepared.len()).unwrap_or(u32::MAX);
    match org_app
        .store()
        .replace_library_pages(&job.dav_node_id, &job.node_etag, &prepared)
        .await
    {
        Ok(true) => JobResult::Done(count),
        Ok(false) => JobResult::Stale,
        Err(err) => JobResult::Retry(format!("store reindexed pages: {err}")),
    }
}

async fn run_extract_job(org_app: &App, job: &ClaimedIngestJob) -> JobResult {
    let node = match org_app.store().get_dav_node(&job.dav_node_id).await {
        Ok(Some(node)) => node,
        Ok(None) => return JobResult::Stale,
        Err(err) => return JobResult::Retry(format!("read the file: {err}")),
    };
    if node.etag != job.node_etag {
        return JobResult::Stale;
    }
    if node.is_metadata_hidden || is_os_junk_filename(&node.name) {
        return JobResult::Skip(SkipReason::OsJunk);
    }
    if node.size == 0 {
        return JobResult::Skip(SkipReason::EmptyFile);
    }
    let max_input = fvoci_pdf_text::Limits::default().input_bytes.get();
    if u64::try_from(node.size).unwrap_or(u64::MAX) > max_input {
        return JobResult::Skip(SkipReason::OverSize);
    }
    let Some(blob_id) = node.blob_id.as_deref() else {
        return JobResult::Skip(SkipReason::EmptyFile);
    };
    let raw = match read_blob_bounded(org_app, blob_id, node.size, max_input).await {
        Ok(bytes) => bytes,
        Err(ReadBlobErr::OverSize) => return JobResult::Skip(SkipReason::OverSize),
        Err(ReadBlobErr::NotFound) => return JobResult::Stale,
        Err(ReadBlobErr::Io(msg)) => return JobResult::Retry(msg),
    };
    let raw = match office::extract_if_office(org_app, job, &node, raw).await {
        Ok(result) => return result,
        Err(raw) => raw,
    };

    let (pdf_bytes, zotero_item_hint) = match resolve_pdf_payload(org_app, &node, raw).await {
        Ok(pair) => pair,
        Err(res) => return res,
    };

    let extraction = match org_app.pdf_extractor().extract(pdf_bytes).await {
        Ok(ex) => ex,
        Err(ExtractError::Encrypted) => return JobResult::Skip(SkipReason::Encrypted),
        Err(ExtractError::NoTextLayer) => return JobResult::Skip(SkipReason::ScannedNoText),
        Err(ExtractError::TooLarge { .. }) => return JobResult::Skip(SkipReason::OverSize),
        Err(ExtractError::Malformed(_)) => return JobResult::Skip(SkipReason::NotAPdf),
        Err(
            err @ (ExtractError::TimedOut(_) | ExtractError::Killed(_) | ExtractError::Protocol(_)),
        ) => return JobResult::DeadLetter(err.to_string()),
        Err(err) => return JobResult::Retry(err.to_string()),
    };

    let raw_pages: Vec<(u32, String)> = extraction
        .into_pages()
        .into_iter()
        .map(|p| (p.number().get(), p.into_text()))
        .collect();
    let prepared =
        match tokio::task::spawn_blocking(move || prepare_pages_for_storage(&raw_pages)).await {
            Ok(pages) => pages,
            Err(err) => return JobResult::Retry(format!("analyze pages: {err}")),
        };
    let count = u32::try_from(prepared.len()).unwrap_or(u32::MAX);
    match org_app
        .store()
        .replace_library_pages(&job.dav_node_id, &job.node_etag, &prepared)
        .await
    {
        Ok(true) => {}
        Ok(false) => return JobResult::Stale,
        Err(err) => return JobResult::Retry(format!("replace_library_pages: {err}")),
    }

    if let Some((item_key, fallback_title)) = zotero_item_hint {
        upsert_zotero_item_fallback(org_app, &node, &item_key, &fallback_title).await;
    }
    JobResult::Done(count)
}

async fn resolve_pdf_payload(
    org_app: &App,
    node: &DavNode,
    raw: Vec<u8>,
) -> Result<(Vec<u8>, Option<(ZoteroItemKey, String)>), JobResult> {
    if let Some(stem) = node
        .name
        .strip_suffix(".zip")
        .or_else(|| node.name.strip_suffix(".ZIP"))
        && let Ok(key) = ZoteroItemKey::parse(&stem.to_ascii_uppercase())
    {
        // Best-effort O(1) lookup of sibling `<KEY>.prop` XML via `quick-xml` (bounded).
        if let Some(prop) = load_sibling_zotero_prop(org_app, node, key.as_str()).await {
            tracing::debug!(
                dav_node_id = %node.id,
                item_key = %key.as_str(),
                mtime_ms = ?prop.mtime_ms,
                hash = ?prop.hash,
                "parsed Zotero .prop sidecar"
            );
        }
        let unpacked = tokio::time::timeout(
            ZOTERO_ZIP_TIMEOUT,
            tokio::task::spawn_blocking(move || extract_pdf_from_zotero_zip(&raw)),
        )
        .await;
        return match unpacked {
            Ok(Ok(Ok(pdf))) => Ok((pdf.bytes, Some((key, pdf.filename)))),
            // A snapshot of a web page (many files, no PDF) is an attachment of its own.
            Ok(Ok(Err(ZoteroZipError::NoPdfFound | ZoteroZipError::TooManyEntries { .. }))) => {
                Err(JobResult::Skip(SkipReason::UnsupportedFormat))
            }
            Ok(Ok(Err(err))) => Err(JobResult::DeadLetter(err.to_string())),
            Ok(Err(err)) => Err(JobResult::Retry(format!("zotero zip join: {err}"))),
            Err(_) => Err(JobResult::DeadLetter(
                "zotero zip extraction timed out".to_owned(),
            )),
        };
    }
    if !crate::file_text::is_pdf_prefix(&raw) {
        let named_pdf = std::path::Path::new(&node.name)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("pdf"));
        let reason = if named_pdf {
            SkipReason::NotAPdf
        } else {
            SkipReason::UnsupportedFormat
        };
        return Err(JobResult::Skip(reason));
    }
    Ok((raw, None))
}

async fn load_sibling_zotero_prop(
    org_app: &App,
    node: &DavNode,
    item_key: &str,
) -> Option<super::paper_zotero::ZoteroProp> {
    let parent_id = node.parent_id.as_deref()?;
    let prop_name = format!("{item_key}.prop");
    let prop_node = org_app
        .store()
        .resolve_dav_path(parent_id, &[&prop_name])
        .await
        .ok()?
        .target?;
    let blob_id = prop_node.blob_id.as_deref()?;
    let max = u64::try_from(MAX_ZOTERO_PROP_BYTES).unwrap_or(65_536);
    let bytes = read_blob_bounded(org_app, blob_id, prop_node.size, max)
        .await
        .ok()?;
    parse_zotero_prop(&bytes)
}

async fn upsert_zotero_item_fallback(
    org_app: &App,
    node: &DavNode,
    item_key: &ZoteroItemKey,
    filename: &str,
) {
    let Some(owner_id) = node.owner_id.as_deref().or(node.created_by.as_deref()) else {
        return;
    };
    let node_visibility = match (node.root_kind, node.workspace_id.as_deref()) {
        (DavRootKind::Workspace, Some(ws)) => LibraryVisibility::Workspace(ws.to_owned()),
        _ => LibraryVisibility::Owner,
    };
    let existing = match org_app
        .store()
        .find_owner_library_item_by_key(owner_id, item_key)
        .await
    {
        Ok(found) => found,
        Err(error) => {
            tracing::warn!(%error, item_key = %item_key.as_str(), "lookup zotero item failed");
            return;
        }
    };
    let title_fallback = filename
        .strip_suffix(".pdf")
        .or_else(|| filename.strip_suffix(".PDF"))
        .unwrap_or(filename)
        .to_owned();
    let upsert = match existing {
        Some(prev) => {
            let dav_node_id = if prev.visibility == node_visibility {
                Some(node.id.clone())
            } else {
                prev.dav_node_id
            };
            UpsertLibraryItem {
                owner_id: prev.owner_id,
                library_id: prev.library_id,
                item_key: prev.item_key,
                visibility: prev.visibility,
                title: prev.title.or(Some(title_fallback)),
                authors: prev.authors,
                year: prev.year,
                doi: prev.doi,
                venue: prev.venue,
                citekey: prev.citekey,
                dav_node_id,
            }
        }
        None => UpsertLibraryItem {
            owner_id: owner_id.to_owned(),
            library_id: ZoteroLibraryId::User(1),
            item_key: item_key.clone(),
            visibility: node_visibility,
            title: Some(title_fallback),
            authors: None,
            year: None,
            doi: None,
            venue: None,
            citekey: None,
            dav_node_id: Some(node.id.clone()),
        },
    };
    if let Err(error) = org_app.store().upsert_library_item(&upsert).await {
        tracing::warn!(
            %error,
            dav_node_id = %node.id,
            item_key = %item_key.as_str(),
            "zotero fallback library_item upsert failed"
        );
    }
}

enum ReadBlobErr {
    OverSize,
    NotFound,
    Io(String),
}

async fn read_blob_bounded(
    org_app: &App,
    blob_id: &str,
    size: i64,
    max_bytes: u64,
) -> Result<Vec<u8>, ReadBlobErr> {
    let path = BlobKey::for_id(blob_id);
    let mut stream = match org_app.files().read_sized(&path, size).await {
        Ok(s) => s,
        Err(crate::storage::StorageError::NotFound(_)) => return Err(ReadBlobErr::NotFound),
        Err(err) => return Err(ReadBlobErr::Io(err.to_string())),
    };
    let cap = usize::try_from(size.max(0)).unwrap_or(0).min(1024 * 1024);
    let mut buf = Vec::with_capacity(cap);
    while let Some(chunk) = stream.next().await {
        let bytes = chunk.map_err(|e| ReadBlobErr::Io(e.to_string()))?;
        let next = u64::try_from(buf.len().saturating_add(bytes.len())).unwrap_or(u64::MAX);
        if next > max_bytes {
            return Err(ReadBlobErr::OverSize);
        }
        buf.extend_from_slice(&bytes);
    }
    Ok(buf)
}

fn retry_backoff_millis(now: i64, attempts: i32) -> i64 {
    let exp = u32::try_from(attempts.saturating_sub(1).clamp(0, 10)).unwrap_or(10);
    let base = FIRST_RETRY_MILLIS
        .saturating_mul(1_i64 << exp)
        .min(MAX_RETRY_MILLIS);
    let mut rand_bytes = [0_u8; 4];
    let jitter = if getrandom::fill(&mut rand_bytes).is_ok() {
        i64::from(u32::from_le_bytes(rand_bytes))
    } else {
        0
    };
    let cut = (base / 5).saturating_mul(jitter) / i64::from(u32::MAX);
    now.saturating_add(base - cut)
}
