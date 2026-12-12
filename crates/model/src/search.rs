//! What a search of the bodies answers with.

pub mod embedding;

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::{BlockType, ContainerKind};

/// The kind of thing a search finds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum SearchKind {
    /// A card of a board.
    Card,
    /// A page of a wiki.
    Page,
    /// An entry of a diary: found by its writer alone, whose own space the diary is in.
    Entry,
    /// A unit of a course.
    Unit,
    /// A trip container, stop, or booking.
    Trip,
    /// An entry of a journal.
    #[serde(rename = "journal_entry")]
    JournalEntry,
}

impl SearchKind {
    /// Every kind there is.
    pub const ALL: [Self; 6] = [
        Self::Card,
        Self::Page,
        Self::Entry,
        Self::Unit,
        Self::Trip,
        Self::JournalEntry,
    ];

    /// Kinds backed by rows in the `blocks` table.
    pub const BLOCK_KINDS: [Self; 5] = [
        Self::Card,
        Self::Page,
        Self::Entry,
        Self::Unit,
        Self::JournalEntry,
    ];

    /// The kind of thing a block of this type is to a search; `None` for a block a
    /// search never finds: a view, a comment, an attachment, a chapter.
    #[must_use]
    pub fn of_block(block_type: &BlockType) -> Option<Self> {
        match block_type {
            BlockType::Card => Some(Self::Card),
            BlockType::Page => Some(Self::Page),
            BlockType::Entry => Some(Self::Entry),
            BlockType::Unit => Some(Self::Unit),
            BlockType::JournalEntry => Some(Self::JournalEntry),
            _ => None,
        }
    }

    /// The type of the blocks that are of this kind; `None` for non-block kinds (`Trip`).
    #[must_use]
    pub fn block_type(self) -> Option<BlockType> {
        match self {
            Self::Card => Some(BlockType::Card),
            Self::Page => Some(BlockType::Page),
            Self::Entry => Some(BlockType::Entry),
            Self::Unit => Some(BlockType::Unit),
            Self::JournalEntry => Some(BlockType::JournalEntry),
            Self::Trip => None,
        }
    }

    /// The word of the kind, as the API and the index write it.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Card => "card",
            Self::Page => "page",
            Self::Entry => "entry",
            Self::Unit => "unit",
            Self::Trip => "trip",
            Self::JournalEntry => "journal_entry",
        }
    }
}

impl fmt::Display for SearchKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A word that names no kind of thing a search finds.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0:?} is no kind a search finds")]
pub struct UnknownSearchKind(String);

impl FromStr for SearchKind {
    type Err = UnknownSearchKind;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|kind| kind.as_str() == text)
            .ok_or_else(|| UnknownSearchKind(text.to_owned()))
    }
}

/// What a hit is: a kind of thing in a container ([`SearchKind`]), or a paper of the
/// library.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum HitKind {
    /// A card of a board.
    Card,
    /// A page of a wiki.
    Page,
    /// An entry of a diary.
    Entry,
    /// A unit of a course.
    Unit,
    /// A trip container, stop, or booking.
    Trip,
    /// An entry of a journal.
    #[serde(rename = "journal_entry")]
    JournalEntry,
    /// A paper of the library, at the page that matched best.
    Paper,
}

impl From<SearchKind> for HitKind {
    fn from(kind: SearchKind) -> Self {
        match kind {
            SearchKind::Card => Self::Card,
            SearchKind::Page => Self::Page,
            SearchKind::Entry => Self::Entry,
            SearchKind::Unit => Self::Unit,
            SearchKind::Trip => Self::Trip,
            SearchKind::JournalEntry => Self::JournalEntry,
        }
    }
}

/// Where a search looks.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, utoipa::ToSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum SearchScope {
    /// Everywhere: what is in the containers, and the papers.
    #[default]
    All,
    /// The cards of the boards.
    Boards,
    /// The pages of the wikis.
    Wikis,
    /// The papers of the library.
    Papers,
    /// The cards, pages, entries, journal entries and units by the files they show alone.
    Files,
}

impl SearchScope {
    /// Every scope there is.
    pub const ALL: [Self; 5] = [
        Self::All,
        Self::Boards,
        Self::Wikis,
        Self::Papers,
        Self::Files,
    ];

    /// The word of the scope, as the API writes it.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Boards => "boards",
            Self::Wikis => "wikis",
            Self::Papers => "papers",
            Self::Files => "files",
        }
    }
}

impl fmt::Display for SearchScope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A word that names no scope of a search.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0:?} is no scope a search looks in")]
pub struct UnknownSearchScope(String);

impl FromStr for SearchScope {
    type Err = UnknownSearchScope;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|scope| scope.as_str() == text)
            .ok_or_else(|| UnknownSearchScope(text.to_owned()))
    }
}

/// How the library opens a paper a search found: by its item, where it is one, else by
/// its file.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PaperPlace {
    /// Whose library item it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner_id: Option<String>,
    /// The library of the item.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub library_id: Option<String>,
    /// The 8-character key of the item.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item_key: Option<String>,
    /// The file of the paper.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dav_node_id: Option<String>,
}

/// The day of a trip a note found is: what a reader's language names it by when it has no
/// title, as the trip's screen names it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SearchTripDay {
    /// Its place among the trip's days in their order, from 1.
    #[schema(minimum = 1)]
    pub place: u32,
    /// Its day (`2026-07-10`), if it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub date: Option<String>,
    /// The trip's first day, if the trip has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub trip_start: Option<String>,
}

/// A stretch of a snippet: text as it is in the body, never markup.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SnippetPart {
    /// The text of the stretch.
    pub text: String,
    /// Whether the stretch is what the search matched.
    pub matched: bool,
}

/// One thing a search found: the user reads it now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SearchHit {
    /// The identifier of the card, the page, the entry or the unit; of a paper, its file,
    /// or its item in its library (`{libraryId}/{itemKey}`) where it has no file.
    pub id: String,
    /// What it is.
    pub kind: HitKind,
    /// The identifier of the board, wiki, diary or course the match is in; absent for a
    /// paper.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub container_id: Option<String>,
    /// What its container is: a board, a wiki, a diary or a course; absent for a paper.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub container_kind: Option<ContainerKind>,
    /// The title of the board, wiki, diary or course the match is in; empty if untitled,
    /// and for a paper.
    #[serde(default)]
    pub container_title: String,
    /// Its title as it is now; of an entry, its day (`2026-11-21`).
    pub title: String,
    /// A card's number on its board, as `Card.number` gives it; absent for a page.
    #[schema(minimum = 1)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub number: Option<u32>,
    /// Project unique card ID (`PREFIX-12`), present when the board configures `cardIdPrefix`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub card_key: Option<String>,
    /// The page of a paper the match is on, from 1; absent where its title or its
    /// authors matched, and for what is no paper.
    #[schema(minimum = 1)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<u32>,
    /// The name of the file a card, a page, an entry or a unit shows whose name or text
    /// matched, where its own title and body did not.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    /// How the library opens a paper; absent for what is no paper.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paper: Option<PaperPlace>,
    /// The day of its trip a note of a trip's days is; absent for what is no such note.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trip_day: Option<SearchTripDay>,
    /// A piece of its body around what matched, in stretches that follow one
    /// another; empty where the body has changed since it was indexed, or has nothing
    /// to show.
    pub snippet: Vec<SnippetPart>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_kind_is_listed_and_reads_back() {
        for kind in SearchKind::ALL {
            // A new kind is added to `ALL` too: the store reads the blocks of its kinds.
            match kind {
                SearchKind::Card
                | SearchKind::Page
                | SearchKind::Entry
                | SearchKind::Unit
                | SearchKind::JournalEntry => {
                    let block_type = kind.block_type().expect("block-backed kind");
                    assert_eq!(
                        SearchKind::of_block(&block_type),
                        Some(kind),
                        "round-trip {kind:?}"
                    );
                }
                SearchKind::Trip => {
                    assert_eq!(kind.block_type(), None, "trip is not backed by blocks");
                }
            }
            assert_eq!(kind.as_str().parse(), Ok(kind), "parse {kind:?}");
        }
        assert_eq!(SearchKind::of_block(&BlockType::Comment), None);
        assert!("comment".parse::<SearchKind>().is_err());
    }

    #[test]
    fn every_scope_reads_back_and_a_kind_is_the_hit_kind_of_its_word() {
        for scope in SearchScope::ALL {
            assert_eq!(scope.as_str().parse(), Ok(scope), "{scope}");
        }
        assert!("everything".parse::<SearchScope>().is_err());
        assert_eq!(SearchScope::default(), SearchScope::All);
        for kind in SearchKind::ALL {
            let hit = serde_json::to_value(HitKind::from(kind)).expect("a hit kind");
            assert_eq!(hit, kind.as_str(), "{kind}");
        }
    }
}
