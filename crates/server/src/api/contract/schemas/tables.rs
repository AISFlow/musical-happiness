//! Every schema table of the contract document, combined.

use super::{Members, SCHEMAS, catalog, knowledge, learning, passkeys, words};

/// Every schema table combined for the contract document.
pub(in crate::api::contract) fn listed_schemas()
-> impl Iterator<Item = &'static (&'static str, Members)> {
    SCHEMAS
        .iter()
        .chain(words::WORDS)
        .chain(learning::LEARNING)
        .chain(catalog::CATALOG)
        .chain(knowledge::KNOWLEDGE)
        .chain(passkeys::PASSKEYS)
}
