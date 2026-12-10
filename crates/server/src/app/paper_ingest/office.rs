//! The office documents of the library (`.docx`, `.hwpx`, `.hwp`): known by their bytes,
//! gated where they are Hangul's by the plan's `can_use_hwp_rag`, read under the bounds of
//! [`crate::file_text::extract_office_text`], cut into passages
//! ([`fvoci_model::paper::passages`]) and kept as the pages of their file, where the
//! library's search finds them as it finds a PDF's.
//!
//! Nothing leaves the server: the text is read in this process and analyzed for the
//! database's own search, whatever space the file is in.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use fvoci_model::EntitlementMode;
use fvoci_model::dav::DavNode;
use fvoci_model::dav::library_item::ZoteroItemKey;
use fvoci_model::paper::SkipReason;
use fvoci_model::paper::passages::{PieceKind, split_passages};
use fvoci_store::Tenant;
use fvoci_store::paper::{ClaimedIngestJob, PreparedPage, ReadPieces, prepare_pages_for_storage};

use super::JobResult;
use crate::app::App;
use crate::file_text::{
    OfficeFormat, OfficeSniff, OfficeText, extract_office_text, sniff_office_format,
};

/// How long reading the text of one office document may take before it is given up for
/// good. The parsers run in this process: past this they are told to stop, stop at their
/// next record, and the job goes to the dead letters rather than being tried again.
const OFFICE_TIMEOUT: Duration = Duration::from_secs(20);

/// The passages of an office document read for the library, and whether a bound cut them.
struct Passages {
    pages: Vec<PreparedPage>,
    truncated: bool,
}

/// Reads `raw`, the bytes of `node`, as an office document if its bytes say it is one,
/// and gives back what the job comes to; gives `raw` back untouched for anything else (a
/// PDF, a Zotero archive), which the worker reads as it did.
pub(super) async fn extract_if_office(
    org_app: &App,
    job: &ClaimedIngestJob,
    node: &DavNode,
    raw: Vec<u8>,
) -> Result<JobResult, Vec<u8>> {
    if is_zotero_archive(&node.name) {
        return Err(raw);
    }
    let sniffed = tokio::task::spawn_blocking(move || {
        let sniffed = sniff_office_format(&raw);
        (raw, sniffed)
    })
    .await;
    match sniffed {
        Ok((raw, OfficeSniff::Office(format))) => Ok(extract(org_app, job, raw, format).await),
        Ok((_, OfficeSniff::TooLarge)) => Ok(JobResult::Skip(SkipReason::OverSize)),
        Ok((_, OfficeSniff::Locked)) => Ok(JobResult::Skip(SkipReason::Encrypted)),
        Ok((raw, OfficeSniff::Other)) => Err(raw),
        Err(error) if error.is_panic() => Ok(JobResult::DeadLetter(format!("sniff: {error}"))),
        Err(error) => Ok(JobResult::Retry(format!("sniff task: {error}"))),
    }
}

async fn extract(
    org_app: &App,
    job: &ClaimedIngestJob,
    raw: Vec<u8>,
    format: OfficeFormat,
) -> JobResult {
    if format.is_hangul() {
        match org_app.entitlements().await {
            Ok(plan) if plan.can_use_hwp_rag => {}
            Ok(_) => return JobResult::Skip(SkipReason::PlanLimit),
            Err(error) => return JobResult::Retry(format!("read the plan: {error}")),
        }
    }
    let read = within(OFFICE_TIMEOUT, move |stop| passages_of(&raw, format, stop)).await;
    let passages = match read {
        Ok(Ok(Ok(passages))) => passages,
        Ok(Ok(Err(reason))) => return JobResult::Skip(reason),
        Ok(Err(error)) if error.is_panic() => {
            return JobResult::DeadLetter(format!("office text: {error}"));
        }
        Ok(Err(error)) => return JobResult::Retry(format!("office text task: {error}")),
        Err(TimedOut) => {
            return JobResult::DeadLetter("reading the office document timed out".to_owned());
        }
    };
    let count = u32::try_from(passages.pages.len()).unwrap_or(u32::MAX);
    match org_app
        .store()
        .replace_library_pages(&job.dav_node_id, &job.node_etag, &passages.pages)
        .await
    {
        Ok(true) => JobResult::Read(
            count,
            ReadPieces {
                kind: PieceKind::Passage,
                truncated: passages.truncated,
            },
        ),
        Ok(false) => JobResult::Stale,
        Err(error) => JobResult::Retry(format!("store office passages: {error}")),
    }
}

/// A reading that ran past its time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct TimedOut;

/// Runs `read` on a blocking thread for at most `timeout`. Past it, the flag `read` is
/// handed is set, and the thread, whose readers ask it between records, is waited for:
/// what it holds is let go before the worker takes another job.
async fn within<T: Send + 'static>(
    timeout: Duration,
    read: impl FnOnce(Arc<AtomicBool>) -> T + Send + 'static,
) -> Result<Result<T, tokio::task::JoinError>, TimedOut> {
    let stop = Arc::new(AtomicBool::new(false));
    let told = Arc::clone(&stop);
    let mut work = tokio::task::spawn_blocking(move || read(told));
    if let Ok(done) = tokio::time::timeout(timeout, &mut work).await {
        return Ok(done);
    }
    stop.store(true, Ordering::Relaxed);
    if let Err(error) = work.await {
        tracing::warn!(%error, "an office reading told to stop ended in a fault");
    }
    Err(TimedOut)
}

/// Queues again, the first time the queue is drained with the plans off, the files a plan
/// kept out in every organization. The mode is the configuration's, read at start: a
/// server started with `entitlements = off` after `on` lifts what the plans kept out,
/// which no grant will.
pub(super) async fn requeue_when_unbounded(app: &App) {
    let upkeep = &app.inner.paper_upkeep;
    if app.store().entitlement_mode() != EntitlementMode::Off
        || upkeep.requeued_unbounded.load(Ordering::Acquire)
    {
        return;
    }
    #[expect(
        clippy::disallowed_methods,
        reason = "the files every organization's plan kept out, once the plans are off"
    )]
    let everyone = app.housekeeping();
    match everyone.store().requeue_plan_limited_ingest_jobs().await {
        Ok(count) => {
            upkeep.requeued_unbounded.store(true, Ordering::Release);
            if count > 0 {
                tracing::info!(
                    count,
                    "queued files the plans kept out again: the plans are off"
                );
            }
        }
        Err(error) => tracing::warn!(%error, "queueing files the plans kept out again"),
    }
}

/// Queues again the Hangul documents of the organization `org_id` that its plan kept out
/// of the library, after the plan changed: the worker asks the new plan. A failure is
/// logged and changes nothing else, as the plan is already changed.
pub(crate) async fn requeue_plan_limited(app: &App, org_id: &str) {
    let Ok(tenant) = Tenant::org(org_id) else {
        return;
    };
    match app
        .scoped(tenant)
        .store()
        .requeue_plan_limited_ingest_jobs()
        .await
    {
        Ok(0) => {}
        Ok(count) => tracing::info!(org_id, count, "queued files kept out by the plan again"),
        Err(error) => tracing::warn!(%error, org_id, "queueing files kept out by the plan again"),
    }
}

/// The passages of `raw`, numbered from 1 and analyzed for storage, or why there are none:
/// a file that does not parse is no document of its format, and one of no text (pictures,
/// a scan) is skipped as a scanned PDF is.
fn passages_of(
    raw: &[u8],
    format: OfficeFormat,
    stop: Arc<AtomicBool>,
) -> Result<Passages, SkipReason> {
    let text = match extract_office_text(raw, format, stop) {
        OfficeText::Text(text) => text,
        OfficeText::Locked => return Err(SkipReason::Encrypted),
        OfficeText::TooLarge => return Err(SkipReason::OverSize),
        OfficeText::Unreadable => return Err(SkipReason::UnsupportedFormat),
    };
    let (passages, cut) = split_passages(&text.text);
    if passages.is_empty() {
        return Err(SkipReason::ScannedNoText);
    }
    let numbered: Vec<(u32, String)> = (1_u32..).zip(passages).collect();
    Ok(Passages {
        pages: prepare_pages_for_storage(&numbered),
        truncated: text.truncated || cut,
    })
}

/// Whether `name` is a Zotero attachment archive (`<KEY>.zip`, the extension in any
/// case), which holds a PDF.
fn is_zotero_archive(name: &str) -> bool {
    let path = std::path::Path::new(name);
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("zip"))
        .then(|| path.file_stem().and_then(|stem| stem.to_str()))
        .flatten()
        .is_some_and(|stem| ZoteroItemKey::parse(&stem.to_ascii_uppercase()).is_ok())
}

#[cfg(test)]
mod tests;
