//! The limits of an organization, and of an account: how much of the server each may
//! use, read in one place.
//!
//! What differs from one organization to another, its plan, bounds its files: the
//! largest file and the bytes of all of them are the tighter of the configuration's and
//! the plan's, which [`App::file_limits`] reads (`app::plans`). The other limits of an
//! organization are the configuration's, and whoever checks one asks [`App::limits`]:
//! nothing else reads one from the configuration. What the server as a whole can take
//! (the size of a request, of one part of an upload, the bytes all open uploads hold
//! back) is no organization's, and stays the configuration's.

use std::num::NonZeroU64;
use std::time::Duration;

use fvoci_model::PageLimits;

use super::App;

/// How much an organization may use of the server, but its files ([`App::file_limits`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OrgLimits {
    /// The largest archive an import takes, in bytes: `max_import_bytes`, within what
    /// the parts hold as well.
    pub largest_import: NonZeroU64,
    /// The most bytes the open uploads of one user may hold back: twice the largest
    /// thing the server takes from a user, a file or an archive ([`held_back`]).
    pub open_upload_bytes_of_a_user: i64,
    /// The most invitation messages the organization's workspaces queue in an hour,
    /// all of them together: `invitation_mail_per_org_hour`, which the configuration
    /// keeps at least one request's recipients.
    pub invitation_mail_per_hour: u32,
    /// How long the provider an organization moves away from is kept, for its people
    /// to carry their accounts over: `oidc_former_provider_days`. No time keeps none.
    pub former_provider_kept: Duration,
    /// How deep the pages of a wiki go and how many a wiki has: `wiki_page_depth` and
    /// `wiki_pages`, each at least one.
    pub pages: PageLimits,
}

/// Twice the larger of the largest file and the largest archive: the most bytes the
/// open uploads of one user may hold back. In the bytes of the sizes of uploads, which
/// cannot count past `i64::MAX`.
fn held_back(largest_file: NonZeroU64, largest_import: NonZeroU64) -> i64 {
    let twice = largest_file.max(largest_import).get().saturating_mul(2);
    i64::try_from(twice).unwrap_or(i64::MAX)
}

/// How much one account may use of the server, whatever organization it works in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AccountLimits {
    /// How many organizations in use an account may have made: by registering with
    /// the name of one, and as an account that is there. The ones it was let into are
    /// not counted.
    pub organizations_made: u32,
}

/// How many organizations an account makes, until accounts have plans of their own.
const ORGANIZATIONS_AN_ACCOUNT_MAKES: u32 = 3;

impl App {
    /// The limits of an account. The same for every account for now; what comes to
    /// differ from one to another (a plan) is read here, and whoever checks such a
    /// limit asks this.
    #[must_use]
    pub fn account_limits(&self) -> AccountLimits {
        AccountLimits {
            organizations_made: ORGANIZATIONS_AN_ACCOUNT_MAKES,
        }
    }

    /// The limits of the organization this handle works in, but those of its files:
    /// the configuration's, the same for every organization. What the client is told
    /// before anybody signs in (`App::client_config`) is the configuration's.
    #[must_use]
    pub fn limits(&self) -> OrgLimits {
        let config = self.config();
        let (largest_file, largest_import) = (
            self.settings().largest_file(),
            self.settings().largest_import(),
        );
        OrgLimits {
            largest_import,
            open_upload_bytes_of_a_user: held_back(largest_file, largest_import),
            invitation_mail_per_hour: config.smtp.invitation_mail_per_org_hour,
            former_provider_kept: config.oidc_former_provider_kept(),
            pages: config.wiki.page_limits(),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroU64;

    use super::held_back;

    #[test]
    fn a_user_holds_back_twice_the_largest_thing_they_send() {
        let bytes = |count| NonZeroU64::new(count).expect("a positive count");
        assert_eq!(held_back(bytes(10), bytes(3)), 20);
        assert_eq!(held_back(bytes(3), bytes(10)), 20);
        assert_eq!(held_back(bytes(u64::MAX), bytes(1)), i64::MAX);
    }
}
