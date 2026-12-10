//! The descriptions of the reasons of wiki revision seals and synced blocks.

use crate::error::Reason;

/// The descriptions of the reasons of wiki revision seals and synced blocks.
pub(super) fn describe_seals(reason: Reason) -> Option<&'static str> {
    Some(match reason {
        Reason::SealLimit => {
            "Status 409 from `sealPageBodyVersion`. The page holds as many revision seals \
             as one page may (500), and a seal is never removed. Nothing was sealed; keep \
             sealing the record on a new page."
        }
        Reason::VersionConflict => {
            "Status 409 from `updateSyncedBlock`. Another edit incremented the synced block's \
             version since `expectedVersion` was read. Refetch the synced block, merge changes, \
             and retry with the newer version."
        }
        Reason::SyncedBlockLimit => {
            "Status 409 from `createSyncedBlock`. The workspace holds 200 synced blocks, each \
             embedded by a body or written within the hour. Remove the `syncedBlock` node of \
             one no longer needed from the bodies that embed it: an hour later it gives its \
             place to a new one."
        }
        Reason::NestedSyncedBlock => {
            "Status 400 from `createSyncedBlock` or `updateSyncedBlock`. A synced block's body \
             cannot embed another `syncedBlock` node."
        }
        _ => return None,
    })
}
