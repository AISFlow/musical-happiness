//! Paper RAG domain types: parsed identifiers (`Doi`, `ArxivId`), page ranges, visibility
//! and ingestion state types, bounded pure-Rust `.bib`/`.ris` parsing, and API wire shapes.

mod bibliography;
pub mod citekey;
pub mod export;
mod identifiers;
pub mod inline_citation;
pub mod passages;
mod wire;

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use thiserror::Error;
use unicode_normalization::UnicodeNormalization as _;

use crate::dav::library_item::{LIBRARY_KEY_MAX_CHARS, LibraryAuthor, ZoteroItemKey};

pub use self::bibliography::{
    BibRecord, BibliographyFormat, BibliographyParseError, CitekeyOrigin, MAX_BIBLIOGRAPHY_BYTES,
    MAX_BIBLIOGRAPHY_ENTRIES, MAX_ENDNOTE_XML_BYTES, ParsedBibEntry, bib_entries,
    detect_bibliography_format, parse_author_name, parse_bibliography, year_in,
};
pub use self::identifiers::{ArxivId, Doi, PaperIdentifier, ParsePaperIdentifierError};
pub use self::wire::{
    BatchVisibilityRequest, BatchVisibilityResponse, CreateCitationRequest,
    ImportBibliographyResponse, IngestIdentifierRequest, IngestIdentifierResponse,
    LibraryItemDetailView, LibraryItemListResponse, LibraryItemView, PaperBacklinkView,
    PaperBacklinksResponse, PaperCitationView, PaperPageView, PaperPagesResponse, PaperSearchHit,
    PaperSearchResponse, RekeyedItem, SnippetHighlight, UnsettledItem, VisibilityItemRef,
};

/// Maximum number of pages returned in a single `paper_read_pages` call.
pub const PAPER_READ_MAX_PAGES: u32 = 10;

/// Maximum total UTF-8 bytes returned by a single `paper_read_pages` call (32 KiB).
pub const PAPER_READ_MAX_BYTES: usize = 32 * 1024;

/// Highest valid 1-based page number stored in `library_pages` or cited in `paper_citations`.
pub const PAPER_MAX_PAGE_NUMBER: u32 = 100_000;

/// Maximum characters allowed in a citation quote (`paper_citations.quote`).
pub const CITATION_QUOTE_MAX_CHARS: usize = 2_000;

/// Maximum number of items accepted in one batch visibility update.
pub const VISIBILITY_BATCH_MAX_ITEMS: usize = 500;

/// Maximum hits returned by one paper search query.
pub const PAPER_SEARCH_MAX_LIMIT: usize = 50;

/// Default hits returned by a paper search query.
pub const PAPER_SEARCH_DEFAULT_LIMIT: usize = 20;

/// Maximum length of a paper search query in characters.
pub const PAPER_SEARCH_MAX_QUERY_CHARS: usize = 400;

/// Returns `true` if `name` is OS metadata junk (`._*`, `.DS_Store`, `Thumbs.db`,
/// `desktop.ini`, `__MACOSX`) that must never be extracted or indexed, whether uploaded
/// through a WebDAV mount or nested inside an archive.
#[must_use]
pub fn is_os_junk_filename(name: &str) -> bool {
    let base = name.rsplit('/').next().unwrap_or(name);
    base.starts_with("._")
        || base == ".DS_Store"
        || base.eq_ignore_ascii_case("thumbs.db")
        || base.eq_ignore_ascii_case("desktop.ini")
        || name.split('/').any(|seg| seg == "__MACOSX")
}

/// Validated inclusive 1-based page range (`from..=to`), capped at [`PAPER_READ_MAX_PAGES`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PageRange {
    from: u32,
    to: u32,
}

/// Error returned when parsing a [`PageRange`].
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum PageRangeError {
    /// Page numbers start at 1.
    #[error("page numbers must be between 1 and {PAPER_MAX_PAGE_NUMBER}")]
    OutOfBounds,
    /// `to` is smaller than `from`.
    #[error("ending page ({to}) must be greater than or equal to starting page ({from})")]
    Inverted {
        /// Starting page.
        from: u32,
        /// Ending page.
        to: u32,
    },
    /// The span exceeds [`PAPER_READ_MAX_PAGES`].
    #[error("cannot read more than {PAPER_READ_MAX_PAGES} pages per request (asked for {count})")]
    TooManyPages {
        /// Requested page count.
        count: u32,
    },
}

impl PageRange {
    /// Parses an inclusive 1-based page range bounded by [`PAPER_READ_MAX_PAGES`].
    ///
    /// # Errors
    ///
    /// Returns [`PageRangeError`] if bounds are invalid, inverted, or exceed 10 pages.
    pub fn new(from: u32, to: u32) -> Result<Self, PageRangeError> {
        if from == 0 || from > PAPER_MAX_PAGE_NUMBER || to == 0 || to > PAPER_MAX_PAGE_NUMBER {
            return Err(PageRangeError::OutOfBounds);
        }
        if to < from {
            return Err(PageRangeError::Inverted { from, to });
        }
        let count = to - from + 1;
        if count > PAPER_READ_MAX_PAGES {
            return Err(PageRangeError::TooManyPages { count });
        }
        Ok(Self { from, to })
    }

    /// Inclusive starting page number (1-based).
    #[must_use]
    pub const fn from_page(self) -> u32 {
        self.from
    }

    /// Inclusive ending page number (1-based).
    #[must_use]
    pub const fn to_page(self) -> u32 {
        self.to
    }
}

/// Scope filter for listing and searching library items.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, utoipa::ToSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum PaperScope {
    /// Both the caller's private/owned items and items shared with the workspace.
    #[default]
    All,
    /// Only items owned by the caller.
    Mine,
    /// Only items explicitly shared with the workspace.
    Shared,
}

/// Error returned when parsing a [`PaperScope`].
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("invalid library scope {0:?}: expected all, mine, or shared")]
pub struct ParsePaperScopeError(String);

impl FromStr for PaperScope {
    type Err = ParsePaperScopeError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "" | "all" => Ok(Self::All),
            "mine" => Ok(Self::Mine),
            "shared" => Ok(Self::Shared),
            other => Err(ParsePaperScopeError(other.to_owned())),
        }
    }
}

/// Wire visibility mode requested for a library item.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, utoipa::ToSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum PaperVisibilityKind {
    /// Private to the owner.
    #[default]
    Owner,
    /// Shared with a workspace in the same organization.
    Workspace,
}

/// Background extraction status for a library document.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, utoipa::ToSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum IngestStatus {
    /// No extraction job exists (metadata-only item or non-extractable file).
    #[default]
    None,
    /// Waiting to be claimed by an extraction worker.
    Pending,
    /// Currently being extracted under a worker lease.
    Running,
    /// Extracted and indexed in `library_pages`.
    Done,
    /// Skipped intentionally (see [`SkipReason`]).
    Skipped,
    /// Exhausted retries or refused as hostile/malformed.
    DeadLetter,
}

impl IngestStatus {
    /// Canonical database text representation.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Pending => "pending",
            Self::Running => "running",
            Self::Done => "done",
            Self::Skipped => "skipped",
            Self::DeadLetter => "dead_letter",
        }
    }
}

/// Error parsing [`IngestStatus`].
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("unknown ingest status {0:?}")]
pub struct ParseIngestStatusError(String);

impl FromStr for IngestStatus {
    type Err = ParseIngestStatusError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "none" => Ok(Self::None),
            "pending" => Ok(Self::Pending),
            "running" => Ok(Self::Running),
            "done" => Ok(Self::Done),
            "skipped" => Ok(Self::Skipped),
            "dead_letter" => Ok(Self::DeadLetter),
            other => Err(ParseIngestStatusError(other.to_owned())),
        }
    }
}

/// Recorded reason a document was skipped during extraction (no OCR).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum SkipReason {
    /// PDF requires a non-empty password.
    Encrypted,
    /// Every page was read and yielded no embedded text (scanned PDF; no OCR).
    ScannedNoText,
    /// File exceeded the PDF extraction byte ceiling.
    OverSize,
    /// File format is not supported for page extraction.
    UnsupportedFormat,
    /// OS metadata junk (`._*`, `.DS_Store`, `Thumbs.db`, `desktop.ini`).
    OsJunk,
    /// Zero-byte file.
    EmptyFile,
    /// File extension or archive entry claimed PDF without a valid PDF stream.
    NotAPdf,
    /// A Hangul document (`.hwp`, `.hwpx`, by its bytes) where the plan has no `can_use_hwp_rag`.
    PlanLimit,
}

impl SkipReason {
    /// Canonical database text value.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Encrypted => "encrypted",
            Self::ScannedNoText => "scanned_no_text",
            Self::OverSize => "over_size",
            Self::UnsupportedFormat => "unsupported_format",
            Self::OsJunk => "os_junk",
            Self::EmptyFile => "empty_file",
            Self::NotAPdf => "not_a_pdf",
            Self::PlanLimit => "plan_limit",
        }
    }
}

impl fmt::Display for SkipReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Error parsing [`SkipReason`].
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("unknown skip reason {0:?}")]
pub struct ParseSkipReasonError(String);

impl FromStr for SkipReason {
    type Err = ParseSkipReasonError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "encrypted" => Ok(Self::Encrypted),
            "scanned_no_text" => Ok(Self::ScannedNoText),
            "over_size" => Ok(Self::OverSize),
            "unsupported_format" => Ok(Self::UnsupportedFormat),
            "os_junk" => Ok(Self::OsJunk),
            "empty_file" => Ok(Self::EmptyFile),
            "not_a_pdf" => Ok(Self::NotAPdf),
            "plan_limit" => Ok(Self::PlanLimit),
            other => Err(ParseSkipReasonError(other.to_owned())),
        }
    }
}

/// Kind of workspace item that cites a paper (`paper_citations.target_kind`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum CitationTargetKind {
    /// Board card (`blocks.type = 'card'`, `containers.kind = 'board'`).
    Card,
    /// Wiki page (`blocks.type = 'page'`, `containers.kind = 'wiki'`).
    WikiPage,
}

impl CitationTargetKind {
    /// Canonical database text value.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Card => "card",
            Self::WikiPage => "wiki_page",
        }
    }
}

/// Error parsing [`CitationTargetKind`].
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("unknown citation target kind {0:?}")]
pub struct ParseCitationTargetKindError(String);

impl FromStr for CitationTargetKind {
    type Err = ParseCitationTargetKindError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "card" => Ok(Self::Card),
            "wiki_page" => Ok(Self::WikiPage),
            other => Err(ParseCitationTargetKindError(other.to_owned())),
        }
    }
}

/// Alphabet used for deterministic 8-character uppercase Zotero item keys (matches Zotero's
/// Base32-like key character set, subset of `^[A-Z0-9]{8}$`).
const ITEM_KEY_ALPHABET: &[u8; 32] = b"23456789ABCDEFGHIJKLMNPQRSTUVWXZ";

/// Derives a deterministic, valid 8-character [`ZoteroItemKey`] from a canonical seed
/// (such as a normalized DOI, arXiv ID, citekey, or WebDAV node UUID).
///
/// # Panics
///
/// Never panics: every byte is mapped into `ITEM_KEY_ALPHABET`, which contains only
/// uppercase ASCII letters and digits accepted by [`ZoteroItemKey::parse`].
#[must_use]
pub fn deterministic_item_key(seed: &str) -> ZoteroItemKey {
    let digest = Sha256::digest(seed.as_bytes());
    let mut out = String::with_capacity(8);
    for &byte in digest.iter().take(8) {
        let ch = ITEM_KEY_ALPHABET[usize::from(byte & 0x1f)];
        out.push(char::from(ch));
    }
    ZoteroItemKey::parse(&out).expect("ITEM_KEY_ALPHABET yields 8 uppercase ASCII alphanumerics")
}

/// Generates a deterministic initial Better-BibTeX-style citekey (`authorYYYYword`) from
/// bibliographic metadata, falling back to `fallback` when metadata is sparse.
#[must_use]
pub fn deterministic_citekey(
    authors: Option<&[LibraryAuthor]>,
    year: Option<i32>,
    title: Option<&str>,
    fallback: &str,
) -> String {
    let author_part = authors
        .and_then(|list| list.first())
        .and_then(|first| first.family.as_deref().or(first.literal.as_deref()))
        .map(slug_token)
        .filter(|s| !s.is_empty());
    let title_part = title
        .and_then(|t| {
            t.split(|c: char| !c.is_alphanumeric())
                .map(slug_token)
                .find(|w| {
                    let shortest = if w.is_ascii() { 3 } else { 2 };
                    w.chars().count() >= shortest && !is_title_stopword(w)
                })
        })
        .filter(|s| !s.is_empty());
    let mut key = String::new();
    if let Some(author) = author_part {
        key.push_str(&author);
    }
    if let Some(y) = year.filter(|y| (1000..=9999).contains(y)) {
        key.push_str(&y.to_string());
    }
    if let Some(word) = title_part {
        key.push_str(&word);
    }
    if key.is_empty() {
        key = fallback
            .nfc()
            .filter(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | ':'))
            .take(48)
            .collect();
    }
    if key.is_empty() {
        "paper".clone_into(&mut key);
    }
    key.chars().take(LIBRARY_KEY_MAX_CHARS).collect()
}

/// A token of a citekey: a Latin letter folded to ASCII (`Müller` gives `muller`), as
/// Better BibTeX does, and any other letter or digit kept (NFC), so that a Korean or
/// Chinese name or title gives a key of its own rather than none.
fn slug_token(raw: &str) -> String {
    raw.nfc()
        .filter(|c| c.is_alphanumeric())
        .flat_map(|c| {
            let base = std::iter::once(c).nfd().next().unwrap_or(c);
            if base.is_ascii_alphanumeric() {
                base
            } else {
                c
            }
            .to_lowercase()
        })
        .take(24)
        .collect()
}

fn is_title_stopword(word: &str) -> bool {
    matches!(
        word,
        "the" | "and" | "for" | "with" | "from" | "into" | "that" | "this" | "are" | "was"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn os_junk_filter_rejects_macos_and_windows_junk() {
        for junk in [
            "._paper.pdf",
            "folder/._paper.pdf",
            ".DS_Store",
            "a/b/.DS_Store",
            "Thumbs.db",
            "THUMBS.DB",
            "desktop.ini",
            "Desktop.INI",
            "__MACOSX/paper.pdf",
        ] {
            assert!(is_os_junk_filename(junk), "{junk}");
        }
        for clean in ["paper.pdf", "my_report.pdf", "ABCD2345.zip", "notes.txt"] {
            assert!(!is_os_junk_filename(clean), "{clean}");
        }
    }

    #[test]
    fn page_range_enforces_bounds_and_ten_page_cap() {
        let range = PageRange::new(1, 10).expect("10 pages");
        assert_eq!((range.from_page(), range.to_page()), (1, 10));
        assert!(matches!(
            PageRange::new(0, 1),
            Err(PageRangeError::OutOfBounds)
        ));
        assert!(matches!(
            PageRange::new(5, 4),
            Err(PageRangeError::Inverted { from: 5, to: 4 })
        ));
        assert!(matches!(
            PageRange::new(1, 11),
            Err(PageRangeError::TooManyPages { count: 11 })
        ));
    }

    #[test]
    fn deterministic_citekey_and_item_key_are_stable() {
        let authors = [LibraryAuthor {
            family: Some("Vaswani".to_owned()),
            given: Some("Ashish".to_owned()),
            literal: None,
        }];
        let key = deterministic_citekey(
            Some(&authors),
            Some(2017),
            Some("Attention Is All You Need"),
            "fallback",
        );
        assert_eq!(key, "vaswani2017attention");
        let item_key = deterministic_item_key("doi:10.1000/xyz");
        assert_eq!(item_key, deterministic_item_key("doi:10.1000/xyz"));
        assert_eq!(item_key.as_str().len(), 8);
    }
}
