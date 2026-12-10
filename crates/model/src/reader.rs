//! The reader of a workspace (`reader_feeds`, `reader_items`, `reader_highlights`): pages
//! clipped from their addresses and kept as Markdown, the entries of RSS 2.0 and Atom 1.0
//! feeds, the passages marked in them, and the bounds of all of it.
//!
//! What a page or a feed says is read by the server (`fvoci_server::app::reader`); here
//! are the shapes of what is stored and answered, and the checks of what a client sends.

mod imports;
mod requests;
mod stored;
#[cfg(test)]
mod tests;

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use thiserror::Error;

pub use self::imports::{
    IMPORT_MAX_BOOKMARKS, ImportKept, ImportedBookmark, ImportedFeed, SNAPSHOTS_AT_ONCE,
    SnapshotReaderItems,
};
pub use self::requests::{
    ClipReaderUrl, CreateHighlightCard, CreateReaderFeed, CreateReaderHighlight, HighlightChange,
    ItemChange, NewHighlight, PatchReaderFeed, PatchReaderHighlight, PatchReaderItem,
    ReaderItemCursor, ReaderItemFilter, check_folder, check_search, check_tags, plain_line,
};
pub use self::stored::{
    Clipped, FeedFetched, FeedRead, FeedState, HighlightCarded, NewReaderItem, Subscribed,
};
use crate::fsrs::FsrsCardView;

/// The most feeds a workspace subscribes to.
pub const MAX_FEEDS: u64 = 200;
/// The most items a workspace keeps, clipped and of feeds together.
pub const MAX_ITEMS: u64 = 20_000;
/// The most highlights one item has.
pub const MAX_HIGHLIGHTS_PER_ITEM: u64 = 500;
/// The most tags of an item.
pub const MAX_TAGS: usize = 10;
/// The most characters of a tag.
pub const TAG_MAX_CHARS: usize = 40;
/// The most characters of an address (`url`, `canonical_url`, `feed_url`, `site_url`).
pub const URL_MAX_CHARS: usize = 2048;
/// The most characters of an item's title.
pub const TITLE_MAX_CHARS: usize = 500;
/// The most characters of a feed's title.
pub const FEED_TITLE_MAX_CHARS: usize = 300;
/// The most characters of an item's site name and of its author.
pub const BYLINE_MAX_CHARS: usize = 200;
/// The most characters of an item's excerpt.
pub const EXCERPT_MAX_CHARS: usize = 1000;
/// The most characters of an item's Markdown snapshot: a longer page is cut.
pub const CONTENT_MAX_CHARS: usize = 100_000;
/// The furthest highlight offset in UTF-16 code units: twice [`CONTENT_MAX_CHARS`] so
/// non-BMP characters (each two UTF-16 code units in the DOM) near the end of an item fit.
pub const OFFSET_MAX_UTF16: u32 = 200_000;
/// The most characters of a feed's folder.
pub const FOLDER_MAX_CHARS: usize = 60;
/// The most characters of a highlighted passage.
pub const QUOTE_MAX_CHARS: usize = 4000;
/// The most characters of a highlight's note.
pub const NOTE_MAX_CHARS: usize = 2000;
/// The most entries of a feed one refresh keeps, the newest first.
pub const FEED_ENTRIES_PER_REFRESH: usize = 100;
/// How long after a refresh of a feed began another is not taken, in milliseconds.
pub const REFRESH_COOLDOWN_MS: i64 = 15 * 60 * 1000;
/// How long after a refresh of a feed began one asked by hand (`force`) is not taken.
pub const FORCE_REFRESH_COOLDOWN_MS: i64 = 60 * 1000;
/// The most items one page of a list has.
pub const MAX_PAGE_ITEMS: u32 = 100;
/// The items of a page of a list where none is asked for.
pub const DEFAULT_PAGE_ITEMS: u32 = 30;
/// The most characters of what is searched for (`q`).
pub const SEARCH_MAX_CHARS: usize = 200;
/// The most words of what is searched for.
pub const SEARCH_MAX_WORDS: usize = 8;

/// Defines a closed set of words: the enum, its wire form, and its parsing.
macro_rules! words {
    ($(#[$doc:meta])* $name:ident, $error:ident, $what:literal {
        $($(#[$vdoc:meta])* $variant:ident => $value:literal,)+
    }) => {
        $(#[$doc])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, utoipa::ToSchema)]
        #[serde(rename_all = "lowercase")]
        pub enum $name {
            $($(#[$vdoc])* $variant,)+
        }

        impl $name {
            /// The wire and database form.
            #[must_use]
            pub const fn as_str(self) -> &'static str {
                match self {
                    $(Self::$variant => $value,)+
                }
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(self.as_str())
            }
        }

        #[doc = concat!("A word that is no ", $what, ".")]
        #[derive(Debug, Clone, PartialEq, Eq, Error)]
        #[error("{0:?} is no {what}", what = $what)]
        pub struct $error(pub String);

        impl FromStr for $name {
            type Err = $error;

            fn from_str(text: &str) -> Result<Self, Self::Err> {
                match text {
                    $($value => Ok(Self::$variant),)+
                    other => Err($error(other.to_owned())),
                }
            }
        }
    };
}

words!(
    /// Where an item came from.
    ReaderSourceKind, ParseReaderSourceKindError, "reader source kind" {
        /// A page clipped from its address.
        Clip => "clip",
        /// An entry of a feed.
        Rss => "rss",
    }
);

words!(
    /// The color of a highlight.
    HighlightColor, ParseHighlightColorError, "highlight color" {
        /// Yellow, the default.
        Yellow => "yellow",
        /// Green.
        Green => "green",
        /// Blue.
        Blue => "blue",
        /// Pink.
        Pink => "pink",
    }
);

words!(
    /// Which items a list shows.
    ReaderView, ParseReaderViewError, "reader view (inbox, starred, archive or all)" {
        /// What is not archived: the inbox.
        Inbox => "inbox",
        /// What is starred, archived or not.
        Starred => "starred",
        /// What is archived.
        Archive => "archive",
        /// Everything.
        All => "all",
    }
);

/// How a refresh of a feed ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ReaderRefreshOutcome {
    /// The feed was read and its new entries kept.
    Refreshed,
    /// The feed answered that it did not change.
    NotModified,
    /// A refresh began within the cooldown: nothing was asked.
    CoolingDown,
    /// The feed could not be read; `lastError` says why.
    Failed,
}

/// A feed a workspace subscribes to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ReaderFeed {
    /// Its identifier.
    pub id: String,
    /// Its workspace.
    pub workspace_id: String,
    /// Who subscribed to it; `null` once their account is gone.
    pub created_by: Option<String>,
    /// Its title, as the feed names itself or as renamed.
    pub title: String,
    /// The address of the feed.
    pub feed_url: String,
    /// The address of the site the feed is of; empty if it names none.
    pub site_url: String,
    /// The folder it is listed under; empty for none.
    pub folder: String,
    /// When it was last read with success.
    pub last_fetched_at: Option<i64>,
    /// The code of the last refresh that failed (`refused`, `unreachable`, `timeout`,
    /// `http_<status>`, `too_large`, `not_a_feed`, `item_limit`); empty after one that
    /// did not.
    pub last_error: String,
    /// Its items not read yet.
    pub unread_count: u64,
    /// When it was subscribed to.
    pub created_at: i64,
    /// When it last changed.
    pub updated_at: i64,
}

/// What the reader of a workspace counts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ReaderCounts {
    /// Items not archived and not read.
    pub inbox_unread: u64,
    /// Items not archived.
    pub inbox: u64,
    /// Items starred.
    pub starred: u64,
    /// Items archived.
    pub archived: u64,
    /// Every item.
    pub total: u64,
}

/// The feeds of a workspace and what its reader counts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ReaderFeedList {
    /// The feeds, by folder and title.
    pub feeds: Vec<ReaderFeed>,
    /// The counts of the items.
    pub counts: ReaderCounts,
    /// The most feeds the workspace subscribes to.
    pub feed_limit: u64,
    /// The most items the workspace keeps.
    pub item_limit: u64,
}

/// An item of the reader, without its snapshot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ReaderItem {
    /// Its identifier.
    pub id: String,
    /// Its workspace.
    pub workspace_id: String,
    /// The feed it is an entry of, while the workspace subscribes to it.
    pub feed_id: Option<String>,
    /// Who saved it (a feed's entry: who subscribed); `null` once their account is gone.
    pub saved_by: Option<String>,
    /// Where it came from.
    pub source_kind: ReaderSourceKind,
    /// Its address, as asked for (a feed's entry: as the feed links it).
    pub url: String,
    /// The address the page names as its own; empty if none.
    pub canonical_url: String,
    /// Its title.
    pub title: String,
    /// The name of its site; empty if unknown.
    pub site_name: String,
    /// Its author; empty if unknown.
    pub author: String,
    /// Its first words, plain text.
    pub excerpt: String,
    /// About how many minutes it takes to read.
    pub reading_minutes: u32,
    /// When it was published, if it says.
    pub published_at: Option<i64>,
    /// Whether it was read.
    pub is_read: bool,
    /// Whether it is starred.
    pub is_starred: bool,
    /// Whether it is archived.
    pub is_archived: bool,
    /// Its tags.
    pub tags: Vec<String>,
    /// How many highlights it has.
    pub highlight_count: u64,
    /// When it was saved.
    pub created_at: i64,
    /// When it last changed.
    pub updated_at: i64,
}

/// A page of a list of items, the newest saved first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ReaderItemPage {
    /// The items.
    pub items: Vec<ReaderItem>,
    /// What to ask for the next page with (`cursor`); `null` after the last.
    pub next_cursor: Option<String>,
}

/// A highlight of an item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ReaderHighlight {
    /// Its identifier.
    pub id: String,
    /// Its item.
    pub item_id: String,
    /// Who marked it.
    pub created_by: String,
    /// Whether the caller marked it: only its author changes it or makes a card of it.
    pub mine: bool,
    /// The passage.
    pub quote_text: String,
    /// The note on it; empty for none.
    pub note: String,
    /// Its color.
    pub color: HighlightColor,
    /// Where the passage begins in the text of the item as the reader shows it, in UTF-16
    /// code units (`CreateReaderHighlight`).
    pub start_offset: u32,
    /// Where it ends, past its last character.
    pub end_offset: u32,
    /// The caller's FSRS card made from it; `null` for none, and always for a
    /// highlight of somebody else.
    pub fsrs_card_id: Option<String>,
    /// When it was made.
    pub created_at: i64,
    /// When it last changed.
    pub updated_at: i64,
}

/// An item with its snapshot and its highlights.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ReaderItemDetail {
    /// The item.
    pub item: ReaderItem,
    /// The page as it was read, Markdown without HTML: links and images are `http(s)`.
    pub content_markdown: String,
    /// Its highlights, in the order of the text.
    pub highlights: Vec<ReaderHighlight>,
}

/// What a refresh of a feed did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ReaderRefresh {
    /// The feed after it.
    pub feed: ReaderFeed,
    /// How it ended.
    pub outcome: ReaderRefreshOutcome,
    /// How many entries were kept as new items.
    pub added: u32,
}

/// What a refresh of the feeds that were due did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ReaderRefreshAll {
    /// The refreshes, one for each feed that was due and taken.
    pub refreshed: Vec<ReaderRefresh>,
    /// How many feeds are due still: asked again, the next of them are taken.
    pub remaining: u64,
}

/// A highlight and the caller's FSRS card made from it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ReaderHighlightCard {
    /// The highlight, naming the card.
    pub highlight: ReaderHighlight,
    /// The card.
    pub card: FsrsCardView,
    /// Whether the card was made now, rather than made before.
    pub created: bool,
}
