//! The tie of a tried identity to the account of the administrator who tried the pending
//! settings, made in the trial's transaction.

use fvoci_model::AuditAction;

use super::PendingProvider;
use crate::audit::{self, AuditEntry};
use crate::db::{Id, LockRank, RowLock, Scope, Time};
use crate::error::StoreError;
use crate::oidc::{Identity, OidcRefusal, StoredProvider};
use crate::oidc_held::{self, Tied, Tying};
use crate::oidc_identities::LinkingSession;

/// An identity to tie to the account of the administrator who tries the pending
/// settings, and what shows that it is they who try.
#[derive(Clone, Copy)]
pub struct Binding<'a> {
    /// Who the pending settings vouched for: tied to no account when it was read.
    pub identity: Identity<'a>,
    /// The address their provider gave, unchecked; empty for none. Kept with the
    /// identity, and compared with nothing.
    pub provider_email: &'a str,
    /// The session the trial was started from, as the browser brings it back.
    pub session: LinkingSession<'a>,
    /// The earliest time that session may have been made at, in milliseconds since
    /// the Unix epoch: a moment before the trial comes back.
    pub made_since: i64,
}

impl std::fmt::Debug for Binding<'_> {
    /// Leaves out the address and the session.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Binding")
            .field("issuer", &self.identity.issuer)
            .field("made_since", &self.made_since)
            .finish_non_exhaustive()
    }
}

/// The provider of an organization and the pending settings that a trial is about to
/// make its own.
#[derive(Debug, Clone, Copy)]
pub(super) struct Moving<'a> {
    pub(super) before: &'a StoredProvider,
    pub(super) pending: &'a PendingProvider,
}

/// Ties the identity of `binding` to the account of the trier, in the trial's
/// transaction, where `moving` moves the organization to another issuer, the one the
/// identity is of, and the session the trial was started from shows that the trier
/// signed in through the provider just now ([`is_made_just_now`]); and records it as
/// the trier's, with who the identity is.
pub(super) async fn bind_to_trier(
    scope: &mut Scope<'_>,
    binding: &Binding<'_>,
    trier_id: &str,
    moving: Moving<'_>,
) -> Result<Result<(), OidcRefusal>, StoreError> {
    let Moving { before, pending } = moving;
    // Settings of the same issuer vouch for the people the provider vouches for
    // already: another of them is another person, not the trier under a new name.
    if pending.issuer == before.issuer || binding.identity.issuer != pending.issuer {
        return Ok(Err(OidcRefusal::NotTheTrier));
    }
    if !is_made_just_now(scope, binding, trier_id, before).await? {
        return Ok(Err(OidcRefusal::NotFresh));
    }
    let tying = Tying {
        user_id: trier_id,
        email: binding.provider_email,
        now: binding.session.now,
    };
    match oidc_held::tie_unless_taken(scope, binding.identity, tying).await? {
        Tied::Anothers => return Ok(Err(OidcRefusal::NotTheTrier)),
        // Tied to the trier by another way meanwhile: theirs, and nothing to record.
        Tied::Already => {}
        Tied::Newly => {
            let entry =
                AuditEntry::new("", trier_id, AuditAction::OidcIdentityBound, &before.org_id)
                    .with_subject(trier_id)
                    .with_issuer(binding.identity.issuer)
                    .with_identity(binding.provider_email, binding.identity.subject);
            audit::record_entry(scope, &entry).await?;
        }
    }
    Ok(Ok(()))
}

/// Whether the session a trial was started from is still there under the token the
/// browser came back with, good, of the trier, whose account is in use and is held
/// until the transaction ends; made through `provider` as it is (this row, at its
/// revision); and made no earlier than `binding.made_since`.
async fn is_made_just_now(
    scope: &mut Scope<'_>,
    binding: &Binding<'_>,
    trier_id: &str,
    provider: &StoredProvider,
) -> Result<bool, StoreError> {
    let session = binding.session;
    let mut sql = scope.sql(
        "SELECT 1 FROM sessions AS s JOIN users AS u ON u.id = s.user_id \
         WHERE u.deleted_at IS NULL AND s.id = ",
    );
    sql.bind(Id(session.session_id))
        .push_bind(" AND s.token_hash = ", session.token_digest)
        .push_bind(" AND s.expires_at > ", Time(session.now))
        .push_bind(" AND s.last_used_at > ", Time(session.idle_since))
        .push_bind(" AND s.user_id = ", Id(trier_id))
        .push_bind(" AND s.login_provider_id = ", Id(&provider.id))
        .push_bind(" AND s.login_org_id = ", Id(&provider.org_id))
        .push_bind(" AND s.login_revision = ", provider.revision)
        .push_bind(" AND s.created_at >= ", Time(binding.made_since));
    sql.push_lock(scope.row_lock(LockRank::Users, trier_id, RowLock::Share.of("u")));
    scope.exists(sql).await
}
