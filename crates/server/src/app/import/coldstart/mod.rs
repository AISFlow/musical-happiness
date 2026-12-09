//! Imports that fill an empty reader and an empty catalog in one go: the feeds of an
//! OPML file (Feedly, Inoreader, `NetNewsWire`), the bookmarks of a browser's HTML export
//! or of Pocket's, Raindrop's and Instapaper's ([`bookmarks`], [`bookmark_rows`]), and
//! the saved places of Google Takeout ([`gmaps`]).
//!
//! Nothing is fetched while a file is read or kept. A feed's address is checked as the
//! reader checks one it is given ([`first_target`]), and kept unread: it is read at its
//! first refresh, five at a time. A bookmark is kept as an item clipped from no page yet,
//! and its page is fetched only when its snapshot is asked for, a few at a time
//! ([`App::snapshot_reader_items`]), through the same check. A place is read offline,
//! from the file and from its map link.
//!
//! Every reader of a file is bounded before it holds anything: its bytes (by the route),
//! its entries, the depth of its folders (an explicit stack of a constant height, never a
//! recursion), and the time it reads for. An entry that cannot be kept (an address the
//! reader does not fetch, text that is not UTF-8 or holds U+0000, one past a bound) is
//! skipped and counted; it never fails the rest.

pub(crate) mod bookmark_rows;
pub(crate) mod bookmarks;
pub(crate) mod gmaps;
pub(crate) mod opml;
#[cfg(test)]
mod tests;

use std::collections::HashSet;

use fvoci_model::CleanFilename;
use fvoci_model::catalog::{Catalog, CatalogCategory, NewCatalog, PlacesTarget};
use fvoci_model::reader::{
    FEED_TITLE_MAX_CHARS, ImportedFeed, ReaderItem, ReaderSourceKind, plain_line,
};
use fvoci_store::StoreError;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::super::reader::{PageFetched, TargetRefusal, first_target};
use crate::app::{App, Slot};
use crate::auth::now_millis;
use crate::error::AppError;

/// The most bytes of an OPML file.
pub(crate) const OPML_MAX_BYTES: usize = 4 * 1024 * 1024;
/// The most bytes of a bookmarks export.
pub(crate) const BOOKMARKS_MAX_BYTES: usize = 16 * 1024 * 1024;
/// The most bytes of a file of saved places.
pub(crate) const PLACES_MAX_BYTES: usize = 16 * 1024 * 1024;
/// The deepest folder an entry is filed under: one deeper is filed in its ancestor of
/// this depth.
pub(crate) const MOST_FOLDER_DEPTH: usize = 16;
/// The most warnings an import answers with; past them, only how many more.
const MOST_WARNINGS: usize = 50;
/// The most characters a warning shows of the entry it is about.
const WARNING_ENTRY_CHARS: usize = 120;
/// The most characters of a tag (`fvoci_model::reader::TAG_MAX_CHARS`, the catalog's too).
const TAG_CHARS: usize = 40;

/// Why an entry of an import was skipped, or what the import noticed of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ColdStartWarningCode {
    /// Its address is one the reader does not fetch: not public, not `https`, with
    /// credentials, or not of the web. Nothing was sent to it.
    RefusedAddress,
    /// It has no address, or one that is no URL.
    NoAddress,
    /// It is longer than an entry may be.
    TooLong,
    /// Its text is not UTF-8, or holds U+0000.
    Unreadable,
    /// Its folders are deeper than 16: it was filed in its ancestor of that depth.
    TooDeep,
    /// The file has more entries than one import takes: those past them were not read.
    LeftOut,
    /// It is no entry a catalog records (no title, a place out of bounds).
    RefusedEntry,
    /// The file took longer to read than an import may: what was read is kept.
    Unfinished,
}

/// One entry of an import that was skipped, or noticed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ColdStartWarning {
    /// Why.
    pub code: ColdStartWarningCode,
    /// The entry, by its title or address (at most 120 characters); empty for the file.
    pub entry: String,
}

/// What an import into the reader did.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ReaderImported {
    /// Feeds subscribed to, or bookmarks kept, anew.
    pub added: u32,
    /// Those of an address the workspace had already, left as they are.
    pub existing: u32,
    /// Entries skipped: `warnings` says why, for the first 50.
    pub skipped: u32,
    /// Entries left out because the workspace had no room for them (200 feeds, 20,000
    /// items).
    pub over_limit: u32,
    /// What was skipped or noticed, the first 50.
    pub warnings: Vec<ColdStartWarning>,
    /// How many more warnings there were.
    pub warnings_left_out: u32,
}

/// What an import of saved places did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CatalogPlacesImported {
    /// The catalog the places went to, with its counts after.
    pub catalog: Catalog,
    /// Whether the import made the catalog.
    pub catalog_created: bool,
    /// Entries recorded anew.
    pub added: u32,
    /// Of the entries recorded anew, how many have a spot on the map.
    pub placed: u32,
    /// Places the catalog had already (the same title at the same spot).
    pub existing: u32,
    /// Entries skipped: `warnings` says why, for the first 50.
    pub skipped: u32,
    /// Places left out because the catalog had no room for them (10,000 entries).
    pub over_limit: u32,
    /// What was skipped or noticed, the first 50.
    pub warnings: Vec<ColdStartWarning>,
    /// How many more warnings there were.
    pub warnings_left_out: u32,
}

/// An item whose snapshot was not made, and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ReaderSnapshotMissed {
    /// The item.
    pub item_id: String,
    /// Why: `gone` (no such item), `busy` (past the fetches a user may ask for), or
    /// what a feed's refresh says (`not_public`, `not_https`, `timeout`, `http_<status>`,
    /// `too_large`, `not_html`, …).
    pub code: String,
}

/// What a request for snapshots did.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ReaderSnapshots {
    /// The items asked for that are there, as they are after: with their page read, or
    /// as they were where it could not be.
    pub items: Vec<ReaderItem>,
    /// The items whose snapshot was not made, and why.
    pub missed: Vec<ReaderSnapshotMissed>,
}

/// The warnings of an import, bounded, and how many entries it skipped.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Report {
    pub(crate) skipped: u32,
    pub(crate) warnings: Vec<ColdStartWarning>,
    pub(crate) left_out: u32,
    noticed: HashSet<ColdStartWarningCode>,
}

impl Report {
    /// Counts an entry skipped, and says why.
    pub(crate) fn skip(&mut self, code: ColdStartWarningCode, entry: &str) {
        self.skipped = self.skipped.saturating_add(1);
        self.warn(code, entry);
    }

    /// Says what was noticed of an entry.
    pub(crate) fn warn(&mut self, code: ColdStartWarningCode, entry: &str) {
        if self.warnings.len() < MOST_WARNINGS {
            let entry = fvoci_model::first_chars(entry, WARNING_ENTRY_CHARS).to_owned();
            self.warnings.push(ColdStartWarning { code, entry });
        } else {
            self.left_out = self.left_out.saturating_add(1);
        }
    }

    /// Says what was noticed of the file, once however often it is noticed.
    pub(crate) fn notice(&mut self, code: ColdStartWarningCode) {
        if self.noticed.insert(code) {
            self.warn(code, "");
        }
    }
}

/// How the text of a file was decoded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Decoded {
    /// The file is UTF-8: a U+FFFD in it is one it holds.
    Exact,
    /// Bytes that were not UTF-8 were each read as U+FFFD.
    Lossy,
}

/// Whether `text` may be kept: no U+0000 in it (the database refuses it in text), and no
/// U+FFFD where it stands for bytes that were not UTF-8.
pub(crate) fn readable(text: &str, decoded: Decoded) -> bool {
    !(text.contains('\0')
        || (decoded == Decoded::Lossy && text.contains(char::REPLACEMENT_CHARACTER)))
}

/// A folder's name or a word as a tag: its runs of white space a `-`, without control
/// characters or a leading `#`, at most 40 characters; `None` when nothing is left.
pub(crate) fn tag_of(raw: &str) -> Option<String> {
    let line = plain_line(raw, usize::MAX);
    let tag: String = line
        .trim_start_matches('#')
        .split(' ')
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join("-")
        .chars()
        .take(TAG_CHARS)
        .collect();
    (!tag.is_empty()).then_some(tag)
}

/// Adds the tags of `raws` to `tags`, each once, while it has fewer than `most`.
pub(crate) fn push_tags<'a>(
    tags: &mut Vec<String>,
    raws: impl IntoIterator<Item = &'a str>,
    most: usize,
) {
    for raw in raws {
        if tags.len() >= most {
            return;
        }
        if let Some(tag) = tag_of(raw)
            && !tags.contains(&tag)
        {
            tags.push(tag);
        }
    }
}

/// The time a number of an export names, in milliseconds: seconds, milliseconds or
/// microseconds since 1970, told apart by their size. `None` for none, for a time before
/// 1970, and for one too large to be any of them.
pub(crate) fn saved_at(raw: &str) -> Option<i64> {
    let number: i64 = raw.trim().parse().ok()?;
    let millis = match number {
        1..100_000_000_000 => number.checked_mul(1000)?,
        100_000_000_000..100_000_000_000_000 => number,
        100_000_000_000_000..100_000_000_000_000_000 => number / 1000,
        _ => return None,
    };
    Some(millis)
}

/// The title of an entry: `title` on one line, at most `most` characters, or the host
/// of `url` where it is empty.
pub(crate) fn title_or_host(title: &str, url: &reqwest::Url, most: usize) -> String {
    let title = plain_line(title, most);
    if title.is_empty() {
        plain_line(url.host_str().unwrap_or(url.as_str()), most)
    } else {
        title
    }
}

/// The address of an entry as the reader would fetch and keep it, or why it is skipped.
pub(crate) fn reader_address(
    raw: &str,
    addresses: crate::egress::Addresses,
) -> Result<reqwest::Url, ColdStartWarningCode> {
    first_target(raw, addresses).map_err(|refusal| match refusal {
        TargetRefusal::NotUrl => ColdStartWarningCode::NoAddress,
        TargetRefusal::TooLong => ColdStartWarningCode::TooLong,
        TargetRefusal::Refused(_) => ColdStartWarningCode::RefusedAddress,
    })
}

/// Runs `read`, a reader of a file, off the runtime's workers.
async fn read_off<T: Send + 'static>(
    read: impl FnOnce() -> T + Send + 'static,
) -> Result<T, AppError> {
    tokio::task::spawn_blocking(read).await.map_err(|error| {
        AppError::internal(format_args!("an import's reading task failed: {error}"))
    })
}

/// The refusal of a file that is none of what an import reads.
fn unreadable_file(what: &str, why: impl std::fmt::Display) -> AppError {
    AppError::unprocessable_entity(format_args!(
        "the file is no {what} that can be read: {why}"
    ))
}

impl App {
    /// Subscribes the workspace to the feeds of an OPML file, none of them fetched: each
    /// is read at its first refresh. A feed of an address the reader does not fetch is
    /// skipped, and so is one the file names twice.
    ///
    /// # Errors
    ///
    /// Returns 422 for a file that is no OPML (or declares a document type), and the
    /// store's errors.
    pub async fn import_reader_opml(
        &self,
        (workspace_id, user_id): (&str, &str),
        bytes: Vec<u8>,
        slot: Slot,
    ) -> Result<ReaderImported, AppError> {
        let addresses = self.reader_addresses();
        let read = read_off(move || opml::read(&bytes)).await?;
        let read = read.map_err(|why| unreadable_file("OPML", why))?;
        let mut report = read.report;
        let mut seen = HashSet::new();
        let mut feeds = Vec::with_capacity(read.feeds.len());
        for feed in read.feeds {
            let url = match reader_address(&feed.url, addresses) {
                Ok(url) => url,
                Err(code) => {
                    report.skip(code, &feed.url);
                    continue;
                }
            };
            if !seen.insert(url.to_string()) {
                continue;
            }
            feeds.push(ImportedFeed {
                title: title_or_host(&feed.title, &url, FEED_TITLE_MAX_CHARS),
                feed_url: url.into(),
                folder: feed.folder,
            });
        }
        let kept = self
            .store()
            .import_reader_feeds((workspace_id, user_id), &feeds, now_millis())
            .await?;
        drop(slot);
        Ok(reader_imported(kept, report))
    }

    /// Keeps the bookmarks of an export as items of the workspace, none of them fetched:
    /// a browser's HTML (Chrome, Safari, Firefox, Raindrop, Pocket's), or Pocket's,
    /// Raindrop's or Instapaper's CSV. A bookmark of an address the reader does not
    /// fetch is skipped.
    ///
    /// # Errors
    ///
    /// Returns 422 for a file that is neither, and the store's errors.
    pub async fn import_reader_bookmarks(
        &self,
        (workspace_id, user_id): (&str, &str),
        bytes: Vec<u8>,
        slot: Slot,
    ) -> Result<ReaderImported, AppError> {
        let addresses = self.reader_addresses();
        let read = read_off(move || {
            if bookmarks::looks_like_html(&bytes) {
                Ok(bookmarks::read(&bytes, addresses))
            } else {
                bookmark_rows::read(&bytes, addresses)
            }
        })
        .await?;
        let read = read.map_err(|why| unreadable_file("bookmarks export", why))?;
        let kept = self
            .store()
            .import_reader_bookmarks((workspace_id, user_id), &read.bookmarks, now_millis())
            .await?;
        drop(slot);
        Ok(reader_imported(kept, read.report))
    }

    /// Fetches the pages of items an import kept without one, at most five, each as a
    /// clip is fetched and read, and keeps each after what the import noted of it. An
    /// item whose page was read already is answered as it is, and so is one past the
    /// fetches the user may ask for.
    ///
    /// # Errors
    ///
    /// Returns 429 when the user may ask for no fetch now, and the store's errors.
    pub async fn snapshot_reader_items(
        &self,
        (workspace_id, user_id): (&str, &str),
        item_ids: &[String],
    ) -> Result<ReaderSnapshots, AppError> {
        let store = self.store();
        let mut answer = ReaderSnapshots::default();
        let mut due = Vec::new();
        for item_id in item_ids {
            match store.reader_item_summary(workspace_id, item_id).await {
                Ok(item) if wants_snapshot(&item) => due.push(item),
                Ok(item) => answer.items.push(item),
                Err(StoreError::NotFound(_)) => answer.missed.push(missed(item_id, "gone")),
                Err(error) => return Err(error.into()),
            }
        }
        if due.is_empty() {
            return Ok(answer);
        }
        let allowed = self.allow_fetches(user_id, due.len())?;
        for item in due.split_off(allowed) {
            answer.missed.push(missed(&item.id, "busy"));
            answer.items.push(item);
        }
        let fetches = due.iter().map(|item| self.fetch_article(&item.url));
        let pages = futures_util::future::join_all(fetches).await;
        for (item, page) in due.into_iter().zip(pages) {
            let page = match page? {
                PageFetched::Read(page) => page,
                PageFetched::Missed(code) => {
                    answer.missed.push(missed(&item.id, code));
                    answer.items.push(item);
                    continue;
                }
            };
            let now = self.schedule_now_millis();
            match store
                .save_reader_snapshot(workspace_id, &item.id, &page, now)
                .await
            {
                Ok(item) => answer.items.push(item),
                Err(StoreError::NotFound(_)) => answer.missed.push(missed(&item.id, "gone")),
                Err(error) => return Err(error.into()),
            }
        }
        Ok(answer)
    }

    /// Records the saved places of a Google Takeout file (`Saved Places.json`, or a saved
    /// list's CSV) in a catalog of the workspace: the one `catalog_id` names, else the
    /// workspace's catalog titled as the file, else a new one of `category`. Read
    /// offline: no map service is asked of any place.
    ///
    /// # Errors
    ///
    /// Returns 422 for a file that is neither, 404 for a catalog that is not there for
    /// the user, and 400 for a new catalog in a workspace that has as many as it may.
    pub async fn import_catalog_places(
        &self,
        (workspace_id, user_id): (&str, &str),
        (file_name, bytes): (&CleanFilename, Vec<u8>),
        (catalog_id, category): (Option<String>, CatalogCategory),
        slot: Slot,
    ) -> Result<CatalogPlacesImported, AppError> {
        let read = read_off(move || gmaps::read(&bytes)).await?;
        let read = read.map_err(|why| unreadable_file("Google Maps saved places", why))?;
        let target = match catalog_id {
            Some(catalog_id) => PlacesTarget::Catalog(catalog_id),
            None => PlacesTarget::Named(NewCatalog {
                title: gmaps::catalog_title(file_name.as_str()),
                category,
                icon: String::new(),
                description: String::new(),
            }),
        };
        let kept = self
            .store()
            .import_catalog_places((workspace_id, user_id), &target, &read.places, now_millis())
            .await
            .map_err(|error| AppError::from(error).context("catalog"))?;
        drop(slot);
        Ok(CatalogPlacesImported {
            catalog: kept.catalog,
            catalog_created: kept.created,
            added: kept.added,
            placed: kept.placed,
            existing: kept.existing,
            skipped: read.report.skipped,
            over_limit: kept.over_limit,
            warnings: read.report.warnings,
            warnings_left_out: read.report.left_out,
        })
    }
}

/// Whether `item` is one an import kept with no page read: a clip without the address
/// a page names as its own.
fn wants_snapshot(item: &ReaderItem) -> bool {
    item.source_kind == ReaderSourceKind::Clip && item.canonical_url.is_empty()
}

fn missed(item_id: &str, code: &str) -> ReaderSnapshotMissed {
    ReaderSnapshotMissed {
        item_id: item_id.to_owned(),
        code: code.to_owned(),
    }
}

fn reader_imported(kept: fvoci_model::reader::ImportKept, report: Report) -> ReaderImported {
    ReaderImported {
        added: kept.added,
        existing: kept.existing,
        skipped: report.skipped,
        over_limit: kept.over_limit,
        warnings: report.warnings,
        warnings_left_out: report.left_out,
    }
}
