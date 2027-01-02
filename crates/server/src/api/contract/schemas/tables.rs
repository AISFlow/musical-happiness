//! Every schema table of the contract document, combined.

mod inline_comments;
mod synced_blocks;

use super::{
    Members, SCHEMAS, accounting, ai, boards, catalog, goals, knowledge, learning, library,
    operator, passkeys, sites, today, users, words,
};

/// Every schema table combined for the contract document.
pub(in crate::api::contract) fn listed_schemas()
-> impl Iterator<Item = &'static (&'static str, Members)> {
    SCHEMAS
        .iter()
        .chain(super::requests::REQUESTS)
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
        .chain(users::USERS)
        .chain(goals::GOALS)
        .chain(ai::AI)
        .chain(boards::BOARDS)
        .chain(sites::SITES)
        .chain(synced_blocks::SYNCED_BLOCKS)
        .chain(SIGNED_UPLOADS)
        .chain(SEARCH_TRIP_DAY)
        .chain(PLAN_QUOTES_AND_MEMBERS)
        .chain(PERMISSIONS_AND_MEMBERS)
        .chain(CONTRACT_BOUNDS)
}

/// Caller-scoped container reads and atomic initial container member grants.
const PERMISSIONS_AND_MEMBERS: &[(&str, Members)] = &[
    (
        "BoardSnapshot",
        Members::AllBut(&["joinPermissions", "joinRole"]),
    ),
    (
        "ContainerRead",
        Members::AllBut(&["joinPermissions", "joinRole"]),
    ),
    (
        "MyContainerPermissions",
        Members::AllBut(&["joinPermissions", "joinRole"]),
    ),
    (
        "TripSnapshot",
        Members::AllBut(&["joinPermissions", "joinRole"]),
    ),
    ("InitialContainerMember", Members::All),
    ("InitialContainerTeam", Members::All),
    ("InitialContainerMembers", Members::Only(&[])),
];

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

/// Plan quote, server-computed usage meters, and cursor-paged organization members.
const PLAN_QUOTES_AND_MEMBERS: &[(&str, Members)] = &[
    ("PlanQuoteRequest", Members::Only(&["tier", "billingMode"])),
    ("PlanQuote", Members::All),
    ("UsageMeter", Members::All),
    ("OrgMembersPage", Members::All),
];

/// Bound-carrying schemas and static client limits exposed in `/components/schemas`.
const CONTRACT_BOUNDS: &[(&str, Members)] = &[
    ("ClientLimits", Members::All),
    ("CanvasPoint", Members::All),
    ("CanvasPositions", Members::AsWritten),
    ("RelationLink", Members::AllBut(&["kind", "lagDays"])),
    ("RelationLinks", Members::AsWritten),
];
