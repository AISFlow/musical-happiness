//! The office documents of the library (`.docx`, `.hwpx`, `.hwp`): known by their bytes,
//! gated where they are Hangul's by the plan's `can_use_hwp_rag`, read under the bounds of
//! [`crate::file_text::extract_office_text`], cut into passages
//! ([`fvoci_model::paper::passages`]) and kept as the pages of their file, where the
//! library's search finds them as it finds a PDF's.
//!
//! Nothing leaves the server: the text is read in this process and analyzed for the
//! database's own search, whatever space the file is in.

use std::time::Duration;

use fvoci_model::dav::DavNode;
use fvoci_model::dav::library_item::ZoteroItemKey;
use fvoci_model::paper::SkipReason;
use fvoci_model::paper::passages::split_passages;
use fvoci_store::Tenant;
use fvoci_store::paper::{ClaimedIngestJob, PreparedPage, prepare_pages_for_storage};

use super::JobResult;
use crate::app::App;
use crate::file_text::{OfficeFormat, OfficeText, extract_office_text, sniff_office_format};

/// How long reading the text of one office document may take before it is given up for
/// good. The parsers run in this process and are bounded by bytes, not by time: a thread
/// past this runs on to the end of its bounds, and its job goes to the dead letters
/// rather than being tried again.
const OFFICE_TIMEOUT: Duration = Duration::from_secs(20);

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
        let format = sniff_office_format(&raw);
        (raw, format)
    })
    .await;
    match sniffed {
        Ok((raw, Some(format))) => Ok(extract(org_app, job, raw, format).await),
        Ok((raw, None)) => Err(raw),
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
    let work = tokio::task::spawn_blocking(move || passages_of(&raw, format));
    let prepared = match tokio::time::timeout(OFFICE_TIMEOUT, work).await {
        Ok(Ok(Ok(pages))) => pages,
        Ok(Ok(Err(reason))) => return JobResult::Skip(reason),
        Ok(Err(error)) if error.is_panic() => {
            return JobResult::DeadLetter(format!("office text: {error}"));
        }
        Ok(Err(error)) => return JobResult::Retry(format!("office text task: {error}")),
        Err(_) => {
            return JobResult::DeadLetter("reading the office document timed out".to_owned());
        }
    };
    let count = u32::try_from(prepared.len()).unwrap_or(u32::MAX);
    match org_app
        .store()
        .replace_library_pages(&job.dav_node_id, &job.node_etag, &prepared)
        .await
    {
        Ok(true) => JobResult::Done(count),
        Ok(false) => JobResult::Stale,
        Err(error) => JobResult::Retry(format!("store office passages: {error}")),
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

/// The passages of `raw`, numbered from 1 and analyzed for storage, or why there are none.
fn passages_of(raw: &[u8], format: OfficeFormat) -> Result<Vec<PreparedPage>, SkipReason> {
    let text = match extract_office_text(raw, format) {
        OfficeText::Text(text) => text,
        OfficeText::Locked => return Err(SkipReason::Encrypted),
        OfficeText::TooLarge => return Err(SkipReason::OverSize),
    };
    let (passages, _) = split_passages(&text.text);
    let numbered: Vec<(u32, String)> = (1_u32..).zip(passages).collect();
    Ok(prepare_pages_for_storage(&numbered))
}

/// Whether `name` is a Zotero attachment archive (`<KEY>.zip`), which holds a PDF.
fn is_zotero_archive(name: &str) -> bool {
    name.strip_suffix(".zip")
        .or_else(|| name.strip_suffix(".ZIP"))
        .is_some_and(|stem| ZoteroItemKey::parse(&stem.to_ascii_uppercase()).is_ok())
}
