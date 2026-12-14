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
        Reason::PersonalSpaceNotPublishable => {
            "Status 403 (`setPublicSiteSettings`): boards and wikis inside a personal space cannot be published as public sites. Move or copy the container to a shared workspace to publish it."
        }
        _ => return None,
    })
}
