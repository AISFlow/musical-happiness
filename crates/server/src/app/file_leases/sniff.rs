//! Bounded, range-based Hangul (`.hwp` / `.hwpx`) content sniffing for stored objects.
//!
//! Enforces `can_edit_hwp_studio` on renamed files without buffering large ZIP archives:
//! reads only the tail (`<= 65,557` B), central directory (`<= 4 MiB`), and when needed a
//! tiny local-header slice for a stored 19-byte `mimetype` entry; falls back to bounded
//! OLE2 CFB inspection only when ZIP inspection is inconclusive; guards all uncached
//! storage sniffs with a 4-permit concurrency semaphore; and caches verdicts by immutable
//! `(path, size)` up to [`MAX_SNIFF_CACHE_ENTRIES`].

use std::borrow::Cow;
use std::collections::{HashMap, VecDeque};
use std::ops::Range;
use std::sync::{Arc, Mutex, PoisonError};

use futures_util::StreamExt as _;
use tokio::sync::Semaphore;

use crate::app::App;
use crate::error::AppError;
use crate::file_text::zip_sniff::{
    LocalMimetypePeek, ZIP_EOCD_SEARCH_BYTES, ZIP_LOCAL_PEEK_BYTES, ZipDirectoryVerdict,
    find_eocd_candidates, inspect_local_mimetype_header, scan_central_directory,
};
use crate::file_text::{
    CFB_HEADER_SIZE, HWP_SNIFF_LIMIT_BYTES, HWPX_MIME_TYPE, MAGIC_PREFIX_LEN, is_hwp_bytes,
    parse_cfb_header,
};
use crate::storage::{FileStream, StorageError};

/// Maximum cached `(path, size) -> is_hangul` verdicts kept in memory.
const MAX_SNIFF_CACHE_ENTRIES: usize = 4_096;

/// Maximum uncached stored-object format sniffs running concurrently per server process.
const MAX_CONCURRENT_HANGUL_SNIFFS: usize = 4;

/// Cached sniff outcome for an immutable stored object.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HangulVerdict {
    /// Stored bytes match HWP or HWPX.
    Hangul,
    /// Stored bytes are not a Hangul document.
    Other,
}

impl HangulVerdict {
    const fn is_hangul(self) -> bool {
        matches!(self, Self::Hangul)
    }
}

/// Bounded FIFO cache mapping immutable storage paths and sizes to Hangul verdicts.
#[derive(Debug, Default)]
struct SniffCache {
    entries: HashMap<Arc<str>, (u64, HangulVerdict)>,
    order: VecDeque<Arc<str>>,
}

impl SniffCache {
    fn get(&self, path: &str, size: u64) -> Option<HangulVerdict> {
        self.entries
            .get(path)
            .and_then(|&(cached_size, verdict)| (cached_size == size).then_some(verdict))
    }

    fn insert(&mut self, path: &str, size: u64, verdict: HangulVerdict) {
        if let Some(slot) = self.entries.get_mut(path) {
            *slot = (size, verdict);
            return;
        }
        while self.entries.len() >= MAX_SNIFF_CACHE_ENTRIES {
            let Some(oldest) = self.order.pop_front() else {
                self.entries.clear();
                break;
            };
            self.entries.remove(&oldest);
        }
        let key: Arc<str> = Arc::from(path);
        self.order.push_back(Arc::clone(&key));
        self.entries.insert(key, (size, verdict));
    }
}

/// Shared cache and concurrency limiter for stored-object Hangul format sniffing.
#[derive(Debug)]
pub(super) struct HangulSniff {
    cache: Mutex<SniffCache>,
    permits: Arc<Semaphore>,
}

impl Default for HangulSniff {
    fn default() -> Self {
        Self {
            cache: Mutex::new(SniffCache::default()),
            permits: Arc::new(Semaphore::new(MAX_CONCURRENT_HANGUL_SNIFFS)),
        }
    }
}

impl HangulSniff {
    fn get(&self, path: &str, size: u64) -> Option<HangulVerdict> {
        self.cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(path, size)
    }

    fn insert(&self, path: &str, size: u64, verdict: HangulVerdict) {
        self.cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(path, size, verdict);
    }

    fn permits(&self) -> &Arc<Semaphore> {
        &self.permits
    }
}

/// Outcome of the range-based ZIP EOCD + Central Directory check.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ZipSniffOutcome {
    /// Confirmed HWPX document (`Contents/content.hpf` or stored `application/hwp+zip`).
    Hwpx,
    /// Valid Office OOXML package (`docx`/`xlsx`/`pptx`), which precedes HWP in `formats.ts`.
    OfficePackage,
    /// Not conclusively HWPX or Office OOXML; fall through to the OLE2 CFB header check.
    NotConclusive,
}

impl App {
    /// Detects renamed HWP/HWPX files stored at `path` using O(1) range-based ZIP EOCD and
    /// central directory inspection, bounded OLE2 CFB fallback, a 4-permit concurrency
    /// semaphore, and a bounded immutable-path verdict cache.
    pub(in crate::app) async fn is_stored_hangul_document(
        &self,
        path: &str,
        declared_size: i64,
    ) -> Result<bool, AppError> {
        let prefix_len = u64::try_from(MAGIC_PREFIX_LEN).unwrap_or(8);
        let Ok(size) = u64::try_from(declared_size) else {
            return Ok(false);
        };
        if size < prefix_len {
            return Ok(false);
        }
        let sniff = self.file_leases().hangul_sniff();
        if let Some(verdict) = sniff.get(path, size) {
            return Ok(verdict.is_hangul());
        }
        let _permit = sniff
            .permits()
            .acquire()
            .await
            .map_err(|_| AppError::internal("file format inspection semaphore closed"))?;
        // Re-check after waiting on the semaphore so bursts on the same object do zero I/O.
        if let Some(verdict) = sniff.get(path, size) {
            return Ok(verdict.is_hangul());
        }
        let Some((file_size, tail_start, tail)) = self.read_sniff_tail(path, size).await? else {
            return Ok(false);
        };
        if file_size != size
            && let Some(verdict) = sniff.get(path, file_size)
        {
            return Ok(verdict.is_hangul());
        }
        let verdict = match self
            .sniff_zip_hangul(path, file_size, tail_start, &tail)
            .await?
        {
            ZipSniffOutcome::Hwpx => HangulVerdict::Hangul,
            ZipSniffOutcome::OfficePackage => HangulVerdict::Other,
            ZipSniffOutcome::NotConclusive => {
                if self
                    .sniff_cfb_hangul(path, file_size, tail_start, &tail)
                    .await?
                {
                    HangulVerdict::Hangul
                } else {
                    HangulVerdict::Other
                }
            }
        };
        sniff.insert(path, file_size, verdict);
        Ok(verdict.is_hangul())
    }

    async fn read_sniff_tail(
        &self,
        path: &str,
        declared_size: u64,
    ) -> Result<Option<(u64, u64, Vec<u8>)>, StorageError> {
        let prefix_len = u64::try_from(MAGIC_PREFIX_LEN).unwrap_or(8);
        let tail_start = declared_size.saturating_sub(ZIP_EOCD_SEARCH_BYTES);
        let opened = self
            .files()
            .open(path, Some(tail_start..declared_size))
            .await?;
        let actual_size = opened.size;
        if actual_size < prefix_len {
            return Ok(None);
        }
        if actual_size == declared_size {
            let Ok(expected) = usize::try_from(declared_size - tail_start) else {
                return Ok(None);
            };
            let Some(bytes) = read_stream_within(opened.stream, expected).await? else {
                return Ok(None);
            };
            return Ok((bytes.len() == expected).then_some((declared_size, tail_start, bytes)));
        }
        drop(opened);
        let actual_start = actual_size.saturating_sub(ZIP_EOCD_SEARCH_BYTES);
        let Some(bytes) = self
            .read_range_exact(path, actual_start..actual_size)
            .await?
        else {
            return Ok(None);
        };
        Ok(Some((actual_size, actual_start, bytes)))
    }

    async fn sniff_zip_hangul(
        &self,
        path: &str,
        file_size: u64,
        tail_start: u64,
        tail: &[u8],
    ) -> Result<ZipSniffOutcome, StorageError> {
        for eocd in find_eocd_candidates(tail, tail_start, file_size)
            .into_iter()
            .flatten()
        {
            for base in eocd.candidate_bases().into_iter().flatten() {
                let Some(cd_range) = eocd.cd_range(base) else {
                    continue;
                };
                let Some(cd) = self
                    .read_from_tail_or_storage(path, cd_range, tail_start, tail)
                    .await?
                else {
                    continue;
                };
                match scan_central_directory(&cd, eocd.entry_count, base) {
                    ZipDirectoryVerdict::Invalid => {}
                    ZipDirectoryVerdict::OfficePackage => {
                        return Ok(ZipSniffOutcome::OfficePackage);
                    }
                    ZipDirectoryVerdict::Hwpx => return Ok(ZipSniffOutcome::Hwpx),
                    ZipDirectoryVerdict::CheckMimetype(mimetype_offsets) => {
                        for local_abs in mimetype_offsets {
                            if self
                                .local_entry_is_hwpx_mimetype(
                                    path, local_abs, file_size, tail_start, tail,
                                )
                                .await?
                            {
                                return Ok(ZipSniffOutcome::Hwpx);
                            }
                        }
                        return Ok(ZipSniffOutcome::NotConclusive);
                    }
                }
            }
        }
        Ok(ZipSniffOutcome::NotConclusive)
    }

    async fn local_entry_is_hwpx_mimetype(
        &self,
        path: &str,
        local_abs: u64,
        file_size: u64,
        tail_start: u64,
        tail: &[u8],
    ) -> Result<bool, StorageError> {
        if local_abs >= file_size {
            return Ok(false);
        }
        let peek_end = local_abs
            .saturating_add(ZIP_LOCAL_PEEK_BYTES)
            .min(file_size);
        let Some(peek) = self
            .read_from_tail_or_storage(path, local_abs..peek_end, tail_start, tail)
            .await?
        else {
            return Ok(false);
        };
        match inspect_local_mimetype_header(&peek, local_abs, file_size) {
            LocalMimetypePeek::Matched => Ok(true),
            LocalMimetypePeek::NotMatched => Ok(false),
            LocalMimetypePeek::NeedPayloadRange(range) => {
                let Some(payload) = self
                    .read_from_tail_or_storage(path, range, tail_start, tail)
                    .await?
                else {
                    return Ok(false);
                };
                Ok(payload.as_ref() == HWPX_MIME_TYPE)
            }
        }
    }

    async fn sniff_cfb_hangul(
        &self,
        path: &str,
        file_size: u64,
        tail_start: u64,
        tail: &[u8],
    ) -> Result<bool, AppError> {
        let header_len = u64::try_from(CFB_HEADER_SIZE).unwrap_or(512);
        if file_size < header_len || file_size > HWP_SNIFF_LIMIT_BYTES {
            return Ok(false);
        }
        if tail_start == 0 {
            if parse_cfb_header(tail).is_none() {
                return Ok(false);
            }
            return inspect_hwp_blocking(tail.to_vec()).await;
        }
        let Some(header) = self.read_range_exact(path, 0..header_len).await? else {
            return Ok(false);
        };
        if parse_cfb_header(&header).is_none() {
            return Ok(false);
        }
        let full = self.files().open(path, None).await?;
        if full.size != file_size || full.size > HWP_SNIFF_LIMIT_BYTES {
            return Ok(false);
        }
        let Ok(max_bytes) = usize::try_from(file_size) else {
            return Ok(false);
        };
        let Some(bytes) = read_stream_within(full.stream, max_bytes).await? else {
            return Ok(false);
        };
        inspect_hwp_blocking(bytes).await
    }

    async fn read_from_tail_or_storage<'tail>(
        &self,
        path: &str,
        range: Range<u64>,
        tail_start: u64,
        tail: &'tail [u8],
    ) -> Result<Option<Cow<'tail, [u8]>>, StorageError> {
        if range.start >= tail_start
            && let Some(rel_start) = range.start.checked_sub(tail_start)
            && let Some(rel_end) = range.end.checked_sub(tail_start)
            && let Ok(s) = usize::try_from(rel_start)
            && let Ok(e) = usize::try_from(rel_end)
            && let Some(slice) = tail.get(s..e)
        {
            return Ok(Some(Cow::Borrowed(slice)));
        }
        Ok(self.read_range_exact(path, range).await?.map(Cow::Owned))
    }

    async fn read_range_exact(
        &self,
        path: &str,
        range: Range<u64>,
    ) -> Result<Option<Vec<u8>>, StorageError> {
        let len_u64 = range.end.saturating_sub(range.start);
        if len_u64 == 0 {
            return Ok(Some(Vec::new()));
        }
        let Ok(expected) = usize::try_from(len_u64) else {
            return Ok(None);
        };
        let opened = self.files().open(path, Some(range)).await?;
        let Some(bytes) = read_stream_within(opened.stream, expected).await? else {
            return Ok(None);
        };
        Ok((bytes.len() == expected).then_some(bytes))
    }
}

async fn inspect_hwp_blocking(bytes: Vec<u8>) -> Result<bool, AppError> {
    tokio::task::spawn_blocking(move || is_hwp_bytes(&bytes))
        .await
        .map_err(|error| {
            tracing::error!(%error, "hwp studio format inspection worker failed");
            AppError::internal("failed to inspect file format")
        })
}

async fn read_stream_within(
    mut stream: FileStream,
    limit: usize,
) -> Result<Option<Vec<u8>>, StorageError> {
    let mut buf = Vec::new();
    while let Some(chunk) = stream.next().await {
        let bytes = chunk?;
        if buf.len().saturating_add(bytes.len()) > limit {
            return Ok(None);
        }
        buf.extend_from_slice(&bytes);
    }
    Ok(Some(buf))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sniff_cache_evicts_oldest_entries_at_capacity_and_checks_size() {
        let mut cache = SniffCache::default();
        for idx in 0..MAX_SNIFF_CACHE_ENTRIES {
            let verdict = if idx % 2 == 0 {
                HangulVerdict::Hangul
            } else {
                HangulVerdict::Other
            };
            cache.insert(&format!("org/board/obj-{idx}"), 128, verdict);
        }
        assert_eq!(cache.entries.len(), MAX_SNIFF_CACHE_ENTRIES);
        assert_eq!(
            cache.get("org/board/obj-0", 128),
            Some(HangulVerdict::Hangul)
        );
        // Size mismatch misses even for an existing path.
        assert_eq!(cache.get("org/board/obj-0", 129), None);
        // Updating an existing path keeps length bounded and replaces size/verdict.
        cache.insert("org/board/obj-0", 129, HangulVerdict::Other);
        assert_eq!(cache.entries.len(), MAX_SNIFF_CACHE_ENTRIES);
        assert_eq!(
            cache.get("org/board/obj-0", 129),
            Some(HangulVerdict::Other)
        );
        // Inserting a brand-new key evicts the oldest entry (`obj-0`).
        cache.insert("org/board/obj-new", 256, HangulVerdict::Hangul);
        assert_eq!(cache.entries.len(), MAX_SNIFF_CACHE_ENTRIES);
        assert_eq!(cache.get("org/board/obj-0", 129), None);
        assert_eq!(
            cache.get("org/board/obj-1", 128),
            Some(HangulVerdict::Other)
        );
        assert_eq!(
            cache.get("org/board/obj-new", 256),
            Some(HangulVerdict::Hangul)
        );
    }
}
