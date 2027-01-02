//! What a claimed job does by its kind: the pages of its file are read, or the stored
//! pages of it are analyzed again.

use fvoci_model::paper::{SkipReason, is_os_junk_filename};
use fvoci_pdf_text::ExtractError;
use fvoci_store::paper::{ClaimedIngestJob, prepare_pages_for_storage};

use super::{
    JobResult, ReadBlobErr, office, read_blob_bounded, resolve_pdf_payload,
    upsert_zotero_item_fallback,
};
use crate::app::App;

pub(super) async fn run_reindex_job(org_app: &App, job: &ClaimedIngestJob) -> JobResult {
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

pub(super) async fn run_extract_job(org_app: &App, job: &ClaimedIngestJob) -> JobResult {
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
        // The etag is the file's now: its object is not seen yet, or is gone. Tried again,
        // the job is stale if the file moved on, and a dead letter at the last attempt.
        Err(ReadBlobErr::NotFound) => return JobResult::Retry(format!("blob {blob_id} not found")),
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

#[cfg(test)]
mod tests;
