//! The roster of a board that a reader is sent: who is there, on which cards, and how many it does
//! not name.

use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;

use super::super::{Listeners, Outgoing};
use super::{LEASE, PRESENCE_CHANGED, Visit};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Person {
    pub(super) user_id: String,
    pub(super) card_ids: BTreeSet<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Snapshot {
    #[serde(rename = "type")]
    kind: &'static str,
    workspace_id: String,
    container_id: String,
    pub(super) people: Vec<Person>,
    pub(super) anonymous_count: usize,
    pub(super) hidden_count: usize,
}

impl Outgoing for Snapshot {
    fn kind(&self) -> &'static str {
        self.kind
    }
}

/// Everybody on `visit`'s board, before the reader's sight is applied.
pub(super) fn snapshot(visit: &Visit, listeners: &Listeners) -> Snapshot {
    let mut people: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut anonymous_count = 0;
    let visitors = listeners
        .visits
        .by_container
        .get(&visit.container())
        .map(|on| &on.visitors);
    for id in visitors.into_iter().flatten() {
        let Some(listener) = listeners.by_id.get(id) else {
            continue;
        };
        let state = &listener.presence;
        let Some(other) = &state.visit else { continue };
        if state
            .renewed
            .is_none_or(|renewed| renewed.elapsed() >= LEASE)
        {
            continue;
        }
        if other.read_token.is_empty() {
            let cards = people.entry(listener.user_id.clone()).or_default();
            if !other.card_id.is_empty() {
                cards.insert(other.card_id.clone());
            }
        } else {
            anonymous_count += 1;
        }
    }
    Snapshot {
        kind: PRESENCE_CHANGED,
        workspace_id: visit.workspace_id.clone(),
        container_id: visit.container_id.clone(),
        anonymous_count,
        hidden_count: 0,
        people: people
            .into_iter()
            .map(|(user_id, card_ids)| Person { user_id, card_ids })
            .collect(),
    }
}
