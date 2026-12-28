//! Erasing an account: what is the person's goes, and what they wrote stays under an
//! identifier that names nobody.
//!
//! An account is erased once its wait ran out, by the housekeeping, or at once on the
//! operator's word. The erasing is steps, each a transaction, and one that was cut off
//! is taken up where it stopped:
//!
//! 1. [`Store::begin_account_erasure`] decides, and marks the account
//!    (`erase_started_at`): from then on the asking is not taken back. It is the same
//!    question as at the asking (`account_deletion.rs`), under the same locks, asked
//!    again because who administers what may have changed in the wait: an account that
//!    would leave the instance, or an organization with other people in it, without an
//!    administrator is not erased. An organization that has nobody else is put out of
//!    use here, its provider removed and its links revoked, so that nobody joins what
//!    is going; whoever was coming in through one of them just then is waited for, and
//!    asked about, first.
//! 2. [`Store::erase_account_from_organization`], for each organization the account
//!    has a place in ([`Store::organizations_of_account`]), through that organization's
//!    handle: the organization goes with everything in it if it was put out of use for
//!    this account, its only person (asked once more: somebody who came in past step 1
//!    keeps it); otherwise the account leaves each of its workspaces, in use or in the
//!    trash, as a member taken out of one does, and the organization, and the links it
//!    made there that nobody used go.
//! 3. [`Store::finish_account_erasure`] removes what is the person's of no organization
//!    (their identities, sessions, settings and credentials, and the names of their
//!    tokens wherever they were copied), takes who they are out of the audit log, and
//!    leaves of the row its identifier.
//!
//! Steps 1 and 3 reach every organization: a person's memberships, and the records
//! about them, are of several.

mod initiator;
mod leaving;
mod personal;

pub use initiator::ErasureInitiator;

use crate::account_deletion::{self, DeletionStanding, Held};
use crate::audit::AuditActor;
use crate::db::{Id, LockRank, RowLock, Time};
use crate::error::StoreError;
use crate::operator_compliance::{self, ErasureAudit, NewOperatorAudit};
use crate::sessions::SessionsEnded;
use crate::{Store, link_locks, users};
pub use leaving::{LeftFrom, RemovedOrganization};
use leaving::{
    administers_organization, has_a_place, is_being_erased, is_out_of_use, is_own_space_of, mark,
    put_back_in_use, put_out_of_use, wait_for_who_comes_in,
};
pub(crate) use leaving::{leave_every_workspace, leave_organization};

/// No link was made like the one of the statement.
const UNLIKE_ANY: &str = " AND NOT EXISTS (SELECT 1 FROM invitations AS made_like \
                          WHERE made_like.parent_id = invitations.id)";

/// On whose word an account is erased.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Erasing {
    /// Its own: it asked, and its wait ran out.
    AfterTheWait,
    /// The operator's, at once, whether it asked or not.
    AtOnce,
}

/// What became of beginning to erase an account.
#[derive(Debug, PartialEq, Eq)]
pub enum ErasureStart {
    /// It is marked, now or before: the steps after this are to be done, and any
    /// sessions ended in this call are carried in the witness.
    Begun(SessionsEnded),
    /// There is no such account, or it is erased.
    NotThere,
    /// Its wait has not run out, or it did not ask.
    Waits,
    /// Something would be left without anybody to run it: nothing changed.
    Refused(DeletionStanding),
}

/// A board or wiki that passed to another administrator of its workspace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HandedOver {
    /// The workspace of the board.
    pub workspace_id: String,
    /// The board.
    pub container_id: String,
    /// Who is its admin now.
    pub heir_id: String,
}

/// What became of ending the erasing of an account.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErasureEnd {
    /// It is erased now.
    Erased,
    /// It was erased before: another run ended it.
    ErasedBefore,
    /// It still has a place in an organization: the steps before are to be done.
    StillPlaced,
    /// Its erasing did not begin, or there is no such account.
    NotBegun,
}

impl Store {
    /// The accounts to erase at `now`: those whose wait ran out, and those whose
    /// erasing began and did not end. The longest overdue first.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    pub async fn accounts_to_erase(&self, now: i64) -> Result<Vec<String>, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope.sql(
                "SELECT id FROM users WHERE deleted_at IS NOT NULL AND erased_at IS NULL \
                 AND (erase_started_at IS NOT NULL OR delete_after <= ",
            );
            // One the operator erases at once, with no wait, first.
            sql.bind(Time(now))
                .push(") ORDER BY delete_after NULLS FIRST, id");
            scope.all(sql).await
        })
        .await
    }

    /// Reads the persisted erasure initiator metadata for `user_id`, if erasure has begun.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] or [`StoreError::Corrupt`] if the query fails.
    pub async fn erasure_initiator(
        &self,
        user_id: &str,
    ) -> Result<Option<ErasureInitiator>, StoreError> {
        self.with_conn(async |scope| ErasureInitiator::read(scope, user_id).await)
            .await
    }

    /// Marks the account as being erased, from `now`, using default initiator metadata for
    /// `erasing`. See [`Store::begin_account_erasure_with_initiator`].
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a statement fails; nothing is changed then.
    #[cfg(any(test, feature = "test-util"))]
    pub async fn begin_account_erasure(
        &self,
        user_id: &str,
        now: i64,
        erasing: Erasing,
    ) -> Result<ErasureStart, StoreError> {
        let initiator = ErasureInitiator::for_erasing(erasing);
        self.begin_account_erasure_with_initiator(user_id, now, erasing, &initiator)
            .await
    }

    /// Marks the account as being erased, from `now`, persisting `initiator` metadata so
    /// crash recovery preserves the original erasure kind and actor.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a statement fails; nothing is changed then.
    #[expect(clippy::disallowed_methods, reason = "erasure start spans user orgs")]
    pub async fn begin_account_erasure_with_initiator(
        &self,
        user_id: &str,
        now: i64,
        erasing: Erasing,
        initiator: &ErasureInitiator,
    ) -> Result<ErasureStart, StoreError> {
        self.system()
            .transaction(async |scope| {
                let held_instance = users::lock_instance(scope).await?;
                let mut sql = scope.sql(
                    "SELECT delete_after, erase_started_at FROM users \
                     WHERE erased_at IS NULL AND id = ",
                );
                sql.bind(Id(user_id));
                let Some(row) = scope.fetch_optional(sql).await? else {
                    return Ok(ErasureStart::NotThere);
                };
                let (delete_after, started_at) = (row.opt_time(0)?, row.opt_time(1)?);
                if started_at.is_some() {
                    return Ok(ErasureStart::Begun(SessionsEnded::none()));
                }
                let due = delete_after.is_some_and(|after| after <= now);
                if erasing == Erasing::AfterTheWait && !due {
                    return Ok(ErasureStart::Waits);
                }
                let mut standing =
                    account_deletion::standing(scope, user_id, Held::Yes(held_instance)).await?;
                // Whoever is on their way into an organization that is to go is in it
                // before it is asked once more who is.
                let (alone_in, joined) = {
                    let waited = std::mem::take(&mut standing.alone_in);
                    wait_for_who_comes_in(scope, &waited).await?;
                    let mut alone_in = Vec::new();
                    let mut joined = Vec::new();
                    for organization in waited {
                        if account_deletion::has_other_people(scope, &organization.id, user_id)
                            .await?
                        {
                            joined.push(organization);
                        } else {
                            alone_in.push(organization);
                        }
                    }
                    (alone_in, joined)
                };
                standing.alone_in = alone_in;
                standing.sole_admin_of.extend(joined);
                if !standing.is_open() {
                    return Ok(ErasureStart::Refused(standing));
                }
                let Some(ended) = mark(scope, user_id, now, erasing, initiator).await? else {
                    return Ok(ErasureStart::Waits);
                };
                // The account's own space goes with it whoever is in it.
                for organization in standing.alone_in.iter().chain(&standing.own_space) {
                    put_out_of_use(scope, &organization.id, now).await?;
                }
                Ok(ErasureStart::Begun(ended))
            })
            .await
    }

    /// The organizations an account has something in, by identifier: those it is a
    /// member of, those it is in a workspace or on a board of, those it made a link
    /// into, those it made, and its own space, whoever is a member of that.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    #[expect(clippy::disallowed_methods, reason = "erasure lists user memberships")]
    pub async fn organizations_of_account(&self, user_id: &str) -> Result<Vec<String>, StoreError> {
        self.system()
            .with_conn(async |scope| {
                let mut sql = scope.sql("SELECT org_id FROM organization_members WHERE user_id = ");
                sql.bind(Id(user_id))
                    .push(
                        " UNION SELECT w.org_id FROM workspace_members AS wm \
                         JOIN workspaces AS w ON w.id = wm.workspace_id WHERE wm.user_id = ",
                    )
                    .bind(Id(user_id))
                    .push(&scope.same_organization(&[("wm", "w")]))
                    .push(
                        " UNION SELECT w.org_id FROM container_members AS cm \
                         JOIN containers AS c ON c.id = cm.container_id \
                         JOIN workspaces AS w ON w.id = c.workspace_id WHERE cm.user_id = ",
                    )
                    .bind(Id(user_id))
                    .push(&scope.same_organization(&[("cm", "c"), ("c", "w")]))
                    .push_bind(
                        " UNION SELECT org_id FROM invitations WHERE created_by = ",
                        Id(user_id),
                    )
                    .push_bind(
                        " UNION SELECT id FROM organizations WHERE owner_id = ",
                        Id(user_id),
                    )
                    // One it made and has no place in any more: it names the account.
                    .push_bind(
                        " UNION SELECT id FROM organizations WHERE created_by = ",
                        Id(user_id),
                    )
                    .push(" ORDER BY 1");
                scope.all(sql).await
            })
            .await
    }

    /// Takes an account whose erasing began out of the handle's organization: the
    /// server's own doing where its wait ran out, its operator's where they said so,
    /// and recorded as that.
    ///
    /// The account's own space goes with everything in it, in use or not and whoever
    /// is in it. An organization that was put out of use for this account, its only
    /// person and its administrator, and still has nobody else, goes the same way, as
    /// a workspace removed for good goes ([`Store::purge_workspace`]): its files are
    /// doomed. One put out of use for another account, in which this one has something
    /// left, is that account's to take along or to keep. Otherwise the account leaves
    /// each workspace of the organization, in use or in the trash, with its roles on
    /// the boards there, its places in the sidebar and what it follows; a
    /// board it was the only admin of passes to the oldest other administrator of the
    /// workspace who is in it on their own account (not as the organization's), and
    /// that is recorded; with no such administrator the board is left for whoever
    /// administers the workspace next, and a workspace it alone administered for an
    /// administrator of the organization, both told to the caller. Then it leaves the
    /// organization, which names it no more as who made it, and the links it made
    /// there that nobody used, and that no other link was made like, go. What it wrote
    /// stays.
    ///
    /// Nothing happens for an account whose erasing did not begin.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`] if the handle names none, and
    /// [`StoreError::Database`] if a statement fails; nothing is changed then.
    pub async fn erase_account_from_organization(
        &self,
        user_id: &str,
        erasing: Erasing,
    ) -> Result<LeftFrom, StoreError> {
        let actor = &match erasing {
            Erasing::AfterTheWait => AuditActor::Server,
            Erasing::AtOnce => AuditActor::ServerOperator,
        };
        self.transaction(async |scope| {
            let held = crate::org_erasure::hold_for_removal(scope).await?;
            let held_org = held.org();
            if !is_being_erased(scope, user_id).await? {
                return Ok(LeftFrom::default());
            }
            let org_id = scope.org_id().ok_or(StoreError::NoOrganization)?;
            let mut erased = LeftFrom::default();
            if is_own_space_of(scope, user_id).await? {
                erased.removed = Some(crate::org_erasure::remove_organization(scope, held).await?);
                erased.removed_own_space = true;
                ErasureInitiator::mark_personal_space_erased(scope, user_id).await?;
                return Ok(erased);
            }
            if is_out_of_use(scope).await? && administers_organization(scope, user_id).await? {
                if !account_deletion::has_other_people(scope, &org_id, user_id).await? {
                    erased.removed =
                        Some(crate::org_erasure::remove_organization(scope, held).await?);
                    return Ok(erased);
                }
                // Somebody came in between the question and the mark: the
                // organization is theirs to keep.
                put_back_in_use(scope).await?;
                erased.kept_for_newcomer = true;
            }
            leave_every_workspace(scope, user_id, actor, &mut erased).await?;
            let zeroed = leave_organization(scope, held_org, user_id, "").await?;
            erased.zeroed_blob_paths.extend(zeroed);
            // Who made the organization is nobody's to know once the account is gone: an
            // erased account makes none, and is counted none. One that leaves of its own
            // accord is counted still.
            let mut sql =
                scope.sql("UPDATE organizations SET created_by = NULL WHERE created_by = ");
            sql.bind(Id(user_id)).push_bind(" AND id = ", Id(&org_id));
            scope.execute(sql).await?;
            Ok(erased)
        })
        .await
    }

    /// Ends the erasing of an account at `now`, removing personal data, token names,
    /// unused links, and audit identities and leaving only the tombstoned user row.
    /// Returns [`ErasureEnd::StillPlaced`] while the account still belongs to an org.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a statement fails; nothing is changed then.
    #[cfg(any(test, feature = "test-util"))]
    pub async fn finish_account_erasure(
        &self,
        user_id: &str,
        now: i64,
    ) -> Result<ErasureEnd, StoreError> {
        self.finish_account_erasure_with_audit(
            user_id,
            now,
            ErasureAudit {
                kind: fvoci_model::PrivacyDestructionKind::AccountErasedGrace,
                actor_channel: fvoci_model::PrivacyDestructionChannel::Housekeeping,
                actor_user_id: None,
                personal_space_destroyed: true,
            },
            None,
        )
        .await
    }

    /// Ends account erasure at `now` and atomically records `privacy_destruction_log`,
    /// `admin_privilege_log` (if admin), and optional `operator_audit_log`. Persisted
    /// initiator metadata from [`Store::begin_account_erasure_with_initiator`] takes
    /// precedence over `audit`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a statement fails; nothing is changed then.
    #[expect(clippy::disallowed_methods, reason = "erasure finish checks user orgs")]
    pub async fn finish_account_erasure_with_audit(
        &self,
        user_id: &str,
        now: i64,
        audit: ErasureAudit<'_>,
        operator_audit: Option<&NewOperatorAudit<'_>>,
    ) -> Result<ErasureEnd, StoreError> {
        self.system()
            .transaction(async |scope| {
                let turn = link_locks::take_turn(scope).await?;
                let addresses = personal::addresses_of(scope, user_id).await?;
                personal::hold_organizations_of_links_to(scope, turn, &addresses).await?;
                let mut sql = scope.sql(
                    "SELECT erase_started_at, erased_at, is_admin, erase_kind, \
                     erase_actor_channel, erase_actor_user_id, erase_personal_space \
                     FROM users WHERE id = ",
                );
                sql.bind(Id(user_id));
                sql.push_lock(scope.row_lock(LockRank::Users, user_id, RowLock::Update));
                let Some(row) = scope.fetch_optional(sql).await? else {
                    return Ok(ErasureEnd::NotBegun);
                };
                if row.opt_time(1)?.is_some() {
                    if let Some(entry) = operator_audit {
                        operator_compliance::record_operator_audit_in_tx(scope, entry).await?;
                    }
                    return Ok(ErasureEnd::ErasedBefore);
                }
                if row.opt_time(0)?.is_none() {
                    return Ok(ErasureEnd::NotBegun);
                }
                let was_admin = row.bool(2)?.then_some(());
                let persisted_own_space = row.bool(6)?;
                let persisted = ErasureInitiator::from_row_at(&row, 3, 4, 5, 6)?;
                if has_a_place(scope, user_id).await? {
                    return Ok(ErasureEnd::StillPlaced);
                }
                personal::forget_addresses(scope, &addresses).await?;
                // A trial of pending provider settings it started and did not end.
                let mut sql = scope.sql("DELETE FROM oidc_login_flows WHERE pending_by = ");
                sql.bind(Id(user_id));
                scope.execute(sql).await?;
                let mut sql = scope.sql(
                    "UPDATE audit_log SET identity = NULL WHERE identity IS NOT NULL \
                     AND (actor_id = ",
                );
                sql.bind(Id(user_id))
                    .push_bind(" OR subject_id = ", Id(user_id))
                    .push(")");
                scope.execute(sql).await?;
                personal::forget_erased_actors(scope, user_id).await?;
                let counts = personal::delete_personal_rows(scope, user_id).await?;
                personal::de_identify_notices(scope, user_id).await?;
                let mut sql = scope.sql(
                    "UPDATE users SET username = '', email = '', email_verified_at = NULL, \
                     display_name = '', custom_name = '', first_name = '', last_name = '', \
                     latin_first_name = '', latin_last_name = '', title = '', credentials = '', \
                     name_shown = 'name', password_hash = '', delete_after = NULL, \
                     terms_version = NULL, terms_accepted_at = NULL, privacy_version = NULL, \
                     privacy_accepted_at = NULL, age_confirmed_at = NULL, \
                     processing_suspended_at = NULL, processing_suspended_reason = NULL, \
                     origin_org_name = NULL, origin_at = NULL, erase_personal_space = false, \
                     is_admin = ",
                );
                sql.bind(false)
                    .push_bind(", erased_at = ", Time(now))
                    .push_bind(", updated_at = ", Time(now))
                    .push_bind(" WHERE id = ", Id(user_id));
                scope.execute(sql).await?;
                let mut effective = persisted
                    .as_ref()
                    .map_or(audit, |o| o.override_audit(audit));
                effective.personal_space_destroyed |= persisted_own_space;
                operator_compliance::record_account_erasure_registers(
                    scope, user_id, was_admin, counts, effective, now,
                )
                .await?;
                if let Some(entry) = operator_audit {
                    operator_compliance::record_operator_audit_in_tx(scope, entry).await?;
                }
                Ok(ErasureEnd::Erased)
            })
            .await
    }
}
