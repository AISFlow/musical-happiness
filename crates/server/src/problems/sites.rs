//! The descriptions of the reasons of sharing a board or a wiki with whoever has its
//! address: by a link, or as a site.

use crate::error::Reason;

/// The descriptions of the reasons of sharing by a link or as a site.
pub(super) fn describe_sites(reason: Reason) -> Option<&'static str> {
    Some(match reason {
        Reason::SharingDisabled => {
            "Status 403. Sharing a board with whoever has its link, or publishing a board or a wiki as a site, is turned off in the configuration of this server."
        }
        Reason::SlugTaken => {
            "Status 409, keeping the settings of a site (`setPublicSiteSettings`): another site, of this organization or of any other, has the address (`slug`). `errors` names `/slug`. Nothing changed; choose another address."
        }
        _ => return None,
    })
}
