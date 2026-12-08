//! Synced block schemas for the OpenAPI contract document.

use super::Members;

/// Synced block request and response schemas.
pub(in crate::api::contract) const SYNCED_BLOCKS: &[(&str, Members)] = &[
    ("SyncedBlockUsage", Members::All),
    ("SyncedBlockView", Members::All),
    (
        "CreateSyncedBlockRequest",
        Members::Only(&["sourceContainerId", "bodyJson"]),
    ),
    (
        "UpdateSyncedBlockRequest",
        Members::Only(&["bodyJson", "expectedVersion"]),
    ),
    ("AttachSyncedBlockUsageRequest", Members::All),
];
