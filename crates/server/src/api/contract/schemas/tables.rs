//! Every schema table of the contract document, combined.

mod inline_comments;

use super::{Members, SCHEMAS, accounting, catalog, learning, operator, passkeys, words};

/// Every schema table combined for the contract document.
pub(in crate::api::contract) fn listed_schemas()
-> impl Iterator<Item = &'static (&'static str, Members)> {
    SCHEMAS
        .iter()
        .chain(words::WORDS)
        .chain(learning::LEARNING)
        .chain(catalog::CATALOG)
        .chain(passkeys::PASSKEYS)
        .chain(operator::OPERATOR)
        .chain(accounting::ACCOUNTING)
        .chain(inline_comments::INLINE_COMMENTS)
}
