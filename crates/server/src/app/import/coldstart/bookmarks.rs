//! Bookmarks in the Netscape format every browser exports (Chrome, Safari, Firefox,
//! Edge) and Raindrop does too, and in Pocket's HTML export: each `<A HREF>` a bookmark,
//! filed under the `<H3>` folders whose `<DL>` holds it, with a note in the `<DD>` after
//! it; Pocket's under `<h1>Unread</h1>` or `<h1>Read Archive</h1>`.
//!
//! The file is read by html5ever's tokenizer alone, with no tree: nothing it holds is
//! nested in memory. The folders open are a stack at most [`MOST_FOLDER_DEPTH`] high and
//! a count past it, each folder cut to its tag as its name is read; the bookmarks of a
//! folder share one [`FolderPath`]. The tokenizer is given the file a piece at a time
//! and none once the time to read it is up ([`READING_TIME`]): a tag made to cost the
//! square of its size costs that time. What the bookmarks read hold is counted as they
//! are read: past [`MOST_HELD_BYTES`], the rest are left out.

use std::borrow::Cow;
use std::cell::RefCell;
use std::fmt;
use std::rc::Rc;
use std::time::Instant;

use fvoci_model::reader::{IMPORT_MAX_BOOKMARKS, ImportedBookmark, MAX_TAGS};
use html5ever::tendril::StrTendril;
use html5ever::tokenizer::{
    BufferQueue, Tag, TagKind, Token, TokenSink, TokenSinkResult, Tokenizer, TokenizerOpts,
};

use super::super::held::Held;
use super::drafts::{Draft, FolderPath, MOST_HELD_BYTES, MOST_TEXT_CHARS, keep};
use super::{
    ColdStartWarningCode, Decoded, MOST_FOLDER_DEPTH, READING_TIME, Report, readable, saved_at,
    tag_of, tag_source,
};
use crate::egress::Addresses;

/// How much of a file the tokenizer is given at a time: the clock is read between.
const PIECE_BYTES: usize = 16 * 1024;

/// The bookmarks of a file, and what was skipped or noticed reading it.
#[derive(Debug, Default)]
pub(crate) struct Bookmarks {
    pub(crate) bookmarks: Vec<ImportedBookmark>,
    pub(crate) report: Report,
}

/// What reading one file may take: until when, and how many bytes of text its
/// bookmarks may hold.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Budget {
    pub(crate) ends: Instant,
    pub(crate) held_bytes: usize,
}

/// Why a file is not read as bookmarks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NotBookmarks {
    /// It is HTML with no `<A>` in it (an OPML file, a page).
    NoBookmark,
    /// It is a CSV whose first row names no column of addresses.
    NoAddressColumn,
}

impl fmt::Display for NotBookmarks {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NoBookmark => "it holds no bookmark (<A HREF>)",
            Self::NoAddressColumn => "its first row names no column of addresses (url)",
        })
    }
}

/// Whether `bytes` read as HTML: its first character, past white space and a byte order
/// mark, is `<`.
pub(crate) fn looks_like_html(bytes: &[u8]) -> bool {
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    bytes
        .iter()
        .find(|byte| !byte.is_ascii_whitespace())
        .is_some_and(|byte| *byte == b'<')
}

/// The bookmarks of the HTML export `bytes`, their addresses as `addresses` lets the
/// reader fetch, read for at most [`READING_TIME`].
///
/// # Errors
///
/// Returns [`NotBookmarks::NoBookmark`] for HTML with no `<A>` in it.
pub(crate) fn read(bytes: &[u8], addresses: Addresses) -> Result<Bookmarks, NotBookmarks> {
    read_until(bytes, addresses, Instant::now() + READING_TIME)
}

/// [`read`], stopping at `ends`: what was read by then is kept, and the rest is said to
/// be left unread.
///
/// # Errors
///
/// As [`read`].
pub(crate) fn read_until(
    bytes: &[u8],
    addresses: Addresses,
    ends: Instant,
) -> Result<Bookmarks, NotBookmarks> {
    let budget = Budget {
        ends,
        held_bytes: MOST_HELD_BYTES,
    };
    read_within(bytes, addresses, budget)
}

/// [`read`], within `budget`.
///
/// # Errors
///
/// As [`read`].
pub(crate) fn read_within(
    bytes: &[u8],
    addresses: Addresses,
    budget: Budget,
) -> Result<Bookmarks, NotBookmarks> {
    let (walk, decoded) = walk(bytes, budget);
    if walk.anchors == 0 {
        return Err(NotBookmarks::NoBookmark);
    }
    let mut report = walk.report;
    let bookmarks = keep(walk.drafts, (addresses, decoded), &mut report);
    Ok(Bookmarks { bookmarks, report })
}

/// The bytes of text the drafts of `bytes` held while it was read: as counted, and as
/// measured (a folder path shared by many once).
#[cfg(test)]
pub(crate) fn held_reading(bytes: &[u8], budget: Budget) -> (usize, usize) {
    let (walk, _) = walk(bytes, budget);
    let mut paths: Vec<*const FolderPath> = Vec::new();
    let mut measured = 0;
    for draft in &walk.drafts {
        measured += draft.bytes();
        if !paths.contains(&Rc::as_ptr(&draft.folders)) {
            paths.push(Rc::as_ptr(&draft.folders));
            measured += draft.folders.bytes();
        }
    }
    (walk.held.held(), measured)
}

/// Tokenizes `bytes` within `budget`: the walk it ends with, and how its text was decoded.
fn walk(bytes: &[u8], budget: Budget) -> (Walk, Decoded) {
    let (text, decoded) = match std::str::from_utf8(bytes) {
        Ok(text) => (Cow::Borrowed(text), Decoded::Exact),
        Err(_) => (String::from_utf8_lossy(bytes), Decoded::Lossy),
    };
    let walk = Walk {
        decoded,
        held: Held::new(budget.held_bytes),
        ..Walk::default()
    };
    let tokenizer = Tokenizer::new(
        Sink {
            walk: RefCell::new(walk),
        },
        TokenizerOpts::default(),
    );
    let queue = BufferQueue::default();
    let mut rest: &str = &text;
    let mut unfinished = false;
    while !rest.is_empty() {
        let mut cut = rest.len().min(PIECE_BYTES);
        while !rest.is_char_boundary(cut) {
            cut += 1;
        }
        queue.push_back(StrTendril::from_slice(&rest[..cut]));
        // The sink runs no script and names no encoding: the piece is read through.
        let _done = tokenizer.feed(&queue);
        rest = &rest[cut..];
        if !rest.is_empty() && Instant::now() >= budget.ends {
            unfinished = true;
            break;
        }
    }
    tokenizer.end();
    let mut walk = tokenizer.sink.walk.into_inner();
    // A file may end in the note of its last bookmark.
    walk.finish_note();
    if unfinished {
        walk.report.notice(ColdStartWarningCode::Unfinished);
    }
    (walk, decoded)
}

/// What the tokenizer gives its tokens to.
#[derive(Debug, Default)]
struct Sink {
    walk: RefCell<Walk>,
}

impl TokenSink for Sink {
    type Handle = ();

    fn process_token(&self, token: Token, _line: u64) -> TokenSinkResult<()> {
        let mut walk = self.walk.borrow_mut();
        match token {
            Token::TagToken(tag) if tag.kind == TagKind::StartTag => walk.open(&tag),
            Token::TagToken(tag) => walk.close(&tag.name),
            Token::CharacterTokens(text) => walk.text(&text),
            Token::NullCharacterToken => walk.null(),
            _ => {}
        }
        TokenSinkResult::Continue
    }
}

/// What text the walk is reading.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Reading {
    #[default]
    Nothing,
    /// A bookmark's title, in its `<A>`.
    Title,
    /// A folder's name, in its `<H3>`; a root folder of the browser's names no tag.
    Folder { root: bool },
    /// Pocket's heading of a list, in its `<H1>`.
    List,
    /// The note of the last bookmark, in the `<DD>` after it.
    Note,
}

/// A folder open, as its bookmarks are filed in it: its tag, cut when its name was read.
#[derive(Debug, Clone, Default)]
struct Folder {
    /// Its tag; `None` for a folder that names none.
    tag: Option<String>,
    /// Whether its name holds a character that was not UTF-8.
    unreadable: bool,
}

/// Where the reading of a file is.
#[derive(Debug, Default)]
struct Walk {
    drafts: Vec<Draft>,
    report: Report,
    decoded: Decoded,
    reading: Reading,
    text: String,
    /// How many characters `text` has.
    text_chars: usize,
    /// Whether the last of the file read was a bookmark: a `<DD>` after it is its note.
    after_bookmark: bool,
    /// How many `<A>` the file has, those left out too.
    anchors: usize,
    /// How many `<DL>` are open.
    depth: usize,
    /// The folder each `<DL>` open is, up to [`MOST_FOLDER_DEPTH`].
    folders: Vec<Folder>,
    /// The folder the last `<H3>` named, for the `<DL>` after it.
    named: Option<Folder>,
    /// The folders open as their bookmarks share them: made at the first bookmark after
    /// a `<DL>` opens or closes, never at each `<DL>`.
    path: Option<Rc<FolderPath>>,
    /// The bytes of text the drafts hold, their folder paths once each: once spent, no
    /// bookmark is read.
    held: Held,
    /// Whether Pocket's list being read is its archive.
    archived: bool,
}

impl Walk {
    fn open(&mut self, tag: &Tag) {
        // Markup inside a note (`<b>`, `<br>`) is its text; what files a bookmark ends it.
        if matches!(
            &*tag.name,
            "dl" | "dt" | "dd" | "h1" | "h3" | "a" | "li" | "ul" | "ol"
        ) {
            self.finish_note();
        }
        let after_bookmark = std::mem::take(&mut self.after_bookmark);
        match &*tag.name {
            "dl" => {
                self.depth += 1;
                if self.depth > MOST_FOLDER_DEPTH {
                    self.report.notice(ColdStartWarningCode::TooDeep);
                } else {
                    self.folders.push(self.named.take().unwrap_or_default());
                    self.path = None;
                }
                self.named = None;
            }
            "h3" => {
                let root = ["personal_toolbar_folder", "unfiled_bookmarks_folder"]
                    .iter()
                    .any(|flag| {
                        attribute(tag, flag).is_some_and(|on| on.eq_ignore_ascii_case("true"))
                    });
                self.start(Reading::Folder { root });
            }
            "h1" => self.start(Reading::List),
            "a" => self.start_bookmark(tag),
            "dd" if after_bookmark => self.start(Reading::Note),
            // What closes nothing between a bookmark and its note: `<DT><A>…</A><DD>`. In
            // a note, a line break or a paragraph parts its words.
            "p" | "br" | "dt" => {
                if self.reading == Reading::Note {
                    self.text("\n");
                }
                self.after_bookmark = after_bookmark;
            }
            _ => {}
        }
    }

    fn close(&mut self, name: &str) {
        match (name, self.reading) {
            ("a", Reading::Title) => {
                let title = std::mem::take(&mut self.text);
                self.text_chars = 0;
                self.reading = Reading::Nothing;
                if self.held.take(title.len()).is_err() {
                    self.drafts.pop();
                    self.leave_out();
                    return;
                }
                if let Some(draft) = self.drafts.last_mut() {
                    draft.title = title;
                }
                self.after_bookmark = true;
            }
            ("h3", Reading::Folder { root }) => {
                let name = std::mem::take(&mut self.text);
                self.text_chars = 0;
                self.named = Some(if root {
                    Folder::default()
                } else {
                    Folder {
                        tag: tag_of(&name),
                        unreadable: !readable(&name, self.decoded),
                    }
                });
                self.reading = Reading::Nothing;
            }
            ("h1", Reading::List) => {
                self.archived = self.text.to_lowercase().contains("archive");
                self.text.clear();
                self.text_chars = 0;
                self.reading = Reading::Nothing;
            }
            ("dl", _) => {
                self.finish_note();
                if self.depth > 0 && self.depth <= MOST_FOLDER_DEPTH {
                    self.folders.pop();
                    self.path = None;
                }
                self.depth = self.depth.saturating_sub(1);
            }
            _ => {}
        }
    }

    fn start(&mut self, reading: Reading) {
        self.reading = reading;
        self.text.clear();
        self.text_chars = 0;
    }

    fn start_bookmark(&mut self, tag: &Tag) {
        self.anchors += 1;
        if self.drafts.len() >= IMPORT_MAX_BOOKMARKS || self.held.is_spent() {
            self.leave_out();
            return;
        }
        let added = attribute(tag, "add_date").or_else(|| attribute(tag, "time_added"));
        let tags = attribute(tag, "tags").map_or_else(Vec::new, |tags| {
            tags.split(',')
                .map(|tag| tag_source(tag).to_owned())
                .take(MAX_TAGS * 2)
                .collect()
        });
        let (folders, new_path) = self.path();
        let draft = Draft {
            href: attribute(tag, "href").unwrap_or_default().to_owned(),
            saved_at: added.and_then(saved_at),
            tags,
            folders,
            archived: self.archived,
            ..Draft::default()
        };
        if self.held.take(draft.bytes() + new_path).is_err() {
            self.leave_out();
            return;
        }
        self.drafts.push(draft);
        self.start(Reading::Title);
    }

    /// The bookmark being read is left out: what it holds is past what the drafts may
    /// hold, or it is one past what an import keeps.
    fn leave_out(&mut self) {
        self.report.skipped = self.report.skipped.saturating_add(1);
        self.report.notice(ColdStartWarningCode::LeftOut);
        self.reading = Reading::Nothing;
    }

    /// The folders open, as the bookmarks in them share them, and the bytes they hold
    /// where this is their first bookmark (none where they are shared already).
    fn path(&mut self) -> (Rc<FolderPath>, usize) {
        if let Some(path) = &self.path {
            return (Rc::clone(path), 0);
        }
        let path = Rc::new(FolderPath {
            tags: self
                .folders
                .iter()
                .rev()
                .filter_map(|folder| folder.tag.clone())
                .collect(),
            unreadable: self.folders.iter().any(|folder| folder.unreadable),
        });
        self.path = Some(Rc::clone(&path));
        let bytes = path.bytes();
        (path, bytes)
    }

    fn text(&mut self, text: &str) {
        if self.reading == Reading::Nothing {
            return;
        }
        for ch in text
            .chars()
            .take(MOST_TEXT_CHARS.saturating_sub(self.text_chars))
        {
            self.text.push(ch);
            self.text_chars += 1;
        }
    }

    /// A U+0000 in the text being read: its bookmark is not kept.
    fn null(&mut self) {
        if matches!(self.reading, Reading::Title | Reading::Note)
            && let Some(draft) = self.drafts.last_mut()
        {
            draft.unreadable = true;
        }
    }

    /// Ends the note being read, if one is: the last bookmark's.
    fn finish_note(&mut self) {
        if self.reading != Reading::Note {
            return;
        }
        let note = std::mem::take(&mut self.text);
        self.text_chars = 0;
        self.reading = Reading::Nothing;
        let note = note.trim();
        if self.held.take(note.len()).is_err() {
            self.drafts.pop();
            self.leave_out();
            return;
        }
        if let Some(draft) = self.drafts.last_mut() {
            note.clone_into(&mut draft.note);
        }
    }
}

/// The value of the attribute `name` of `tag` (html5ever writes names in lower case).
fn attribute<'tag>(tag: &'tag Tag, name: &str) -> Option<&'tag str> {
    tag.attrs
        .iter()
        .find(|attribute| &*attribute.name.local == name)
        .map(|attribute| &*attribute.value)
}
