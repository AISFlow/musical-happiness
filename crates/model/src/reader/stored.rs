//! What the store is given and answers about the reader, besides the views a client
//! reads: what the server read of a page or a feed, and what a write did.

use super::{ReaderFeed, ReaderHighlight, ReaderItemDetail};
use crate::fsrs::FsrsCard;

/// What a feed of a workspace is to the store: its validators and when it was refreshed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FeedState {
    /// The feed.
    pub feed: ReaderFeed,
    /// The `ETag` of its last answer; empty for none.
    pub etag: String,
    /// The `Last-Modified` of its last answer; empty for none.
    pub last_modified: String,
}

/// An item as the server read it, to be kept.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NewReaderItem {
    /// Its address.
    pub url: String,
    /// The address the page names as its own; empty if none.
    pub canonical_url: String,
    /// Its title, not empty.
    pub title: String,
    /// The name of its site.
    pub site_name: String,
    /// Its author.
    pub author: String,
    /// Its first words.
    pub excerpt: String,
    /// Its Markdown snapshot.
    pub content_markdown: String,
    /// About how many minutes it takes to read.
    pub reading_minutes: u32,
    /// When it was published.
    pub published_at: Option<i64>,
    /// Its tags, checked.
    pub tags: Vec<String>,
}

/// What a feed said of itself when it was read.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FeedFetched {
    /// Its title.
    pub title: String,
    /// The address of its site.
    pub site_url: String,
    /// The `ETag` of the answer.
    pub etag: String,
    /// The `Last-Modified` of the answer.
    pub last_modified: String,
}

/// What a refresh of a feed brought.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FeedRead {
    /// The feed was read: what it said of itself, and its entries, the newest first.
    Fetched(FeedFetched, Vec<NewReaderItem>),
    /// The feed answered that it did not change.
    NotModified,
    /// The feed could not be read, for the reason of this code.
    Failed(&'static str),
}

/// A feed subscribed to: the feed, whether it is new, and how many entries were kept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Subscribed {
    /// The feed.
    pub feed: ReaderFeed,
    /// Whether the subscription is new: the workspace had none to its address.
    pub created: bool,
    /// How many of its entries were kept as new items.
    pub added: u32,
}

/// A clipped page kept: the item, and whether it is new.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Clipped {
    /// The item, with its snapshot.
    pub item: ReaderItemDetail,
    /// Whether it is new: the workspace kept none of its address.
    pub created: bool,
}

/// A highlight's card: the highlight naming it, the card, and whether it was made now.
#[derive(Debug, Clone, PartialEq)]
pub struct HighlightCarded {
    /// The highlight, naming the card.
    pub highlight: ReaderHighlight,
    /// The card.
    pub card: FsrsCard,
    /// Whether the card was made now.
    pub created: bool,
}
