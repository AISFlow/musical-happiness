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
mod csv_rows;
mod drafts;
pub(crate) mod gmaps;
#[cfg(test)]
mod held_tests;
pub(crate) mod opml;
mod place_rows;
mod snapshots;
#[cfg(test)]
mod tests;

use std::collections::HashSet;
use std::time::Duration;

use fvoci_model::CleanFilename;
use fvoci_model::catalog::{Catalog, CatalogCategory, NewCatalog, PlacesTarget};
use fvoci_model::reader::{FEED_TITLE_MAX_CHARS, ImportedFeed, plain_line};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

pub(crate) use self::snapshots::ReaderSnapshots;
use super::super::reader::{TargetRefusal, first_target};
use crate::app::background::start_claimed;
use crate::app::{App, Claim, Slot};
use crate::auth::now_millis;
use crate::error::AppError;

/// The most bytes of an OPML file.
pub(crate) const OPML_MAX_BYTES: usize = 4 * 1024 * 1024;
/// The most bytes of a bookmarks export.
pub(crate) const BOOKMARKS_MAX_BYTES: usize = 16 * 1024 * 1024;
/// The most bytes of a file of saved places.
pub(crate) const PLACES_MAX_BYTES: usize = 16 * 1024 * 1024;
/// The longest a file is read: what is not read by then is left out, and said so.
pub(crate) const READING_TIME: Duration = Duration::from_secs(3);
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
    /// Those of an address the workspace had already, or the file named before and was
    /// kept, left as they are.
    pub existing: u32,
    /// Entries skipped: `warnings` says why, for the first 50.
    pub skipped: u32,
    /// Entries left out because the workspace had no room for them (200 feeds, 20,000
    /// items), each time the file names them.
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
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Decoded {
    /// The file is UTF-8: a U+FFFD in it is one it holds.
    #[default]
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
/// characters or a leading `#`, at most 40 characters; `None` when nothing is left. Its
/// words are read until the tag is full, never more of them.
pub(crate) fn tag_of(raw: &str) -> Option<String> {
    let tag: String = tag_chars(raw).take(TAG_CHARS).map(|(_, ch)| ch).collect();
    (!tag.is_empty()).then_some(tag)
}

/// What [`tag_of`] reads of `raw`: the text up to the last character its tag takes, so
/// that a tag written longer, or padded, is kept no longer than its tag.
pub(crate) fn tag_source(raw: &str) -> &str {
    tag_chars(raw)
        .take(TAG_CHARS)
        .last()
        .map_or("", |(end, _)| &raw[..end])
}

/// The characters of the tag of `raw`, each with the byte of `raw` it is read up to: a
/// word's first character and the `-` before it are read up to the same byte.
fn tag_chars(raw: &str) -> impl Iterator<Item = (usize, char)> + '_ {
    // Whether a character other than white space has been read, a character given, the
    // leading `#`s are still to be left out, and a `-` is due before the next given.
    let (mut read, mut given, mut leading, mut gap) = (false, false, true, false);
    raw.char_indices().flat_map(move |(at, ch)| {
        let mut out = [None, None];
        let end = at + ch.len_utf8();
        if ch.is_whitespace() || ch.is_control() {
            leading &= !read;
            gap = given;
        } else if !(leading && ch == '#') {
            read = true;
            leading = false;
            out = [gap.then_some((end, '-')), Some((end, ch))];
            (given, gap) = (true, false);
        } else {
            read = true;
        }
        out.into_iter().flatten()
    })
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

/// Runs `read`, a reader of a file, off the runtime's workers, on a thread that holds
/// `slot`, the import's place, until the read ends: a request that goes away meanwhile
/// does not give the place back while its file is still being read. The place comes
/// back with what was read. An import claims the user's place before its file arrives,
/// and takes one of the server's ([`start_claimed`]) only once the file is here: a file
/// sent slowly holds no place of anyone else's.
async fn read_holding<T: Send + 'static>(
    slot: Slot,
    read: impl FnOnce() -> T + Send + 'static,
) -> Result<(T, Slot), AppError> {
    tokio::task::spawn_blocking(move || (read(), slot))
        .await
        .map_err(|error| {
            AppError::internal(format_args!("an import's reading task failed: {error}"))
        })
}

/// The bookmarks of an export: a browser's HTML, or a CSV of Pocket's, Raindrop's or
/// Instapaper's.
fn read_bookmarks(
    bytes: &[u8],
    addresses: crate::egress::Addresses,
) -> Result<bookmarks::Bookmarks, bookmarks::NotBookmarks> {
    if bookmarks::looks_like_html(bytes) {
        bookmarks::read(bytes, addresses)
    } else {
        bookmark_rows::read(bytes, addresses)
    }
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
    /// skipped; one the file names again is counted as the store counts its first.
    ///
    /// # Errors
    ///
    /// Returns 422 for a file that is no OPML (or declares a document type), 429 when the
    /// server runs as many imports as it may, and the store's errors.
    pub async fn import_reader_opml(
        &self,
        (workspace_id, user_id): (&str, &str),
        bytes: Vec<u8>,
        claim: Claim,
    ) -> Result<ReaderImported, AppError> {
        let addresses = self.reader_addresses();
        let slot = start_claimed(claim)?;
        let (read, slot) = read_holding(slot, move || opml::read(&bytes)).await?;
        let read = read.map_err(|why| unreadable_file("OPML", why))?;
        let mut report = read.report;
        let mut feeds = Vec::with_capacity(read.feeds.len());
        for feed in read.feeds {
            let url = match reader_address(&feed.url, addresses) {
                Ok(url) => url,
                Err(code) => {
                    report.skip(code, &feed.url);
                    continue;
                }
            };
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
    /// Returns 422 for a file that is neither, 429 when the server runs as many imports
    /// as it may, and the store's errors.
    pub async fn import_reader_bookmarks(
        &self,
        (workspace_id, user_id): (&str, &str),
        bytes: Vec<u8>,
        claim: Claim,
    ) -> Result<ReaderImported, AppError> {
        let addresses = self.reader_addresses();
        let slot = start_claimed(claim)?;
        let (read, slot) = read_holding(slot, move || read_bookmarks(&bytes, addresses)).await?;
        let read = read.map_err(|why| unreadable_file("bookmarks export", why))?;
        let kept = self
            .store()
            .import_reader_bookmarks((workspace_id, user_id), &read.bookmarks, now_millis())
            .await?;
        drop(slot);
        Ok(reader_imported(kept, read.report))
    }

    /// Records the saved places of a Google Takeout file (`Saved Places.json`, or a saved
    /// list's CSV) in a catalog of the workspace: the one `catalog_id` names, else the
    /// workspace's catalog titled as the file, else a new one of `category`. Read
    /// offline: no map service is asked of any place.
    ///
    /// # Errors
    ///
    /// Returns 422 for a file that is neither, 404 for a catalog that is not there for
    /// the user, 400 for a new catalog in a workspace that has as many as it may, and 429
    /// when the server runs as many imports as it may.
    pub async fn import_catalog_places(
        &self,
        (workspace_id, user_id): (&str, &str),
        (file_name, bytes): (&CleanFilename, Vec<u8>),
        (catalog_id, category): (Option<String>, CatalogCategory),
        claim: Claim,
    ) -> Result<CatalogPlacesImported, AppError> {
        let slot = start_claimed(claim)?;
        let (read, slot) = read_holding(slot, move || gmaps::read(&bytes)).await?;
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
