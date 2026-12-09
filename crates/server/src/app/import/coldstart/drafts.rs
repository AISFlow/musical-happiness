//! What every export's bookmark becomes ([`Draft`], [`keep`]): its address checked as
//! the reader checks one, its folders and tags its tags, and its note and highlights the
//! text it is kept with until its page is read.
//!
//! A draft holds only what can reach the item it becomes. The folders around it are
//! their tags, cut when each folder is read, and shared by every bookmark filed in them
//! ([`FolderPath`]), never copied for each. What the drafts of one file hold is counted
//! as it is read, and bounded ([`MOST_HELD_BYTES`]).

use std::collections::HashSet;
use std::rc::Rc;

use fvoci_model::reader::{
    CONTENT_MAX_CHARS, EXCERPT_MAX_CHARS, ImportedBookmark, MAX_TAGS, NOTE_MAX_CHARS,
    NewReaderItem, QUOTE_MAX_CHARS, TITLE_MAX_CHARS, plain_line,
};

use super::super::super::reader::plain_markdown;
use super::{ColdStartWarningCode, Decoded, Report, push_tags, readable, reader_address};
use crate::egress::Addresses;

/// The most bytes of text the drafts of one file hold while it is read: the bookmarks
/// past them are left out, and said so. A file of at most 16 MiB holds less, unless what
/// it holds is copied for each bookmark.
pub(crate) const MOST_HELD_BYTES: usize = 32 * 1024 * 1024;

/// The folders a bookmark is filed in, as its tags: one value for all the bookmarks of
/// a folder.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct FolderPath {
    /// The tag of each folder that names one, innermost first, at most
    /// [`super::MOST_FOLDER_DEPTH`] of them.
    pub(crate) tags: Vec<String>,
    /// Whether the name of a folder holds U+0000 or a character that was not UTF-8: its
    /// bookmarks are not kept.
    pub(crate) unreadable: bool,
}

impl FolderPath {
    /// The bytes of text it holds.
    pub(crate) fn bytes(&self) -> usize {
        self.tags.iter().map(String::len).sum()
    }
}

/// A bookmark as an export says it, before its address is checked.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Draft {
    pub(crate) href: String,
    pub(crate) title: String,
    /// When it was saved, in milliseconds.
    pub(crate) saved_at: Option<i64>,
    /// Its own tags, as written.
    pub(crate) tags: Vec<String>,
    /// The folders it is filed in, shared with the bookmarks beside it.
    pub(crate) folders: Rc<FolderPath>,
    pub(crate) note: String,
    /// Its highlights as the export writes them: passages apart by an empty line.
    pub(crate) highlights: String,
    pub(crate) starred: bool,
    pub(crate) archived: bool,
    /// Whether a text of it holds U+0000 or a character that was not UTF-8.
    pub(crate) unreadable: bool,
}

impl Draft {
    /// The bytes of text it holds of its own, its folders apart.
    pub(crate) fn bytes(&self) -> usize {
        let tags: usize = self.tags.iter().map(String::len).sum();
        self.href.len() + self.title.len() + self.note.len() + self.highlights.len() + tags
    }
}

/// The bookmarks `drafts` are, each address once (one named again is counted in
/// `report.repeated`), and those skipped said in `report`.
pub(crate) fn keep(
    drafts: Vec<Draft>,
    (addresses, decoded): (Addresses, Decoded),
    report: &mut Report,
) -> Vec<ImportedBookmark> {
    let mut seen = HashSet::with_capacity(drafts.len());
    let mut kept = Vec::with_capacity(drafts.len());
    for draft in drafts {
        let texts = [&draft.href, &draft.title, &draft.note, &draft.highlights];
        let all_readable = texts.iter().all(|text| readable(text, decoded))
            && draft.tags.iter().all(|text| readable(text, decoded));
        if draft.unreadable || draft.folders.unreadable || !all_readable {
            report.skip(ColdStartWarningCode::Unreadable, &draft.href);
            continue;
        }
        let url = match reader_address(&draft.href, addresses) {
            Ok(url) => url,
            Err(code) => {
                report.skip(code, &draft.href);
                continue;
            }
        };
        if !seen.insert(url.to_string()) {
            report.repeated = report.repeated.saturating_add(1);
            continue;
        }
        let mut tags = Vec::new();
        push_tags(&mut tags, draft.tags.iter().map(String::as_str), MAX_TAGS);
        for tag in &draft.folders.tags {
            if tags.len() >= MAX_TAGS {
                break;
            }
            if !tags.contains(tag) {
                tags.push(tag.clone());
            }
        }
        let item = NewReaderItem {
            title: super::title_or_host(&draft.title, &url, TITLE_MAX_CHARS),
            excerpt: plain_line(&draft.note, EXCERPT_MAX_CHARS),
            content_markdown: noted(&draft.note, &draft.highlights),
            url: url.into(),
            tags,
            ..NewReaderItem::default()
        };
        kept.push(ImportedBookmark {
            item,
            saved_at: draft.saved_at,
            is_starred: draft.starred,
            is_archived: draft.archived,
        });
    }
    kept
}

/// What an export noted of a bookmark, as the text it is kept with until its page is
/// read: the note, then each passage of `highlights` (apart by an empty line) quoted,
/// all of it read as written. The passages are read one at a time, never held apart.
pub(crate) fn noted(note: &str, highlights: &str) -> String {
    let mut blocks = Vec::new();
    let note = plain_markdown(note, NOTE_MAX_CHARS);
    if !note.is_empty() {
        blocks.push(note);
    }
    let mut chars = blocks.first().map_or(0, |note| note.chars().count());
    let highlights = highlights.replace("\r\n", "\n");
    for passage in highlights.split("\n\n").map(str::trim) {
        // Each passage quoted takes five characters at least: none more fits.
        if chars + 5 > CONTENT_MAX_CHARS {
            break;
        }
        let quoted = plain_markdown(passage, QUOTE_MAX_CHARS);
        let length = quoted.chars().count() + 4;
        if quoted.is_empty() || chars + length > CONTENT_MAX_CHARS {
            continue;
        }
        chars += length;
        blocks.push(format!("> {quoted}"));
    }
    blocks.join("\n\n")
}
