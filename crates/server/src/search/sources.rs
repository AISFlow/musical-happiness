//! Where a search looks, read once from its `scope` and its `kind`: the cards, pages,
//! entries, units and trips of the workspace (by their own title and body and the files
//! they show, or by those files alone), the papers of its library, or both.

use fvoci_model::SearchKind;
use fvoci_model::search::SearchScope;

/// What of the blocks a search looks at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Blocks {
    /// Their own title and body, and the files they show; and the trips.
    OwnAndFiles,
    /// The files they show alone, by their names and their text.
    FilesOnly,
}

/// Where a search looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sources {
    /// What of the blocks it looks at, if any.
    pub(super) blocks: Option<Blocks>,
    /// The one kind of them it looks for, if one.
    pub(super) kind: Option<SearchKind>,
    /// Whether it looks at the papers of the library.
    pub(super) papers: bool,
}

/// A `scope` and a `kind` that say otherwise of each other: `boards` and `page`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("the scope {scope} holds no {kind}")]
pub struct ScopeHoldsNoKind {
    scope: SearchScope,
    kind: SearchKind,
}

impl Sources {
    /// Everywhere: the blocks of every kind, and the papers.
    pub const ALL: Self = Self {
        blocks: Some(Blocks::OwnAndFiles),
        kind: None,
        papers: true,
    };

    /// The blocks and the trips alone, of `kind` if one is given: no paper.
    #[must_use]
    pub const fn blocks(kind: Option<SearchKind>) -> Self {
        Self {
            blocks: Some(Blocks::OwnAndFiles),
            kind,
            papers: false,
        }
    }

    /// Where `scope` looks, for `kind` if one is given: `boards` for cards, `wikis` for
    /// pages, `papers` for papers alone, `files` for blocks by the files they show (of
    /// `kind`, if one, but no trip), and `all` everywhere (for `kind` alone, if one).
    ///
    /// # Errors
    ///
    /// A `kind` the scope does not hold.
    pub const fn new(
        scope: SearchScope,
        kind: Option<SearchKind>,
    ) -> Result<Self, ScopeHoldsNoKind> {
        match (scope, kind) {
            (SearchScope::All, None) => Ok(Self::ALL),
            (SearchScope::All, Some(_)) => Ok(Self::blocks(kind)),
            (SearchScope::Boards, None | Some(SearchKind::Card)) => {
                Ok(Self::blocks(Some(SearchKind::Card)))
            }
            (SearchScope::Wikis, None | Some(SearchKind::Page)) => {
                Ok(Self::blocks(Some(SearchKind::Page)))
            }
            (SearchScope::Papers, None) => Ok(Self {
                blocks: None,
                kind: None,
                papers: true,
            }),
            (SearchScope::Files, Some(SearchKind::Trip)) => Err(ScopeHoldsNoKind {
                scope,
                kind: SearchKind::Trip,
            }),
            (SearchScope::Files, _) => Ok(Self {
                blocks: Some(Blocks::FilesOnly),
                kind,
                papers: false,
            }),
            (SearchScope::Boards | SearchScope::Wikis | SearchScope::Papers, Some(kind)) => {
                Err(ScopeHoldsNoKind { scope, kind })
            }
        }
    }

    /// The same, without the papers: for who the papers are no source of a search.
    #[must_use]
    pub const fn without_papers(self) -> Self {
        Self {
            papers: false,
            ..self
        }
    }

    /// Whether it looks nowhere: a search of the papers alone, for who they are not one.
    #[must_use]
    pub const fn is_nowhere(self) -> bool {
        self.blocks.is_none() && !self.papers
    }

    /// Whether it may find a card by its number (`#12`): where it looks at the cards' own
    /// text.
    pub(super) fn finds_numbers(self) -> bool {
        self.blocks == Some(Blocks::OwnAndFiles)
            && self.kind.is_none_or(|kind| kind == SearchKind::Card)
    }

    /// Whether it looks at the trips.
    pub(super) fn finds_trips(self) -> bool {
        self.blocks == Some(Blocks::OwnAndFiles)
            && self.kind.is_none_or(|kind| kind == SearchKind::Trip)
    }

    /// Whether it looks at the cards, pages, entries and units.
    pub(super) fn finds_blocks(self) -> bool {
        self.blocks.is_some() && self.kind != Some(SearchKind::Trip)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_scope_reads_as_where_it_looks_and_refuses_a_kind_it_holds_not() {
        use SearchKind::{Card, Entry, Page, Trip, Unit};
        use SearchScope::{All, Boards, Files, Papers, Wikis};
        let papers_alone = Sources {
            blocks: None,
            kind: None,
            papers: true,
        };
        let files = |kind| Sources {
            blocks: Some(Blocks::FilesOnly),
            kind,
            papers: false,
        };
        let read = [
            ((All, None), Ok(Sources::ALL)),
            ((All, Some(Unit)), Ok(Sources::blocks(Some(Unit)))),
            ((Boards, None), Ok(Sources::blocks(Some(Card)))),
            ((Boards, Some(Card)), Ok(Sources::blocks(Some(Card)))),
            ((Wikis, None), Ok(Sources::blocks(Some(Page)))),
            ((Wikis, Some(Page)), Ok(Sources::blocks(Some(Page)))),
            ((Papers, None), Ok(papers_alone)),
            ((Files, None), Ok(files(None))),
            ((Files, Some(Entry)), Ok(files(Some(Entry)))),
        ];
        for ((scope, kind), sources) in read {
            assert_eq!(Sources::new(scope, kind), sources, "{scope} {kind:?}");
        }
        for (scope, kind) in [
            (Boards, Page),
            (Wikis, Card),
            (Papers, Card),
            (Papers, Trip),
            (Files, Trip),
        ] {
            assert_eq!(
                Sources::new(scope, Some(kind)),
                Err(ScopeHoldsNoKind { scope, kind }),
                "{scope} {kind}"
            );
        }
    }

    #[test]
    fn what_each_looks_at() {
        assert!(Sources::ALL.finds_numbers() && Sources::ALL.finds_trips());
        let files = Sources::new(SearchScope::Files, None).expect("files");
        assert!(!files.finds_numbers() && !files.finds_trips() && files.finds_blocks());
        let papers = Sources::new(SearchScope::Papers, None).expect("papers");
        assert!(!papers.finds_blocks() && !papers.is_nowhere());
        assert!(papers.without_papers().is_nowhere());
        let trips = Sources::blocks(Some(SearchKind::Trip));
        assert!(trips.finds_trips() && !trips.finds_blocks() && !trips.finds_numbers());
    }
}
