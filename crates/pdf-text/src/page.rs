//! What an extraction gives back: the text of each page with its number.

use std::fmt;
use std::num::NonZeroU32;
use std::time::Duration;

use unicode_normalization::is_nfc;

use fvoci_confine::Death;

/// The number of a page as people count pages: the first is 1. Wave 25B keys
/// `library_pages` by it and Wave 28A cites it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PageNumber(NonZeroU32);

impl PageNumber {
    /// The number, from 1.
    #[must_use]
    pub fn get(self) -> u32 {
        self.0.get()
    }

    /// The page of `number`, unless it is zero.
    pub(crate) fn new(number: u32) -> Option<Self> {
        NonZeroU32::new(number).map(Self)
    }
}

impl fmt::Display for PageNumber {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(formatter)
    }
}

/// The text of one page, in Unicode NFC. It may be empty: a page of figures, or a
/// scanned page without a text layer.
#[derive(Clone, PartialEq, Eq)]
pub struct PageText {
    number: PageNumber,
    text: String,
}

impl PageText {
    /// The page's text, if it is in NFC: the type holds no other.
    pub(crate) fn new(number: PageNumber, text: String) -> Option<Self> {
        is_nfc(&text).then_some(Self { number, text })
    }

    /// A page the reader could not read: without text.
    pub(crate) fn unreadable(number: PageNumber) -> Self {
        Self {
            number,
            text: String::new(),
        }
    }

    /// Which page this is.
    #[must_use]
    pub fn number(&self) -> PageNumber {
        self.number
    }

    /// The page's text: lines end with `\n`, a blank line parts paragraphs, and runs
    /// of spaces are one space.
    #[must_use]
    pub fn text(&self) -> &str {
        &self.text
    }

    /// The page's text, owned.
    #[must_use]
    pub fn into_text(self) -> String {
        self.text
    }
}

impl fmt::Debug for PageText {
    // The text is a tenant's: a log of a value says how much there is, not what.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("PageText")
            .field("number", &self.number)
            .field("text_bytes", &self.text.len())
            .finish()
    }
}

/// Which limit left text out of an [`Extraction`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Truncation {
    /// The document has more pages than [`crate::Limits::pages`]; those after it were
    /// not read.
    Pages,
    /// The text of at least one page was longer than
    /// [`crate::Limits::page_text_bytes`] and was cut there.
    PageText,
    /// The text of the document reached [`crate::Limits::total_text_bytes`]; the page
    /// that reached it was cut and no page after it was read.
    TotalText,
    /// The child ended while it read the page after the last one given, as
    /// [`crate::ExtractError::Killed`] says: the pages it had written are kept, the
    /// rest are lost. A death before the first page is that error.
    Killed(Death),
    /// The wall clock ([`crate::Limits::wall_time`]) ran out while the child read the
    /// page after the last one given; it was killed, and the pages it had written are
    /// kept. Before the first page it is [`crate::ExtractError::TimedOut`].
    TimedOut(Duration),
}

impl fmt::Display for Truncation {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Pages => formatter.write_str("the limit of pages"),
            Self::PageText => formatter.write_str("the limit of text of a page"),
            Self::TotalText => formatter.write_str("the limit of text of the document"),
            Self::Killed(death) => write!(formatter, "the end of the reader: {death}"),
            Self::TimedOut(wall) => write!(formatter, "the wall time of {wall:?}"),
        }
    }
}

/// A limit at which the child stopped reading: what the end of its answer says, the
/// part of [`Truncation`] that the child itself can know.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LimitReached {
    Pages,
    PageText,
    TotalText,
}

impl From<LimitReached> for Truncation {
    fn from(limit: LimitReached) -> Self {
        match limit {
            LimitReached::Pages => Self::Pages,
            LimitReached::PageText => Self::PageText,
            LimitReached::TotalText => Self::TotalText,
        }
    }
}

/// The text of a PDF, page by page. Some page has text, or the reading stopped short
/// of the whole document (a limit, or a page that could not be read): a document read
/// to its end with no text on any page is [`crate::ExtractError::NoTextLayer`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Extraction {
    pages: Vec<PageText>,
    unreadable: Vec<PageNumber>,
    truncated: Option<Truncation>,
}

impl Extraction {
    /// The extraction of `pages`, which are numbered 1, 2, 3 and on; `None` if every
    /// page was read, to the end of the document, and none has text. Where the reading
    /// stopped short, an empty extraction keeps why.
    pub(crate) fn new(
        pages: Vec<PageText>,
        unreadable: Vec<PageNumber>,
        truncated: Option<Truncation>,
    ) -> Option<Self> {
        let read_whole = truncated.is_none() && unreadable.is_empty();
        let has_text = pages.iter().any(|page| !page.text.is_empty());
        (has_text || !read_whole).then_some(Self {
            pages,
            unreadable,
            truncated,
        })
    }

    /// Every page read, in order, numbered from 1 without a gap.
    #[must_use]
    pub fn pages(&self) -> &[PageText] {
        &self.pages
    }

    /// The pages, owned.
    #[must_use]
    pub fn into_pages(self) -> Vec<PageText> {
        self.pages
    }

    /// The pages the reader could not read, whose text is empty in [`Self::pages`]: a
    /// damaged content stream or font on one page leaves the others.
    #[must_use]
    pub fn unreadable(&self) -> &[PageNumber] {
        &self.unreadable
    }

    /// Which limit left text out, if one did.
    #[must_use]
    pub fn truncated(&self) -> Option<Truncation> {
        self.truncated
    }
}
