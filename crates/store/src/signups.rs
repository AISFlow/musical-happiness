//! Registrations whose email address is not confirmed yet: no account, nobody's, in no
//! organization, until the link of their mail confirms them; removed seven days after
//! they were made if it never does.

mod rows;
mod types;

pub use types::{Confirmed, Proof, Signup, SignupLookup, SignupStart, Started};

use std::collections::BTreeSet;

use fvoci_model::User;

use crate::Store;
use crate::accounts::{self, Founding, FoundingPolicy};
use crate::db::{Id, Scope, Time};
use crate::error::StoreError;
use crate::link_locks::{self};
use crate::mail_outbox::{self, ClaimedMail, MailRenewal, NewMail};
use crate::operator_compliance::NewOperatorAudit;
use crate::server_lock::ServerFence;
pub(crate) use rows::{
    claim_account_names, discard_at_address, discard_of_browser, hold_names,
    record_signup_audit_in_tx, signup_has_names, take,
};
use rows::{find, give_back_use, hold_link_of, push_proof, remove_ended, renewal};

/// A registration waits seven days for its address to be confirmed, in milliseconds.
pub const SIGNUP_LIFETIME_MILLIS: i64 = 7 * 24 * 60 * 60 * 1_000;

/// The link of a registration's mail confirms it for a day, in milliseconds.
pub const SIGNUP_LINK_LIFETIME_MILLIS: i64 = 24 * 60 * 60 * 1_000;

/// The key of the lock that account names are claimed under: an account
/// and a registration are two tables, which no unique index holds together.
const ACCOUNT_NAMES_LOCK: i64 = 0x6676_6f63_6e61_6d65;

/// The columns of a registration, in the order [`Signup::from_row`] reads them.
const COLUMNS: &str = "id, username, email, display_name, password_hash, language, \
    organization_name, created_at, expires_at, invitation_id, invitation_org_id, browser_hash, \
    terms_version, privacy_version, consented_at, age_confirmed";

impl Store {
    /// Stores a registration whose address is to be confirmed, holding its handle and
    /// address; one that chose no handle (an empty `username`) is given the first free
    /// one its address makes that is not `skip_handle` (its password, see
    /// `handles::settle`), which `signup` is updated to. The registrations that ended
    /// by `now` go first, and so does the one
    /// made before from the same browser, whose marker has the digest `replacing`: its
    /// name and address are free for this one, and the use of a link it was made by is
    /// given back. All of it happens or none: a registration that is refused replaces
    /// nothing.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Conflict`] if an account, deleted or not, or another
    /// registration that has not ended has the name or the address, in any letter
    /// case; and [`StoreError::Database`] if a statement fails.
    #[expect(
        clippy::disallowed_methods,
        reason = "signup checks invite across orgs"
    )]
    pub async fn create_signup(
        &self,
        signup: &mut Signup,
        replacing: Option<&str>,
        now: i64,
        skip_handle: Option<&str>,
        mail: Option<NewMail<'_>>,
    ) -> Result<(), StoreError> {
        self.system()
            .transaction(async |scope| {
                // The clean-up may hold a link, and what is replaced another.
                let replacing = match replacing {
                    Some(browser) => Some((browser, link_locks::take_turn(scope).await?)),
                    None => None,
                };
                let turn = replacing.map(|(_, turn)| turn);
                remove_ended(scope, now, turn, BTreeSet::new()).await?;
                if let Some((browser, turn)) = replacing {
                    discard_of_browser(scope, browser, turn).await?;
                }
                hold_names(scope, signup, skip_handle).await?;
                if let Some(mail) = mail {
                    mail_outbox::insert_mail(scope, &mail).await?;
                }
                Ok(())
            })
            .await
    }

    /// The registration `proof` names, if it has not ended by `now`, nor its link.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    pub async fn signup_of(
        &self,
        proof: Proof<'_>,
        now: i64,
    ) -> Result<Option<Signup>, StoreError> {
        self.with_conn(async |scope| find(scope, proof, now).await)
            .await
    }

    /// The registration a login names, if it has not ended by `now`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    pub async fn live_signup(
        &self,
        lookup: SignupLookup<'_>,
        now: i64,
    ) -> Result<Option<Signup>, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope.sql(["SELECT ", COLUMNS, " FROM signups WHERE "]);
            match lookup {
                SignupLookup::Username(name) => sql.push_bind("lower(username) = lower(", name),
                SignupLookup::Email(email) => sql.push_bind("lower(email) = lower(", email),
            };
            sql.push_bind(") AND expires_at > ", Time(now));
            scope.first(sql).await
        })
        .await
    }

    /// Gives the registration `signup_id` a new link that confirms it for a day from
    /// `now`, under the digest `digest`, for its confirmation message `mail` as its
    /// attempt comes under `fence`: the link it had before confirms nothing any more.
    /// Returns [`MailRenewal::Renewed`] with the username if it did;
    /// [`MailRenewal::Withdrawn`] while `mail` is still held if the registration is gone,
    /// ended, or superseded by a message queued after `mail`; or [`MailRenewal::NotHeld`]
    /// if `mail`'s lease or `fence` was lost (so a stale claim never overwrites a
    /// reclaimed worker's link).
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a statement fails.
    pub async fn renew_signup_link_for(
        &self,
        fence: &ServerFence,
        mail: &ClaimedMail,
        signup_id: &str,
        digest: &str,
        now: i64,
    ) -> Result<MailRenewal<String>, StoreError> {
        self.transaction(async |scope| {
            let mut sql = renewal(scope, signup_id, digest, now, Some((fence, mail)));
            sql.push(" RETURNING username");
            if let Some(username) = scope.first::<String>(sql).await? {
                return Ok(MailRenewal::Renewed(username));
            }
            if mail_outbox::is_still_claimed(scope, fence, mail).await? {
                Ok(MailRenewal::Withdrawn)
            } else {
                Ok(MailRenewal::NotHeld)
            }
        })
        .await
    }

    /// Gives the registration `signup_id` a new link as
    /// [`Store::renew_signup_link_for`] does, for no message: for tests of the link.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the statement fails.
    #[cfg(any(test, feature = "test-util"))]
    pub async fn renew_signup_link(
        &self,
        signup_id: &str,
        digest: &str,
        now: i64,
    ) -> Result<Option<String>, StoreError> {
        self.with_write_conn(async |scope| {
            let mut sql = renewal(scope, signup_id, digest, now, None);
            sql.push(" RETURNING username");
            scope.first(sql).await
        })
        .await
    }

    /// Confirms the registration `proof` names at `now`: makes its account, under its
    /// identifier, and starts its organization as `founding` says, the account its
    /// administrator and of its first workspace, as [`Store::sign_up`] does; and
    /// removes the registration. All of it happens or none. Of two confirmations at
    /// once, one confirms and the other finds nothing.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFirstUser`] if [`Founding::First`] is asked and the
    /// instance has had its first user, and the registration stays; otherwise as
    /// [`Store::sign_up`].
    pub async fn confirm_signup(
        &self,
        signup: &Signup,
        proof: Proof<'_>,
        founding: Founding,
        now: i64,
    ) -> Result<Option<Confirmed>, StoreError> {
        let SignupStart::Organization(name) = &signup.start else {
            return Err(StoreError::not_found("registration of its own"));
        };
        let existing = match founding {
            Founding::First => self.instance_organization().await?,
            Founding::New => None,
        };
        let place = accounts::OrgPlace::of(existing.as_deref());
        let org_id = existing.unwrap_or_else(fvoci_model::new_id);
        self.for_org(&org_id)?
            .transaction(async |scope| {
                if !take(scope, &signup.id, proof, now).await? {
                    return Ok(None);
                }
                let mut user = signup.to_account();
                user.email_verified_at = Some(now);
                // A confirmed registration has its handle: nothing is made, or skipped.
                let workspace_id =
                    accounts::found(scope, &mut user, name, founding, place, None).await?;
                Ok(Some(Confirmed {
                    user,
                    org_id: org_id.clone(),
                    workspace_id,
                    container_id: None,
                    start: Started::Organization,
                }))
            })
            .await
    }

    /// Confirms the registration `proof` names at `now` under `policy` in a single
    /// transaction on fresh and already-bootstrapped instances, with `operator_audit`
    /// (its `subject_user_id` bound to the account made), if given, in it too.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFirstUser`] when `policy` is
    /// [`FoundingPolicy::FirstOnly`] and the instance already has its first user, and
    /// otherwise the same errors as [`Store::confirm_signup`].
    pub async fn confirm_signup_with_policy(
        &self,
        signup: &Signup,
        proof: Proof<'_>,
        policy: FoundingPolicy,
        now: i64,
        operator_audit: Option<&NewOperatorAudit<'_>>,
    ) -> Result<Option<Confirmed>, StoreError> {
        let SignupStart::Organization(name) = &signup.start else {
            return Err(StoreError::not_found("registration of its own"));
        };
        let existing = self.unclaimed_instance_organization().await?;
        match policy {
            FoundingPolicy::FirstOnly => {
                let place = accounts::OrgPlace::of(existing.as_deref());
                let org_id = existing.unwrap_or_else(fvoci_model::new_id);
                self.confirm_founding_tx(
                    &org_id,
                    signup,
                    proof,
                    now,
                    operator_audit,
                    async |scope, user| {
                        accounts::found(scope, user, name, Founding::First, place, None).await
                    },
                )
                .await
            }
            FoundingPolicy::FirstOrNew => {
                if let Some(existing_org_id) = existing {
                    let result = self
                        .confirm_founding_tx(
                            &existing_org_id,
                            signup,
                            proof,
                            now,
                            operator_audit,
                            async |scope, user| {
                                accounts::found(
                                    scope,
                                    user,
                                    name,
                                    Founding::First,
                                    accounts::OrgPlace::Existing,
                                    None,
                                )
                                .await
                            },
                        )
                        .await;
                    if !matches!(result, Err(StoreError::NotFirstUser)) {
                        return result;
                    }
                }
                let org_id = fvoci_model::new_id();
                self.confirm_founding_tx(
                    &org_id,
                    signup,
                    proof,
                    now,
                    operator_audit,
                    async |scope, user| accounts::found_first_or_new(scope, user, name, None).await,
                )
                .await
            }
        }
    }

    async fn confirm_founding_tx<F>(
        &self,
        org_id: &str,
        signup: &Signup,
        proof: Proof<'_>,
        now: i64,
        operator_audit: Option<&NewOperatorAudit<'_>>,
        create_org: F,
    ) -> Result<Option<Confirmed>, StoreError>
    where
        F: AsyncFnOnce(&mut Scope<'_>, &mut User) -> Result<String, StoreError>,
    {
        self.for_org(org_id)?
            .transaction(async |scope| {
                if !take(scope, &signup.id, proof, now).await? {
                    return Ok(None);
                }
                let mut user = signup.to_account();
                user.email_verified_at = Some(now);
                let workspace_id = create_org(scope, &mut user).await?;
                record_signup_audit_in_tx(scope, operator_audit, &user.id).await?;
                Ok(Some(Confirmed {
                    user,
                    org_id: org_id.to_owned(),
                    workspace_id,
                    container_id: None,
                    start: Started::Organization,
                }))
            })
            .await
    }

    /// Confirms the registration `proof` names at `now`, which starts no
    /// organization: makes its account, under its identifier, with its own space and
    /// nothing besides, as [`Store::sign_up_alone`] does; and removes the
    /// registration. All of it happens or none. Of two confirmations at once, one
    /// confirms and the other finds nothing. `operator_audit`, if given, is recorded
    /// (with `subject_user_id` bound to the created account ID) in the same transaction.
    ///
    /// # Errors
    ///
    /// As [`Store::sign_up_alone`], and the registration stays;
    /// [`StoreError::NotFound`] for a registration that starts something.
    pub async fn confirm_signup_alone(
        &self,
        signup: &Signup,
        proof: Proof<'_>,
        now: i64,
        operator_audit: Option<&NewOperatorAudit<'_>>,
    ) -> Result<Option<Confirmed>, StoreError> {
        if signup.start != SignupStart::Alone {
            return Err(StoreError::not_found("registration that starts nothing"));
        }
        self.scoped(crate::Tenant::Unset)
            .transaction(async |scope| {
                if !take(scope, &signup.id, proof, now).await? {
                    return Ok(None);
                }
                let mut user = signup.to_account();
                user.email_verified_at = Some(now);
                let own = accounts::alone(scope, &mut user, None).await?;
                record_signup_audit_in_tx(scope, operator_audit, &user.id).await?;
                Ok(Some(Confirmed {
                    user,
                    org_id: own.org_id,
                    workspace_id: own.workspace_id,
                    container_id: None,
                    start: Started::Alone,
                }))
            })
            .await
    }

    /// Removes the registration `proof` names at `now`, unconfirmed: its name and
    /// address are free again, and the use of a link it was made by is given back.
    /// Says whether there was one.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a statement fails.
    #[expect(
        clippy::disallowed_methods,
        reason = "signup discard updates invite org"
    )]
    pub async fn discard_signup(&self, proof: Proof<'_>, now: i64) -> Result<bool, StoreError> {
        self.system()
            .transaction(async |scope| {
                let Some(signup) = find(scope, proof, now).await? else {
                    return Ok(false);
                };
                // The link before the registration, as a registration by it is made;
                // the use goes back only with the registration that took it.
                hold_link_of(scope, &signup, None).await?;
                if !take(scope, &signup.id, proof, now).await? {
                    return Ok(false);
                }
                give_back_use(scope, &signup).await?;
                Ok(true)
            })
            .await
    }

    /// Whether the link of the registration `signup_id` is still the one of `digest`,
    /// and confirms it at `now`: a newer mail, or a confirmation, ends it.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    pub async fn signup_link_stands(
        &self,
        signup_id: &str,
        digest: &str,
        now: i64,
    ) -> Result<bool, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope.sql("SELECT 1 FROM signups WHERE id = ");
            sql.bind(Id(signup_id)).push(" AND ");
            push_proof(&mut sql, Proof::Link(digest), now);
            sql.push_bind(" AND expires_at > ", Time(now));
            scope.exists(sql).await
        })
        .await
    }

    /// Removes every registration of its own, which would start an organization or an
    /// account in none: on a server of one organization once it has its first user,
    /// none of them can, and their names and addresses are free again. Returns how
    /// many went.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the statement fails.
    pub async fn remove_founding_signups(&self) -> Result<u64, StoreError> {
        self.with_write_conn(async |scope| {
            let sql = scope.sql("DELETE FROM signups WHERE organization_name IS NOT NULL");
            scope.execute(sql).await
        })
        .await
    }

    /// Removes the registrations that ended unconfirmed by `now`, and the links of
    /// the others that ended: their names and addresses are free again. The changes of
    /// an account's address that ended unconfirmed go with them. Returns how many
    /// registrations went.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a statement fails; nothing is removed then.
    #[expect(clippy::disallowed_methods, reason = "expired signup sweep spans orgs")]
    pub async fn remove_ended_signups(&self, now: i64) -> Result<u64, StoreError> {
        self.system()
            .transaction(async |scope| {
                // The registrations by links whose mail's link ended are written too,
                // which a deletion of their links deletes: after their organizations'
                // rows. One by a link of another organization, made meanwhile, waits
                // for the next clean-up.
                let mut sql = scope.sql(
                    "SELECT DISTINCT invitation_org_id FROM signups WHERE token_expires_at <= ",
                );
                sql.bind(Time(now))
                    .push(" AND invitation_org_id IS NOT NULL");
                let mailed: BTreeSet<String> = scope.all(sql).await?;
                let removed = remove_ended(scope, now, None, mailed.clone()).await?;
                let mut links =
                    scope.sql("UPDATE signups SET token_hash = NULL, token_expires_at = NULL");
                links
                    .push_bind(" WHERE token_expires_at <= ", Time(now))
                    .push(" AND (invitation_org_id IS NULL");
                if !mailed.is_empty() {
                    links
                        .push(" OR invitation_org_id IN (")
                        .bind_list(mailed.iter().map(|org_id| Id(org_id)))
                        .push(")");
                }
                links.push(")");
                scope.execute(links).await?;
                crate::email_change::delete_expired(scope, now).await?;
                crate::email_revert::delete_expired(scope, now).await?;
                Ok(removed)
            })
            .await
    }
}
