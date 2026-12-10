//! Every schema table of the contract document, combined.

mod inline_comments;
mod signed_uploads;
mod synced_blocks;

use super::{
    Members, SCHEMAS, accounting, ai, boards, catalog, goals, knowledge, learning, library,
    operator, passkeys, sites, today, words,
};

/// Every schema table combined for the contract document.
pub(in crate::api::contract) fn listed_schemas()
-> impl Iterator<Item = &'static (&'static str, Members)> {
    SCHEMAS
        .iter()
        .chain(words::WORDS)
        .chain(learning::LEARNING)
        .chain(library::LIBRARY)
        .chain(catalog::CATALOG)
        .chain(knowledge::KNOWLEDGE)
        .chain(passkeys::PASSKEYS)
        .chain(operator::OPERATOR)
        .chain(accounting::ACCOUNTING)
        .chain(inline_comments::INLINE_COMMENTS)
        .chain(today::TODAY)
        .chain(goals::GOALS)
        .chain(ai::AI)
        .chain(boards::BOARDS)
        .chain(sites::SITES)
        .chain(synced_blocks::SYNCED_BLOCKS)
        .chain(signed_uploads::SIGNED_UPLOADS)
}
