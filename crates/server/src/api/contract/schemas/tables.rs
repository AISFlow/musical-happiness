//! Every schema table of the contract document, combined.

mod inline_comments;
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
        .chain(SIGNED_UPLOADS)
        .chain(SEARCH_TRIP_DAY)
        .chain(CONTRACT_BOUNDS)
}

/// The day of a trip that a search hit of a trip's day note carries (`SearchHit.tripDay`).
const SEARCH_TRIP_DAY: &[(&str, Members)] =
    &[("SearchTripDay", Members::AllBut(&["date", "tripStart"]))];

/// The schemas of the uploads the browser sends to the bucket itself.
const SIGNED_UPLOADS: &[(&str, Members)] = &[
    // What the server answers with.
    ("OpenedSignedUpload", Members::All),
    ("SignedPut", Members::All),
    ("SignedPuts", Members::All),
    ("SignedFile", Members::All),
    // What the server takes.
    (
        "NewSignedUpload",
        Members::Only(&["containerId", "name", "size"]),
    ),
    ("SignParts", Members::Only(&[])),
    ("CommitSignedUpload", Members::Only(&[])),
];

/// Bound-carrying schemas and static client limits exposed in `/components/schemas`.
const CONTRACT_BOUNDS: &[(&str, Members)] = &[
    ("ClientLimits", Members::All),
    ("CanvasPoint", Members::All),
    ("CanvasPositions", Members::AsWritten),
    ("RelationLink", Members::AllBut(&["kind", "lagDays"])),
    ("RelationLinks", Members::AsWritten),
];
