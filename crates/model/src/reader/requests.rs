//! The bodies a client sends to the reader, the filter of a list, and their checks.

use serde::Deserialize;

use super::{
    FEED_TITLE_MAX_CHARS, FOLDER_MAX_CHARS, HighlightColor, MAX_TAGS, NOTE_MAX_CHARS,
    QUOTE_MAX_CHARS, ReaderView, SEARCH_MAX_CHARS, SEARCH_MAX_WORDS, TAG_MAX_CHARS, URL_MAX_CHARS,
};
use crate::fsrs::FsrsCardKind;
use crate::is_id;
use crate::refusal::{RefusalReason, Refusals};
use crate::serde_util::BoundedString;

type ReaderTagSchema = BoundedString<TAG_MAX_CHARS>;

/// Asks to clip the page at an address.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ClipReaderUrl {
    /// The address of the page: `https` (or `http` where the server allows private
    /// addresses), at most 2048 characters, without credentials.
    #[schema(min_length = 1, max_length = 2048)]
    pub url: String,
    /// Tags of the item (at most 10, each at most 40 characters without spaces).
    #[serde(default)]
    #[schema(value_type = Vec<ReaderTagSchema>, max_items = 10, inline)]
    pub tags: Vec<String>,
}

impl ClipReaderUrl {
    /// The address, trimmed, and the tags, checked.
    ///
    /// # Errors
    ///
    /// Returns the refusals of an address that is none and of tags that are not.
    pub fn check(&self) -> Result<(String, Vec<String>), Refusals> {
        let mut refused = Refusals::new();
        let url = check_url(&self.url, "url", &mut refused);
        let tags = check_tags(&self.tags, "tags", &mut refused);
        refused.into_result().map(|()| (url, tags))
    }
}

/// Asks to subscribe to a feed.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CreateReaderFeed {
    /// The address of the feed (RSS 2.0 or Atom 1.0).
    #[schema(min_length = 1, max_length = 2048)]
    pub url: String,
    /// The folder to list it under (at most 60 characters); empty for none.
    #[serde(default)]
    #[schema(max_length = 60)]
    pub folder: String,
}

impl CreateReaderFeed {
    /// The address, trimmed, and the folder, checked.
    ///
    /// # Errors
    ///
    /// Returns the refusals of an address that is none and of a folder too long.
    pub fn check(&self) -> Result<(String, String), Refusals> {
        let mut refused = Refusals::new();
        let url = check_url(&self.url, "url", &mut refused);
        let folder = check_folder(&self.folder, &mut refused);
        refused.into_result().map(|()| (url, folder))
    }
}

/// Renames a feed or moves it to another folder.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PatchReaderFeed {
    /// Its new title (1 to 300 characters).
    #[serde(default)]
    #[schema(min_length = 1, max_length = 300)]
    pub title: Option<String>,
    /// Its new folder; empty for none.
    #[serde(default)]
    #[schema(max_length = 60)]
    pub folder: Option<String>,
}

impl PatchReaderFeed {
    /// The new title and folder, checked.
    ///
    /// # Errors
    ///
    /// Returns the refusals of a blank or long title and of a long folder.
    pub fn check(&self) -> Result<(Option<String>, Option<String>), Refusals> {
        let mut refused = Refusals::new();
        let title = self.title.as_deref().map(|raw| {
            let title = plain_line(raw, usize::MAX);
            if title.is_empty() {
                refused.refuse("title", RefusalReason::Required, "must not be blank");
            } else if title.chars().count() > FEED_TITLE_MAX_CHARS {
                refused.refuse("title", RefusalReason::TooLong, "at most 300 characters");
            }
            title
        });
        let folder = self
            .folder
            .as_deref()
            .map(|raw| check_folder(raw, &mut refused));
        refused.into_result().map(|()| (title, folder))
    }
}

/// Marks an item, or tags it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PatchReaderItem {
    /// Whether it was read.
    #[serde(default)]
    pub is_read: Option<bool>,
    /// Whether it is starred.
    #[serde(default)]
    pub is_starred: Option<bool>,
    /// Whether it is archived.
    #[serde(default)]
    pub is_archived: Option<bool>,
    /// Its tags, all of them.
    #[serde(default)]
    #[schema(value_type = Option<Vec<ReaderTagSchema>>, max_items = 10, inline)]
    pub tags: Option<Vec<String>>,
}

/// A checked change of an item.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ItemChange {
    /// Whether it was read.
    pub is_read: Option<bool>,
    /// Whether it is starred.
    pub is_starred: Option<bool>,
    /// Whether it is archived.
    pub is_archived: Option<bool>,
    /// Its tags.
    pub tags: Option<Vec<String>>,
}

impl PatchReaderItem {
    /// The change, its tags checked.
    ///
    /// # Errors
    ///
    /// Returns the refusals of tags that are not.
    pub fn check(&self) -> Result<ItemChange, Refusals> {
        let mut refused = Refusals::new();
        let tags = self
            .tags
            .as_deref()
            .map(|tags| check_tags(tags, "tags", &mut refused));
        refused.into_result().map(|()| ItemChange {
            is_read: self.is_read,
            is_starred: self.is_starred,
            is_archived: self.is_archived,
            tags,
        })
    }
}

/// Marks a passage of an item.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CreateReaderHighlight {
    /// The passage (1 to 4,000 characters).
    #[schema(min_length = 1, max_length = 4000)]
    pub quote_text: String,
    /// A note on it (at most 2,000 characters).
    #[serde(default)]
    #[schema(max_length = 2000)]
    pub note: String,
    /// Its color; yellow where none is given.
    #[serde(default)]
    pub color: Option<HighlightColor>,
    /// Where it begins in the text of the item as the reader shows it (the text of its
    /// rendered Markdown), in UTF-16 code units, as a browser's selection counts them.
    #[schema(maximum = 200_000)]
    pub start_offset: u32,
    /// Where it ends, past its last character; after `startOffset`, at most 200,000.
    #[schema(maximum = 200_000)]
    pub end_offset: u32,
}

/// A checked new highlight.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewHighlight {
    /// The passage.
    pub quote_text: String,
    /// The note.
    pub note: String,
    /// The color.
    pub color: HighlightColor,
    /// Where it begins.
    pub start_offset: u32,
    /// Where it ends.
    pub end_offset: u32,
}

impl CreateReaderHighlight {
    /// The highlight, checked.
    ///
    /// # Errors
    ///
    /// Returns the refusals of a blank or long passage, a long note and offsets that
    /// are out of order or past the longest text.
    pub fn check(&self) -> Result<NewHighlight, Refusals> {
        let mut refused = Refusals::new();
        let quote_text = check_text(&self.quote_text, "quoteText", QUOTE_MAX_CHARS, &mut refused);
        if quote_text.is_empty() {
            refused.refuse("quoteText", RefusalReason::Required, "must not be blank");
        }
        let note = check_text(&self.note, "note", NOTE_MAX_CHARS, &mut refused);
        if self.end_offset <= self.start_offset || self.end_offset > super::OFFSET_MAX_UTF16 {
            refused.refuse(
                "endOffset",
                RefusalReason::Invalid,
                "endOffset must be after startOffset and at most 200000",
            );
        }
        refused.into_result().map(|()| NewHighlight {
            quote_text,
            note,
            color: self.color.unwrap_or(HighlightColor::Yellow),
            start_offset: self.start_offset,
            end_offset: self.end_offset,
        })
    }
}

/// Changes the note or the color of a highlight.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PatchReaderHighlight {
    /// Its new note; empty for none.
    #[serde(default)]
    #[schema(max_length = 2000)]
    pub note: Option<String>,
    /// Its new color.
    #[serde(default)]
    pub color: Option<HighlightColor>,
}

/// A checked change of a highlight.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HighlightChange {
    /// The note.
    pub note: Option<String>,
    /// The color.
    pub color: Option<HighlightColor>,
}

impl PatchReaderHighlight {
    /// The change, checked.
    ///
    /// # Errors
    ///
    /// Returns the refusal of a long note.
    pub fn check(&self) -> Result<HighlightChange, Refusals> {
        let mut refused = Refusals::new();
        let note = self
            .note
            .as_deref()
            .map(|note| check_text(note, "note", NOTE_MAX_CHARS, &mut refused));
        refused.into_result().map(|()| HighlightChange {
            note,
            color: self.color,
        })
    }
}

/// Makes the caller's FSRS card of a highlight of theirs.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CreateHighlightCard {
    /// `qa` asks the note (or the item's title) and answers the passage; `cloze` hides
    /// the passage under the item's title.
    pub card_kind: FsrsCardKind,
    /// The front, instead of the one made of the highlight.
    #[serde(default)]
    #[schema(max_length = 10_000)]
    pub front: Option<String>,
    /// The back, instead of the one made of the highlight.
    #[serde(default)]
    #[schema(max_length = 10_000)]
    pub back: Option<String>,
    /// The deck (a course, wiki or board) to file the card under.
    #[serde(default)]
    pub deck_container_id: Option<String>,
}

/// Where a page of a list begins: after the item saved at `created_at` with `id`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReaderItemCursor {
    /// When the last item of the page before was saved, in milliseconds.
    pub created_at: i64,
    /// Its identifier.
    pub id: String,
}

impl ReaderItemCursor {
    /// The cursor as a client sends it back: `<createdAt>_<id>`.
    #[must_use]
    pub fn to_text(&self) -> String {
        format!("{}_{}", self.created_at, self.id)
    }

    /// The cursor of `text`, if it is one.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let (at, id) = text.split_once('_')?;
        let created_at = at.parse::<i64>().ok().filter(|at| *at >= 0)?;
        is_id(id).then(|| Self {
            created_at,
            id: id.to_owned(),
        })
    }
}

/// Which items a list asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReaderItemFilter {
    /// The view.
    pub view: ReaderView,
    /// Only the entries of this feed.
    pub feed_id: Option<String>,
    /// Only the items with this tag.
    pub tag: Option<String>,
    /// Only the items whose title, excerpt or text holds every one of these words.
    pub words: Vec<String>,
    /// Only the items not read.
    pub unread_only: bool,
    /// After this item.
    pub cursor: Option<ReaderItemCursor>,
    /// The most items of the page.
    pub limit: u32,
}

/// The words of what is searched for, each once.
///
/// # Errors
///
/// Returns the refusal of a search longer than 200 characters or of more than 8 words.
pub fn check_search(q: &str) -> Result<Vec<String>, Refusals> {
    let mut refused = Refusals::new();
    if q.chars().count() > SEARCH_MAX_CHARS {
        refused.refuse("q", RefusalReason::TooLong, "at most 200 characters");
    }
    let mut words: Vec<String> = Vec::new();
    for word in q.split_whitespace() {
        if !words.iter().any(|seen| seen == word) {
            words.push(word.to_owned());
        }
    }
    if words.len() > SEARCH_MAX_WORDS {
        refused.refuse("q", RefusalReason::TooLong, "at most 8 words");
    }
    refused.into_result().map(|()| words)
}

/// The tags, trimmed and each once.
pub fn check_tags(raw: &[String], field: &str, refused: &mut Refusals) -> Vec<String> {
    let mut tags: Vec<String> = Vec::with_capacity(raw.len().min(MAX_TAGS));
    for tag in raw {
        let tag = tag.trim();
        if tag.is_empty() {
            continue;
        }
        if tag.chars().count() > TAG_MAX_CHARS
            || tag.chars().any(|ch| ch.is_control() || ch.is_whitespace())
        {
            refused.refuse(
                field,
                RefusalReason::Invalid,
                "each tag is 1 to 40 characters without spaces",
            );
            return Vec::new();
        }
        if !tags.iter().any(|seen| seen == tag) {
            tags.push(tag.to_owned());
        }
    }
    if tags.len() > MAX_TAGS {
        refused.refuse(field, RefusalReason::TooLong, "at most 10 tags");
    }
    tags
}

/// A folder, on one line.
pub fn check_folder(raw: &str, refused: &mut Refusals) -> String {
    let folder = plain_line(raw, usize::MAX);
    if folder.chars().count() > FOLDER_MAX_CHARS {
        refused.refuse("folder", RefusalReason::TooLong, "at most 60 characters");
    }
    folder
}

/// `text` on one line: every run of white space and control characters one space,
/// trimmed, and cut to `most` characters.
#[must_use]
pub fn plain_line(text: &str, most: usize) -> String {
    let mut line = String::with_capacity(text.len().min(most.saturating_mul(4)));
    let mut count = 0;
    let words = text
        .split(|ch: char| ch.is_whitespace() || ch.is_control())
        .filter(|word| !word.is_empty());
    for word in words {
        let space = (!line.is_empty()).then_some(' ');
        for ch in space.into_iter().chain(word.chars()) {
            if count == most {
                line.truncate(line.trim_end().len());
                return line;
            }
            line.push(ch);
            count += 1;
        }
    }
    line
}

/// An address as sent: trimmed, at most 2048 characters, with no white space or
/// control character in it. What it may reach is the server's to say.
fn check_url(raw: &str, field: &str, refused: &mut Refusals) -> String {
    let url = raw.trim();
    if url.is_empty() {
        refused.refuse(field, RefusalReason::Required, "must not be blank");
    } else if url.chars().count() > URL_MAX_CHARS {
        refused.refuse(field, RefusalReason::TooLong, "at most 2048 characters");
    } else if url.chars().any(|ch| ch.is_whitespace() || ch.is_control()) {
        refused.refuse(
            field,
            RefusalReason::InvalidCharacters,
            "an address has no spaces or control characters",
        );
    }
    url.to_owned()
}

/// Text of several lines: no control character but line breaks and tabs, trimmed, at
/// most `most` characters.
fn check_text(raw: &str, field: &str, most: usize, refused: &mut Refusals) -> String {
    if raw
        .chars()
        .any(|ch| ch.is_control() && ch != '\n' && ch != '\t' && ch != '\r')
    {
        refused.refuse(
            field,
            RefusalReason::InvalidCharacters,
            "control characters other than line breaks and tabs are not allowed",
        );
        return String::new();
    }
    let text = raw.trim().replace("\r\n", "\n");
    if text.chars().count() > most {
        refused.refuse(
            field,
            RefusalReason::TooLong,
            format!("at most {most} characters"),
        );
    }
    text
}
