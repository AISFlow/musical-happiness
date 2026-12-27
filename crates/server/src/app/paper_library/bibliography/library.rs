//! A library written to a file as its items are read.
//!
//! What is held is bounded in bytes, not only in items: an item may have more than a
//! megabyte of authors. The keys are decided by what names the items alone
//! (`Store::library_to_export`), and their metadata is read some of it after other, each
//! part written before the next is read and none read past what the file has room for.

use std::collections::HashSet;

use fvoci_model::dav::library_item::LibraryItem;
use fvoci_model::paper::citekey::Citekey;
use fvoci_model::paper::{BibliographyFormat, PaperScope};
use fvoci_store::paper::{ExportKey, ItemToExport};

use super::keys::{entry_keys, stems};
use super::{Exported, Writing};
use crate::app::App;
use crate::app::paper_library::{PaperReader, require_non_guest};
use crate::error::AppError;

/// The most bytes of one library's file, and of the metadata read to write it: some 32 KiB
/// for each of the thousand items a file has at most.
const MAX_LIBRARY_BYTES: usize = 32 * 1024 * 1024;

/// The most bytes of metadata read at a time, past the first item of them.
const BYTES_AT_ONCE: i64 = 1024 * 1024;

/// How many items are weighed at first, and at most, to be read at a time.
const FIRST_LOOK: usize = 25;
const MAX_LOOK: usize = 200;

/// How much of a library is wanted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Extent {
    /// All of it, as far as one export goes in items: one past [`MAX_LIBRARY_BYTES`] fails.
    Whole,
    /// Its first entries that are at most so many bytes together.
    Within(usize),
}

/// How many items to weigh after `asked` were, of which `kept` fit: every item looked at
/// is weighed, so that a library of heavy ones would weigh 200 to keep one, time after time.
fn next_look(asked: usize, kept: usize) -> usize {
    kept.min(asked).saturating_mul(2).clamp(1, MAX_LOOK)
}

impl App {
    /// The items of `scope` the reader sees as `format`, newest first, at most
    /// [`fvoci_store::paper::MAX_EXPORT_ITEMS`] of them.
    ///
    /// # Errors
    ///
    /// Returns 404 for a guest of the workspace, 413 for a whole library past
    /// [`MAX_LIBRARY_BYTES`], and the store's error.
    pub(crate) async fn library_bibliography(
        &self,
        reader: PaperReader<'_>,
        scope: PaperScope,
        format: BibliographyFormat,
        extent: Extent,
    ) -> Result<Exported, AppError> {
        require_non_guest(reader)?;
        let store = self.store();
        let (user_id, workspace_id) = (reader.user_id, reader.workspace_id);
        let library = store
            .library_to_export(user_id, workspace_id, scope)
            .await?;
        let items = library.items;
        let reserved = if library.total > items.len() && scope != PaperScope::Mine {
            self.keys_shared_past(workspace_id, &items).await?
        } else {
            HashSet::new()
        };
        let mut keys = entry_keys(&items, reserved).into_iter();
        let mut writing = Writing::new(
            format,
            match extent {
                Extent::Whole => MAX_LIBRARY_BYTES,
                Extent::Within(bytes) => bytes,
            },
        );
        let (mut done, mut look, mut weighed) = (0, FIRST_LOOK, 0_usize);
        while done < items.len() && !writing.is_full() && weighed <= MAX_LIBRARY_BYTES {
            let asked = &items[done..items.len().min(done + look)];
            let read = store
                .items_to_export(user_id, workspace_id, scope, asked, BYTES_AT_ONCE)
                .await?;
            // Those after the last read were too much for now. Where none was read, each of
            // those asked for is gone.
            let kept = read.last().map_or(asked.len(), |last| last.at + 1);
            let mut keys_of_read: Vec<Option<Citekey>> =
                keys.by_ref().take(kept).map(Some).collect();
            let mut entries: Vec<(Citekey, LibraryItem)> = Vec::with_capacity(read.len());
            for one in read {
                weighed = weighed.saturating_add(one.bytes);
                if let Some(key) = keys_of_read.get_mut(one.at).and_then(Option::take) {
                    entries.push((key, one.item));
                }
            }
            writing = tokio::task::spawn_blocking(move || {
                for (key, item) in &entries {
                    if !writing.push(key, item) {
                        break;
                    }
                }
                writing
            })
            .await
            .map_err(|error| AppError::internal(format_args!("bibliography task: {error}")))?;
            done += kept;
            look = next_look(asked.len(), kept);
        }
        if extent == Extent::Whole && (done < items.len() || writing.is_full()) {
            return Err(AppError::too_large(
                "the library is too large for one bibliography: export a part of it",
                u64::try_from(MAX_LIBRARY_BYTES).unwrap_or(u64::MAX),
            ));
        }
        Ok(writing.finish(library.total))
    }

    /// The keys, folded, that papers shared in the workspace have and an entry of `items`
    /// could be given, though none of `items` is one of those papers: `[@key]` names them
    /// there, whether this export has room for them or not.
    async fn keys_shared_past(
        &self,
        workspace_id: &str,
        items: &[ItemToExport],
    ) -> Result<HashSet<String>, AppError> {
        let stems = stems(items);
        let shared = self
            .store()
            .shared_citekeys_from(workspace_id, &stems)
            .await?;
        let mut past: HashSet<String> = shared.into_iter().collect();
        for item in items {
            if let (true, ExportKey::Own(key)) = (item.is_shared, &item.key) {
                past.remove(&key.folded());
            }
        }
        Ok(past)
    }
}

#[cfg(test)]
mod tests;
