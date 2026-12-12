//! Exact project unique card ID (`#LAB-42` / `LAB-42`) search helpers.

use std::collections::{HashMap, HashSet};
use std::time::Instant;

use fvoci_model::card_key::{format_card_key, parse_card_key, parse_hash_card_key};
use fvoci_model::search::HitKind;
use fvoci_model::{Container, ContainerKind, SearchHit};

use super::find::Asked;
use crate::app::App;
use crate::error::AppError;

/// Exact `#PREFIX-N` card-key search override (restricts readable containers to boards with
/// matching `card_id_prefix` and searches by exact `number`).
pub(super) struct HashKeyMatch {
    pub(super) boards: HashSet<String>,
    pub(super) number: u32,
}

/// If `asked` is a `#PREFIX-N` query and looks at the cards' own text, returns the
/// matching readable boards and card number.
pub(super) fn hash_key_match(
    asked: &Asked,
    readable: &[Container],
    theirs: &HashSet<String>,
) -> Option<HashKeyMatch> {
    if !asked.sources.finds_numbers() {
        return None;
    }
    let (prefix, number) = parse_hash_card_key(&asked.text)?;
    let boards = readable
        .iter()
        .filter(|c| {
            c.kind == ContainerKind::Board
                && theirs.contains(&c.id)
                && c.card_id_prefix.as_deref() == Some(prefix.as_str())
        })
        .map(|c| c.id.clone())
        .collect();
    Some(HashKeyMatch { boards, number })
}

/// Resolves exact bare `PREFIX-N` card hits on readable boards matching `prefix`, checked
/// via `App::container_access`, to prepend ahead of full-text matches: the cards asked
/// in a turn of the searches by `by` (`App::card_numbers_in_turn`).
pub(super) async fn bare_key_hits(
    app: &App,
    (user_id, workspace_id): (&str, &str),
    asked: &Asked,
    (readable, theirs): (&[Container], &HashSet<String>),
    by: Instant,
) -> Result<Vec<SearchHit>, AppError> {
    if !asked.sources.finds_numbers() {
        return Ok(Vec::new());
    }
    let Some((prefix, number)) = parse_card_key(&asked.text) else {
        return Ok(Vec::new());
    };
    let boards: HashMap<&str, &Container> = readable
        .iter()
        .filter(|c| {
            c.kind == ContainerKind::Board
                && theirs.contains(&c.id)
                && c.card_id_prefix.as_deref() == Some(prefix.as_str())
        })
        .map(|c| (c.id.as_str(), c))
        .collect();
    if boards.is_empty() {
        return Ok(Vec::new());
    }
    let board_ids: Vec<&str> = boards.keys().copied().collect();
    // Boxed: a turn's future is large, and so would the search's be.
    let cards = Box::pin(app.card_numbers_in_turn(&board_ids, number, asked.limit, by)).await?;
    let mut hits = Vec::new();
    for card in cards {
        if hits.len() >= asked.limit {
            break;
        }
        let reads = app
            .container_access(user_id, &card.container_id)
            .await?
            .is_some_and(|access| {
                access.grant.reads()
                    && !access.container.is_template
                    && access.container.workspace_id == workspace_id
            });
        if !reads {
            continue;
        }
        let Some(board) = boards.get(card.container_id.as_str()) else {
            continue;
        };
        hits.push(SearchHit {
            id: card.id,
            kind: HitKind::Card,
            container_id: Some(board.id.clone()),
            container_kind: Some(ContainerKind::Board),
            container_title: board.title.clone(),
            title: card.title,
            number: Some(number),
            card_key: format_card_key(Some(&prefix), Some(number)),
            page: None,
            file: None,
            paper: None,
            trip_day: None,
            snippet: Vec::new(),
        });
    }
    Ok(hits)
}

/// Prepared board/trip sets, card-number override, and leading bare-key hits for one search.
pub(super) struct PreparedKeySearch {
    pub(super) theirs: HashSet<String>,
    pub(super) trip_ids: Vec<String>,
    pub(super) number_override: Option<u32>,
    pub(super) leading: Vec<SearchHit>,
}

/// Applies `#PREFIX-N` narrowing or resolves leading bare `PREFIX-N` card hits, by `by`.
pub(super) async fn prepare_key_search(
    app: &App,
    (user_id, workspace_id): (&str, &str),
    asked: &Asked,
    readable: &[Container],
    (theirs, trip_ids): (HashSet<String>, Vec<String>),
    by: Instant,
) -> Result<PreparedKeySearch, AppError> {
    if let Some(matched) = hash_key_match(asked, readable, &theirs) {
        return Ok(PreparedKeySearch {
            theirs: matched.boards,
            trip_ids: Vec::new(),
            number_override: Some(matched.number),
            leading: Vec::new(),
        });
    }
    let leading =
        bare_key_hits(app, (user_id, workspace_id), asked, (readable, &theirs), by).await?;
    Ok(PreparedKeySearch {
        theirs,
        trip_ids,
        number_override: None,
        leading,
    })
}

/// Prepends `leading` hits before `rest`, deduplicating by hit `id` and capping at `limit`.
pub(super) fn prepend_unique(
    leading: Vec<SearchHit>,
    rest: Vec<SearchHit>,
    limit: usize,
) -> Vec<SearchHit> {
    if leading.is_empty() {
        return rest;
    }
    let mut seen: HashSet<String> = HashSet::with_capacity(leading.len() + rest.len());
    let mut out = Vec::with_capacity(limit.min(leading.len() + rest.len()));
    for hit in leading.into_iter().chain(rest) {
        if out.len() >= limit {
            break;
        }
        if seen.insert(hit.id.clone()) {
            out.push(hit);
        }
    }
    out
}
