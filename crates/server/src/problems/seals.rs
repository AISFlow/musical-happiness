//! The descriptions of the reasons of a wiki page's revision seals.

use crate::error::Reason;

/// The descriptions of the reasons of a wiki page's revision seals.
pub(super) fn describe_seals(reason: Reason) -> Option<&'static str> {
    Some(match reason {
        Reason::SealLimit => {
            "Status 409 from `sealPageBodyVersion`. The page holds as many revision seals \
             as one page may (500), and a seal is never removed. Nothing was sealed; keep \
             sealing the record on a new page."
        }
        _ => return None,
    })
}
