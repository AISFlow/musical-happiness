//! Every schema table of the contract document, combined.

use super::{Members, SCHEMAS, catalog, goals, learning, passkeys, today, words};

/// Every schema table combined for the contract document.
pub(in crate::api::contract) fn listed_schemas()
-> impl Iterator<Item = &'static (&'static str, Members)> {
    SCHEMAS
        .iter()
        .chain(words::WORDS)
        .chain(learning::LEARNING)
        .chain(catalog::CATALOG)
        .chain(passkeys::PASSKEYS)
        .chain(today::TODAY)
        .chain(goals::GOALS)
}
