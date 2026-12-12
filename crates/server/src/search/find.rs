//! A search of a workspace's bodies and its papers, and the check of what the database
//! answers.

use std::collections::{HashMap, HashSet};

use fvoci_model::search::HitKind;
use fvoci_model::{ContainerKind, PublicContainers, SearchHit, SearchKind, SnippetPart};
use fvoci_store::SearchDocument;
use tokio::time::Instant;
use unicode_normalization::UnicodeNormalization as _;

use super::card_key::{prepare_key_search, prepend_unique};
use super::database::MAX_BOUND_CONTAINERS;
use super::fuse::{RRF_K, fuse};
use super::hybrid::{Found, Near};
use super::query::{Containers, card_number_query};
use super::sources::Sources;
use crate::app::App;
use crate::error::{AppError, Reason};
use crate::metrics::SearchAsked;

/// The most hits a search answers with.
pub const MAX_LIMIT: usize = 50;
/// The most characters a search takes.
pub const MAX_TEXT_CHARS: usize = 200;

/// How many times the documents a search answers with a page asks for, where the
/// request lists the user's containers and where it cannot: the check below drops few
/// of the first, and may drop most of the second.
pub(super) const ASKED_FOR_LISTED: usize = 2;
/// See [`ASKED_FOR_LISTED`].
pub(super) const ASKED_FOR_ALL: usize = 5;

/// What a search asks for: words, where to look, and at most so many.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asked {
    pub(super) text: String,
    pub(super) sources: Sources,
    pub(super) limit: usize,
    /// The one container searched, of those the user reads; all of them if none.
    pub(super) within: Option<String>,
}

/// What of a search's parameters is out of bounds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum AskedError {
    /// The words are more than [`MAX_TEXT_CHARS`] characters.
    #[error("the words are more than {MAX_TEXT_CHARS} characters")]
    TextTooLong,
    /// The number of hits is none, or more than [`MAX_LIMIT`].
    #[error("the number of hits is from 1 to {MAX_LIMIT}")]
    LimitOutOfRange,
}

impl Asked {
    /// A search for `text` in `sources`, answering at most `limit` hits.
    ///
    /// # Errors
    ///
    /// Returns which of the two is out of bounds: more than [`MAX_TEXT_CHARS`]
    /// characters, or a limit that is not from 1 to [`MAX_LIMIT`].
    pub fn new(text: &str, sources: Sources, limit: usize) -> Result<Self, AskedError> {
        let text = text.trim();
        // Cut first: what is past the bound typed decomposed (each character of a text
        // made uniform is at most four as typed) is refused before it is made uniform,
        // so that a paste of any length costs what one of the bound costs.
        if text.chars().nth(MAX_TEXT_CHARS * 4).is_some() {
            return Err(AskedError::TextTooLong);
        }
        let text: String = text.nfc().collect();
        if text.chars().count() > MAX_TEXT_CHARS {
            return Err(AskedError::TextTooLong);
        }
        if !(1..=MAX_LIMIT).contains(&limit) {
            return Err(AskedError::LimitOutOfRange);
        }
        Ok(Self {
            text,
            sources,
            limit,
            within: None,
        })
    }

    /// The same search of the container `container_id` alone, if the user reads it:
    /// the `limit` is of its hits, and a container the user does not read has none.
    #[must_use]
    pub fn within(self, container_id: &str) -> Self {
        Self {
            within: Some(container_id.to_owned()),
            ..self
        }
    }

    /// If the query is `#12` (or `#0012` normalized to `12`) and the search looks at the
    /// cards' own text ([`Sources::finds_numbers`]), returns that positive number.
    pub(super) fn card_number(&self) -> Option<u32> {
        if !self.sources.finds_numbers() {
            return None;
        }
        card_number_query(&self.text)
    }
}

/// The 503 of a search that was not answered in time.
pub(crate) fn unavailable() -> AppError {
    AppError::service_unavailable("the search is not available for now")
        .with_reason(Reason::SearchUnavailable)
}

/// The containers of a workspace a user reads: those a search of blocks names, and the
/// trips, which are searched apart.
#[derive(Debug, Default)]
struct Readable {
    theirs: HashSet<String>,
    trips: Vec<String>,
    /// The number a `#PREFIX-N` query asks for on the boards of that prefix.
    number_override: Option<u32>,
    /// The cards a bare `PREFIX-N` names, answered before what the words find.
    leading: Vec<SearchHit>,
}

impl App {
    /// Finds the cards and the pages of a workspace whose title or body holds the
    /// words asked for, among those the user reads, and the papers of its library the
    /// user reads where the search looks at them ([`Sources`]), the best match first.
    /// For a handle of the workspace ([`App::in_workspace`]) that reaches the kinds of
    /// container to search ([`App::reaching`]): one that reaches boards alone finds no
    /// page. The user reads what is on the boards and in the wikis they have a role on,
    /// their own or a team's, and in the open boards and open wikis of a workspace they
    /// work in, joined or not.
    ///
    /// The search is one of the user's allowance, and has one time, whatever it looks
    /// at: the blocks and the papers are asked at once, each by that time, and their
    /// two lists join by their ranks (`fuse`). The database is asked what matches
    /// (`search::database`); every card and page it answers with is then asked of the
    /// database as the user reaches it (`check_hits`): what the user does not read now
    /// is left out. Each is asked once, for a bounded number of what matches, and what
    /// the check leaves out is not made up for: how many an answer holds says nothing of
    /// what was left out. Words that are empty find nothing.
    ///
    /// # Errors
    ///
    /// Returns a 429 for a user who searches too often, a 503 with the reason
    /// `search_unavailable` if the database does not answer the blocks or the papers in
    /// time (three seconds), and the store's error if a fact cannot be read.
    pub async fn search_workspace(
        &self,
        user_id: &str,
        workspace_id: &str,
        asked: &Asked,
    ) -> Result<Found, AppError> {
        let by = self.search().admit(user_id).map_err(|wait| {
            self.metrics().search_asked(SearchAsked::Limited);
            AppError::rate_limited(wait)
        })?;
        let nothing = Found {
            hits: Vec::new(),
            vectors: None,
        };
        if asked.text.is_empty() || asked.sources.is_nowhere() {
            return Ok(nothing);
        }
        let mut readable = if asked.sources.blocks.is_some() {
            self.readable(user_id, workspace_id, asked, by).await?
        } else {
            Readable::default()
        };
        if readable.theirs.is_empty() && readable.trips.is_empty() && !asked.sources.papers {
            return Ok(nothing);
        }
        let started = Instant::now();
        let near = Near {
            user_id,
            workspace_id,
            theirs: &readable.theirs,
            by_number: readable.number_override.is_some(),
        };
        let (blocks, papers, vectors) = tokio::join!(
            self.execute_workspace_search(user_id, workspace_id, asked, &readable, by),
            self.papers_if_asked(user_id, workspace_id, asked, by),
            // Boxed: the vectors' future is large, and so would the search's be.
            Box::pin(self.vector_lists(near, asked, by)),
        );
        let leading = std::mem::take(&mut readable.leading);
        let took = started.elapsed();
        let found = blocks.and_then(|blocks| {
            // The one place where ranked lists join, those of the vectors too.
            let mut lists = vec![blocks, papers?];
            lists.extend(vectors.lists);
            let fused = fuse(lists, |hit| (hit.kind, hit.id.clone()), RRF_K);
            // A card asked for by its key (`LAB-42`) comes first.
            Ok(prepend_unique(leading, fused, asked.limit))
        });
        let mut found = found.inspect_err(|error| {
            if error.reason() == Some(Reason::SearchUnavailable) {
                self.metrics().search_asked(SearchAsked::Unavailable);
                self.metrics().search_took(SearchAsked::Unavailable, took);
            }
        })?;
        found.truncate(asked.limit);
        self.metrics().search_asked(SearchAsked::Answered);
        self.metrics().search_took(SearchAsked::Answered, took);
        // Of the searches asked: one with no words, or of a user who reads nothing, is
        // answered above without being asked of anyone, and counted nowhere.
        if found.is_empty() {
            self.metrics().search_found_nothing();
        }
        Ok(Found {
            hits: found,
            vectors: vectors.used,
        })
    }

    /// The containers of `workspace_id` that `user_id` reads, of those `asked` is in.
    async fn readable(
        &self,
        user_id: &str,
        workspace_id: &str,
        asked: &Asked,
        by: std::time::Instant,
    ) -> Result<Readable, AppError> {
        let containers = self
            .containers_for_user_and_workspace(user_id, workspace_id, PublicContainers::OpenToRead)
            .await?;
        let mut theirs = HashSet::new();
        let mut trips = Vec::new();
        for container in &containers {
            if asked
                .within
                .as_ref()
                .is_some_and(|within| within != &container.id)
            {
                continue;
            }
            if container.kind == ContainerKind::Trip {
                trips.push(container.id.clone());
            } else {
                theirs.insert(container.id.clone());
            }
        }
        let plan = prepare_key_search(
            self,
            (user_id, workspace_id),
            asked,
            &containers,
            (theirs, trips),
            by,
        )
        .await?;
        Ok(Readable {
            theirs: plan.theirs,
            trips: plan.trip_ids,
            number_override: plan.number_override,
            leading: plan.leading,
        })
    }

    async fn execute_workspace_search(
        &self,
        user_id: &str,
        workspace_id: &str,
        asked: &Asked,
        readable: &Readable,
        by: std::time::Instant,
    ) -> Result<Vec<SearchHit>, AppError> {
        let mut found = Vec::new();
        let theirs = &readable.theirs;
        let want_blocks = asked.sources.finds_blocks() && !theirs.is_empty();
        let want_trips = asked.sources.finds_trips() && !readable.trips.is_empty();
        if want_blocks {
            // In one order, whatever order the set has them in.
            let mut listed: Vec<String> = theirs.iter().cloned().collect();
            listed.sort_unstable();
            let (containers, asked_for) = if listed.len() > self.search().most_listed {
                (Containers::All, ASKED_FOR_ALL)
            } else {
                (Containers::Listed(&listed), ASKED_FOR_LISTED)
            };
            let mut check = Check::new(user_id, workspace_id, asked.sources.kind, theirs);
            check.number = readable.number_override.or_else(|| asked.card_number());
            let pages = Pages {
                containers,
                size: asked.limit.saturating_mul(asked_for),
                by: Instant::from_std(by),
            };
            found = self.search_database(&mut check, asked, &pages).await?;
        }
        if want_trips && found.len() < asked.limit {
            // A statement names at most `MAX_BOUND_CONTAINERS` trips: a user who reads
            // more is searched a batch after another, in one order, until enough are found.
            let words: Vec<String> = asked.text.split_whitespace().map(str::to_owned).collect();
            let mut listed = readable.trips.clone();
            listed.sort_unstable();
            for batch in listed.chunks(MAX_BOUND_CONTAINERS) {
                let remaining = asked.limit.saturating_sub(found.len());
                if remaining == 0 {
                    break;
                }
                // Boxed: a turn's future is large, and so would the search's be.
                let trip_hits =
                    Box::pin(self.trips_in_turn(workspace_id, batch, &words, remaining, by))
                        .await?;
                found.extend(trip_hits);
            }
            found.truncate(asked.limit);
        }
        Ok(found)
    }

    /// What the user reads now of what a search answered, in its order, with the
    /// document of each.
    ///
    /// The database may have changed since it was searched, and what matched may be no
    /// more than a row of an index, so a hit is no more than an identifier to ask
    /// about. A hit is kept if the database, as this handle reaches it, has a
    /// document of that identifier now ([`SearchDocument`]: a card or a page whose
    /// `isTemplate` is not `true`, that is no block of the trash, in a container that
    /// is no template), in this workspace, of the kind asked for, in a container the user
    /// has a role on or that is an open wiki, and reads ([`App::container_access`], asked
    /// once a container). What is answered of it is what the database says: the
    /// container and its kind, the kind and the title.
    pub(super) async fn check_hits<T>(
        &self,
        check: &mut Check<'_>,
        hits: Vec<T>,
        id_of: impl Fn(&T) -> &String,
    ) -> Result<Vec<(T, SearchDocument)>, AppError> {
        let ids: Vec<&str> = hits.iter().map(|hit| id_of(hit).as_str()).collect();
        let mut documents: HashMap<String, SearchDocument> = self
            .store()
            .search_documents(&ids)
            .await?
            .into_iter()
            .map(|document| (document.id.clone(), document))
            .collect();
        let mut kept = Vec::new();
        for hit in hits {
            // Taken out: an identifier answered twice has a document once.
            let Some(document) = documents.remove(id_of(&hit)) else {
                continue;
            };
            // A container the user neither has a role on nor reads as an open wiki is
            // asked nothing about.
            if document.workspace_id != check.workspace_id
                || check.kind.is_some_and(|kind| kind != document.kind)
                || check.number.is_some_and(|number| {
                    document.kind != SearchKind::Card || document.number != Some(number)
                })
                || !check.theirs.contains(&document.container_id)
                || !check.answered.insert(document.id.clone())
            {
                continue;
            }
            let reads = if let Some(reads) = check.reads.get(&document.container_id) {
                *reads
            } else {
                let reads = self
                    .container_access(check.user_id, &document.container_id)
                    .await?
                    .is_some_and(|access| {
                        access.grant.reads()
                            && !access.container.is_template
                            && access.container.workspace_id == check.workspace_id
                    });
                check.reads.insert(document.container_id.clone(), reads);
                reads
            };
            if reads {
                kept.push((hit, document));
            }
        }
        Ok(kept)
    }
}

/// What a search answers of a card or a page it kept: what the database says, a piece
/// of its body, and the file it shows that matched where its own text did not.
pub(super) fn found_hit(
    document: SearchDocument,
    snippet: Vec<SnippetPart>,
    file: Option<String>,
) -> SearchHit {
    let card_key = document.card_key();
    SearchHit {
        id: document.id,
        kind: HitKind::from(document.kind),
        container_id: Some(document.container_id),
        container_kind: Some(document.container_kind),
        container_title: document.container_title,
        title: document.title,
        number: document.number,
        card_key,
        page: None,
        file,
        paper: None,
        trip_day: None,
        snippet,
    }
}

/// How a search asks the database.
pub(super) struct Pages<'a> {
    /// Which containers of the workspace are asked about.
    pub(super) containers: Containers<'a>,
    /// How many are asked for at a time.
    pub(super) size: usize,
    /// When the search is to be answered by.
    pub(super) by: Instant,
}

/// What a search checks its hits against, and what it has learned so far: kept over
/// the pages of one search.
pub(super) struct Check<'a> {
    user_id: &'a str,
    pub(super) workspace_id: &'a str,
    kind: Option<SearchKind>,
    /// The exact card number being matched, if any (`#12`).
    pub(super) number: Option<u32>,
    /// The boards and wikis of the workspace the user has a role on, and its open
    /// wikis for who works there.
    theirs: &'a HashSet<String>,
    /// Whether the user reads a board, for the boards asked about.
    reads: HashMap<String, bool>,
    /// The identifiers answered already: a document comes back once.
    answered: HashSet<String>,
}

impl<'a> Check<'a> {
    /// What a search of `user_id` in `workspace_id` checks its hits against: of `kind`,
    /// in the containers `theirs`, no number asked for.
    pub(super) fn new(
        user_id: &'a str,
        workspace_id: &'a str,
        kind: Option<SearchKind>,
        theirs: &'a HashSet<String>,
    ) -> Self {
        Self {
            user_id,
            workspace_id,
            kind,
            number: None,
            theirs,
            reads: HashMap::new(),
            answered: HashSet::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_asked_for_is_within_bounds() {
        let cards = Sources::blocks(Some(SearchKind::Card));
        let asked = Asked::new("  환불 규정 ", cards, 50).expect("in bounds");
        assert_eq!(asked.text, "환불 규정");
        assert_eq!(
            Asked::new("", Sources::ALL, 1).expect("empty words").text,
            ""
        );
        Asked::new(&"가".repeat(MAX_TEXT_CHARS), Sources::ALL, 20).expect("the longest");
        assert_eq!(
            Asked::new(&"가".repeat(MAX_TEXT_CHARS + 1), Sources::ALL, 20),
            Err(AskedError::TextTooLong)
        );
        let decomposed: String = "각".repeat(MAX_TEXT_CHARS).nfd().collect();
        assert_eq!(decomposed.chars().count(), MAX_TEXT_CHARS * 3);
        let asked = Asked::new(&decomposed, Sources::ALL, 20).expect("the longest, decomposed");
        assert_eq!(asked.text, "각".repeat(MAX_TEXT_CHARS), "made uniform");
        let pasted = format!("{} 끝", "가".repeat(1 << 20));
        assert_eq!(
            Asked::new(&pasted, Sources::ALL, 20),
            Err(AskedError::TextTooLong),
            "a megabyte, refused before it is made uniform"
        );
        for limit in [0, MAX_LIMIT + 1, usize::MAX] {
            assert_eq!(
                Asked::new("x", Sources::ALL, limit),
                Err(AskedError::LimitOutOfRange),
                "{limit}"
            );
        }
    }
}
