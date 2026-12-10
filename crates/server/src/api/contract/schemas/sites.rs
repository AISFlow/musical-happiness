//! The schemas of what is published: a board's public link, and a board's or a wiki's
//! site (`/s/{slug}`) with its copies.

use super::Members;

/// The schemas of what is published, as [`super::SCHEMAS`] lists the others: a schema
/// that is not listed in any table fails [`crate::api::contract::document`].
pub(in crate::api::contract) const SITES: &[(&str, Members)] = &[
    ("PublicLink", Members::AllBut(&["token", "updatedAt"])),
    ("PublicLinkRequest", Members::AsWritten),
    // A container never published has no time of change.
    ("PublicSite", Members::AllBut(&["updatedAt"])),
    ("PublicSiteShell", Members::All),
    ("PublicSiteHit", Members::All),
    ("PublicSiteCloneRequest", Members::Only(&["workspaceId"])),
];
