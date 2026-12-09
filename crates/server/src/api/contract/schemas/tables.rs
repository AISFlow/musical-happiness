//! Every schema table of the contract document, combined.

mod synced_blocks;

use super::{
    Members, SCHEMAS, accounting, catalog, goals, learning, library, operator, passkeys, today,
    words,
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
        .chain(passkeys::PASSKEYS)
        .chain(operator::OPERATOR)
        .chain(accounting::ACCOUNTING)
        .chain(today::TODAY)
        .chain(goals::GOALS)
        .chain(synced_blocks::SYNCED_BLOCKS)
}
