//! Bookmarks in the Netscape format every browser exports (Chrome, Safari, Firefox,
//! Edge) and Raindrop does too, and in Pocket's HTML export: each `<A HREF>` a bookmark,
//! filed under the `<H3>` folders whose `<DL>` holds it, with a note in the `<DD>` after
//! it; Pocket's under `<h1>Unread</h1>` or `<h1>Read Archive</h1>`.
//!
//! The file is read by html5ever's tokenizer alone, with no tree: nothing it holds is
//! nested in memory. The folders open are a stack at most [`MOST_FOLDER_DEPTH`] high and
//! a count past it. The tokenizer is given the file a piece at a time and none once the
//! time to read it is up ([`READING_TIME`]): a tag made to cost the square of its size
//! costs that time.
//!
//! What every export's bookmark becomes is here too ([`Draft`], [`keep`]): its address
//! checked as the reader checks one, its folders and tags its tags, and its note and
//! highlights the text it is kept with until its page is read.

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::HashSet;
use std::time::{Duration, Instant};

use fvoci_model::reader::{
    CONTENT_MAX_CHARS, EXCERPT_MAX_CHARS, IMPORT_MAX_BOOKMARKS, ImportedBookmark, MAX_TAGS,
    NOTE_MAX_CHARS, NewReaderItem, QUOTE_MAX_CHARS, TITLE_MAX_CHARS, plain_line,
};
use html5ever::tendril::StrTendril;
use html5ever::tokenizer::{
    BufferQueue, Tag, TagKind, Token, TokenSink, TokenSinkResult, Tokenizer, TokenizerOpts,
};

use super::super::super::reader::plain_markdown;
use super::{
    ColdStartWarningCode, Decoded, MOST_FOLDER_DEPTH, Report, push_tags, readable, reader_address,
    saved_at, title_or_host,
};
use crate::egress::Addresses;

/// How much of a file the tokenizer is given at a time: the clock is read between.
const PIECE_BYTES: usize = 16 * 1024;
/// The longest a file is read: what is not read by then is left out, and said so.
pub(crate) const READING_TIME: Duration = Duration::from_secs(3);
/// The most characters of a bookmark's text (title, note) held while it is read.
const MOST_TEXT_CHARS: usize = NOTE_MAX_CHARS * 5;

/// The bookmarks of a file, and what was skipped or noticed reading it.
#[derive(Debug, Default)]
pub(crate) struct Bookmarks {
    pub(crate) bookmarks: Vec<ImportedBookmark>,
    pub(crate) report: Report,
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
    /// The folders it is filed in, outermost first.
    pub(crate) folders: Vec<String>,
    pub(crate) note: String,
    pub(crate) highlights: Vec<String>,
    pub(crate) starred: bool,
    pub(crate) archived: bool,
    /// Whether a text of it holds U+0000 or a character that was not UTF-8.
    pub(crate) unreadable: bool,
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
pub(crate) fn read(bytes: &[u8], addresses: Addresses) -> Bookmarks {
    read_until(bytes, addresses, Instant::now() + READING_TIME)
}

/// [`read`], stopping at `ends`: what was read by then is kept, and the rest is said to
/// be left unread.
pub(crate) fn read_until(bytes: &[u8], addresses: Addresses, ends: Instant) -> Bookmarks {
    let (text, decoded) = match std::str::from_utf8(bytes) {
        Ok(text) => (Cow::Borrowed(text), Decoded::Exact),
        Err(_) => (String::from_utf8_lossy(bytes), Decoded::Lossy),
    };
    let tokenizer = Tokenizer::new(Sink::default(), TokenizerOpts::default());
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
        if !rest.is_empty() && Instant::now() >= ends {
            unfinished = true;
            break;
        }
    }
    tokenizer.end();
    let walk = tokenizer.sink.walk.into_inner();
    let mut report = walk.report;
    if unfinished {
        report.notice(ColdStartWarningCode::Unfinished);
    }
    let bookmarks = keep(walk.drafts, (addresses, decoded), &mut report);
    Bookmarks { bookmarks, report }
}

/// The bookmarks `drafts` are, each address once, and those skipped said in `report`.
pub(crate) fn keep(
    drafts: Vec<Draft>,
    (addresses, decoded): (Addresses, Decoded),
    report: &mut Report,
) -> Vec<ImportedBookmark> {
    let mut seen = HashSet::with_capacity(drafts.len());
    let mut kept = Vec::with_capacity(drafts.len());
    for draft in drafts {
        let texts = [&draft.href, &draft.title, &draft.note];
        let all_readable = texts.iter().all(|text| readable(text, decoded))
            && draft.highlights.iter().all(|text| readable(text, decoded))
            && draft
                .tags
                .iter()
                .chain(&draft.folders)
                .all(|text| readable(text, decoded));
        if draft.unreadable || !all_readable {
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
            continue;
        }
        let mut tags = Vec::new();
        push_tags(&mut tags, draft.tags.iter().map(String::as_str), MAX_TAGS);
        push_tags(
            &mut tags,
            draft.folders.iter().rev().map(String::as_str),
            MAX_TAGS,
        );
        let item = NewReaderItem {
            title: title_or_host(&draft.title, &url, TITLE_MAX_CHARS),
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
/// read: the note, then each highlight quoted, all of it read as written.
pub(crate) fn noted(note: &str, highlights: &[String]) -> String {
    let mut blocks = Vec::new();
    let note = plain_markdown(note, NOTE_MAX_CHARS);
    if !note.is_empty() {
        blocks.push(note);
    }
    let mut chars = blocks.first().map_or(0, |note| note.chars().count());
    for passage in highlights {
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

/// Where the reading of a file is.
#[derive(Debug, Default)]
struct Walk {
    drafts: Vec<Draft>,
    report: Report,
    reading: Reading,
    text: String,
    /// How many characters `text` has.
    text_chars: usize,
    /// Whether the last of the file read was a bookmark: a `<DD>` after it is its note.
    after_bookmark: bool,
    /// How many `<DL>` are open.
    depth: usize,
    /// The folder each `<DL>` open is, up to [`MOST_FOLDER_DEPTH`]; empty for none.
    folders: Vec<String>,
    /// The folder the last `<H3>` named, for the `<DL>` after it.
    named: Option<String>,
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
            // What closes nothing between a bookmark and its note: `<DT><A>…</A><DD>`.
            "p" | "br" | "dt" => self.after_bookmark = after_bookmark,
            _ => {}
        }
    }

    fn close(&mut self, name: &str) {
        match (name, self.reading) {
            ("a", Reading::Title) => {
                let title = std::mem::take(&mut self.text);
                self.text_chars = 0;
                if let Some(draft) = self.drafts.last_mut() {
                    draft.title = title;
                }
                self.reading = Reading::Nothing;
                self.after_bookmark = true;
            }
            ("h3", Reading::Folder { root }) => {
                let name = std::mem::take(&mut self.text);
                self.text_chars = 0;
                self.named = Some(if root { String::new() } else { name });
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
        if self.drafts.len() >= IMPORT_MAX_BOOKMARKS {
            self.report.skipped = self.report.skipped.saturating_add(1);
            self.report.notice(ColdStartWarningCode::LeftOut);
            self.reading = Reading::Nothing;
            return;
        }
        let added = attribute(tag, "add_date").or_else(|| attribute(tag, "time_added"));
        let tags = attribute(tag, "tags").map_or_else(Vec::new, |tags| {
            tags.split(',')
                .map(str::to_owned)
                .take(MAX_TAGS * 2)
                .collect()
        });
        self.drafts.push(Draft {
            href: attribute(tag, "href").unwrap_or_default().to_owned(),
            saved_at: added.and_then(saved_at),
            tags,
            folders: self
                .folders
                .iter()
                .filter(|name| !name.is_empty())
                .cloned()
                .collect(),
            archived: self.archived,
            ..Draft::default()
        });
        self.start(Reading::Title);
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
        if let Some(draft) = self.drafts.last_mut() {
            note.trim().clone_into(&mut draft.note);
        }
        self.reading = Reading::Nothing;
    }
}

/// The value of the attribute `name` of `tag` (html5ever writes names in lower case).
fn attribute<'tag>(tag: &'tag Tag, name: &str) -> Option<&'tag str> {
    tag.attrs
        .iter()
        .find(|attribute| &*attribute.name.local == name)
        .map(|attribute| &*attribute.value)
}
