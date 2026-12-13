//! EDU self-service academic email verification (`edu_verification_requests`,
//! `edu_verifications`).
//!
//! Neither table stores an academic email address: only the HMAC-SHA256 keyed digest
//! (`address_digest`) and timestamps. Cross-organization anti-Sybil caps (per verified
//! user and per academic address digest) are checked atomically under an advisory
//! transaction lock before queueing and again upon confirmation.

use fvoci_model::{AuditAction, MailKind, MailOutcome, OrgRole};

use crate::Store;
use crate::audit::{self, AuditEntry};
use crate::db::{Id, LockRank, RowLock, Scope, Sql, Time};
use crate::entitlements::{
    can_self_verify_edu, count_active_edu_orgs_by_digest, count_active_edu_orgs_by_user,
    upgrade_free_to_edu,
};
use crate::error::StoreError;
use crate::mail_outbox::{self, ClaimedMail, MailRenewal, NewMail};
use crate::server_lock::ServerFence;
use crate::signups::{SIGNUP_LIFETIME_MILLIS, SIGNUP_LINK_LIFETIME_MILLIS};

/// How long an unconfirmed EDU verification request lasts (7 days).
pub const EDU_REQUEST_LIFETIME_MILLIS: i64 = SIGNUP_LIFETIME_MILLIS;

/// How long a mailed EDU verification link lasts (24 hours).
pub const EDU_LINK_LIFETIME_MILLIS: i64 = SIGNUP_LINK_LIFETIME_MILLIS;

/// Advisory transaction lock serializing EDU self-service anti-Sybil cap checks and
/// upgrades across organizations.
const EDU_VERIFY_LOCK: i64 = 0x6676_6f63_6564_7531;

/// Inputs to [`Store::request_edu_verification`].
#[derive(Debug, Clone, Copy)]
pub struct EduVerificationRequest<'a> {
    /// The organization requesting EDU.
    pub org_id: &'a str,
    /// The administrator submitting the request.
    pub user_id: &'a str,
    /// Keyed HMAC-SHA256 hex digest of the canonical academic email address.
    pub address_digest: &'a str,
    /// Maximum active EDU organizations per user and per academic address digest.
    pub max_orgs: u32,
    /// Current time in milliseconds since the Unix epoch.
    pub now: i64,
    /// Outgoing verification email queued in the same transaction.
    pub mail: NewMail<'a>,
}

/// Why [`Store::request_edu_verification`] refused to queue a verification request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EduRequestRefusal {
    /// Organization does not exist or caller is no longer its administrator.
    NotFound,
    /// Caller's own account email is not verified (`email_verified_at IS NULL`).
    AccountEmailUnverified,
    /// Organization is not on an eligible tier (only FREE may self-verify for EDU).
    NotEligible,
    /// Verified user already holds EDU on `max_orgs` active organizations.
    UserCapReached,
    /// Academic address already holds EDU on `max_orgs` active organizations.
    AddressCapReached,
}

/// Outcome of [`Store::request_edu_verification`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EduRequestOutcome {
    /// Verification request stored and email queued.
    Queued,
    /// Verification request was refused before queueing.
    Refused(EduRequestRefusal),
}

/// Outcome of [`Store::complete_edu_verification`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EduConfirmOutcome {
    /// Organization upgraded to EDU and recorded in `edu_verifications` and `audit_log`.
    Upgraded {
        /// Identifier of the upgraded organization.
        org_id: String,
    },
    /// Token is unknown, expired, superseded, or the requester/org is no longer valid.
    Invalid,
    /// Organization is no longer eligible (e.g. upgraded to TEAM/ENTERPRISE meanwhile).
    NotEligible,
    /// Anti-Sybil cap (per user or per academic address) was reached meanwhile.
    CapReached,
}

/// SQL predicate ensuring alias `r` (`edu_verification_requests`) still belongs to a live,
/// email-verified user who administers the live shared organization `r.org_id`.
const PENDING_REQUESTER_ELIGIBLE: &str = "\
    EXISTS (SELECT 1 FROM users AS u \
     WHERE u.id = r.user_id AND u.deleted_at IS NULL AND u.email_verified_at IS NOT NULL) \
    AND EXISTS (SELECT 1 FROM organizations AS org \
     JOIN organization_members AS m ON m.org_id = org.id \
     WHERE org.id = r.org_id AND org.deleted_at IS NULL \
     AND org.kind = 'shared' AND NOT org.is_system \
     AND m.user_id = r.user_id AND m.role = 'admin')";

const EDU_MAIL_MATCH: &str = "SELECT 1 FROM mail_outbox AS mo \
    WHERE mo.id = r.token_mail_id AND mo.org_id = r.org_id AND mo.kind = ";

/// Appends the `AND ...` conditions for an `edu_verification_requests AS r` row to be
/// actively pending at `now`: unexpired request, still-eligible admin requester, and either
/// a live token whose linked mail did not fail or an open queued mail delivery.
pub(crate) fn push_pending_edu_conditions(sql: &mut Sql, now: i64) {
    let kind = MailKind::EduVerification.as_str();
    let sent = MailOutcome::Sent.as_str();
    sql.push_bind(" AND r.expires_at > ", Time(now))
        .push_bind(
            " AND ((r.token_hash IS NOT NULL AND r.token_expires_at > ",
            Time(now),
        )
        .push(" AND (r.token_mail_id IS NULL OR NOT EXISTS (")
        .push(EDU_MAIL_MATCH)
        .bind(kind)
        .push_bind(" AND mo.outcome IS NOT NULL AND mo.outcome <> ", sent)
        .push("))) OR (r.token_mail_id IS NOT NULL AND EXISTS (")
        .push(EDU_MAIL_MATCH)
        .bind(kind)
        .push(" AND mo.outcome IS NULL))) AND ")
        .push(PENDING_REQUESTER_ELIGIBLE);
}

impl Store {
    /// When the handle's organization completed EDU self-service verification, if ever.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`] or [`StoreError::Database`].
    pub async fn edu_verified_at(&self) -> Result<Option<i64>, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope.sql("SELECT verified_at FROM edu_verifications WHERE org_id = ");
            sql.bind(scope.org()?);
            let Some(row) = scope.fetch_optional(sql).await? else {
                return Ok(None);
            };
            Ok(Some(row.time(0)?))
        })
        .await
    }

    /// Whether the handle's organization has an actionable EDU verification request waiting
    /// for confirmation or mail delivery at `now`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`] or [`StoreError::Database`].
    pub async fn has_pending_edu_request(&self, now: i64) -> Result<bool, StoreError> {
        self.with_conn(async |scope| {
            let mut sql =
                scope.sql("SELECT 1 FROM edu_verification_requests AS r WHERE r.org_id = ");
            sql.bind(scope.org()?);
            push_pending_edu_conditions(&mut sql, now);
            scope.exists(sql).await
        })
        .await
    }

    /// Starts an EDU self-service verification request and queues its verification mail.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a statement fails; nothing is written then.
    #[expect(
        clippy::disallowed_methods,
        reason = "anti-Sybil caps count active EDU organizations across tenants"
    )]
    pub async fn request_edu_verification(
        &self,
        request: EduVerificationRequest<'_>,
    ) -> Result<EduRequestOutcome, StoreError> {
        self.system()
            .transaction(async |scope| {
                lock_edu_verification(scope).await?;
                delete_expired_requests(scope, request.now).await?;
                if !is_live_shared_org_admin(scope, request.org_id, request.user_id).await? {
                    return Ok(EduRequestOutcome::Refused(EduRequestRefusal::NotFound));
                }
                if !account_email_verified(scope, request.user_id).await? {
                    return Ok(EduRequestOutcome::Refused(
                        EduRequestRefusal::AccountEmailUnverified,
                    ));
                }
                if !can_self_verify_edu(scope, request.org_id).await? {
                    return Ok(EduRequestOutcome::Refused(EduRequestRefusal::NotEligible));
                }
                let cap = u64::from(request.max_orgs);
                if count_active_edu_orgs_by_user(scope, request.user_id).await? >= cap {
                    return Ok(EduRequestOutcome::Refused(
                        EduRequestRefusal::UserCapReached,
                    ));
                }
                if count_active_edu_orgs_by_digest(scope, request.address_digest).await? >= cap {
                    return Ok(EduRequestOutcome::Refused(
                        EduRequestRefusal::AddressCapReached,
                    ));
                }
                upsert_request(scope, &request).await?;
                withdraw_open_edu_mail(scope, request.org_id, request.now).await?;
                mail_outbox::insert_mail(scope, &request.mail).await?;
                Ok(EduRequestOutcome::Queued)
            })
            .await
    }

    /// Renews the one-time link digest for a claimed `edu_verification` mail under `fence`.
    /// Returns the organization's name when renewed so the mail can name it.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a statement fails.
    #[expect(
        clippy::disallowed_methods,
        reason = "mail drain renews links across organizations under the server fence"
    )]
    pub async fn renew_edu_verification_link_for(
        &self,
        fence: &ServerFence,
        mail: &ClaimedMail,
        digest: &str,
        now: i64,
    ) -> Result<MailRenewal<String>, StoreError> {
        let (Some(org_id), Some(user_id)) = (mail.org_id.as_deref(), mail.user_id.as_deref())
        else {
            return Ok(MailRenewal::Withdrawn);
        };
        self.system()
            .transaction(async |scope| {
                let mut sql = scope.sql("UPDATE edu_verification_requests AS r SET token_hash = ");
                sql.bind(digest).push_bind(
                    ", token_expires_at = ",
                    Time(now.saturating_add(EDU_LINK_LIFETIME_MILLIS)),
                );
                mail_outbox::push_link_maker(&mut sql, mail);
                sql.push_bind(" WHERE r.org_id = ", Id(org_id))
                    .push_bind(" AND r.user_id = ", Id(user_id))
                    .push_bind(" AND r.token_mail_id = ", Id(&mail.id))
                    .push_bind(" AND r.expires_at > ", Time(now))
                    .push(" AND ")
                    .push(PENDING_REQUESTER_ELIGIBLE);
                mail_outbox::push_no_newer_maker(&mut sql, mail);
                mail_outbox::push_still_claimed(&mut sql, fence, mail);
                if scope.execute(sql).await? == 1 {
                    let mut name_sql = scope.sql("SELECT name FROM organizations WHERE id = ");
                    name_sql.bind(Id(org_id));
                    let name: String = scope.first(name_sql).await?.unwrap_or_default();
                    return Ok(MailRenewal::Renewed(name));
                }
                if mail_outbox::is_still_claimed(scope, fence, mail).await? {
                    Ok(MailRenewal::Withdrawn)
                } else {
                    Ok(MailRenewal::NotHeld)
                }
            })
            .await
    }

    /// Consumes an EDU verification token digest and atomically upgrades the organization
    /// from FREE to EDU, re-checking admin membership, verified account email, FREE tier,
    /// and both anti-Sybil caps.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a statement fails.
    #[expect(
        clippy::disallowed_methods,
        reason = "confirmation resolves the token and enforces cross-org anti-Sybil caps"
    )]
    pub async fn complete_edu_verification(
        &self,
        digest: &str,
        max_orgs: u32,
        now: i64,
    ) -> Result<EduConfirmOutcome, StoreError> {
        let known = self
            .system()
            .with_conn(async |scope| Ok(find_pending_by_token(scope, digest, now).await?.is_some()))
            .await?;
        if !known {
            return Ok(EduConfirmOutcome::Invalid);
        }
        self.system()
            .transaction(async |scope| {
                lock_edu_verification(scope).await?;
                let Some(pending) = find_pending_by_token(scope, digest, now).await? else {
                    return Ok(EduConfirmOutcome::Invalid);
                };
                // Hold organizations + organization_members (Organization) and users (Users)
                // BEFORE acquiring the organization plan lock (OrgPlan) so admin standing and
                // email verification cannot be revoked mid-commit and lock ordering matches
                // `issue_api_token` / `grant_plan` (Users < OrgPlan).
                if !lock_live_shared_org_admin(scope, &pending.org_id, &pending.user_id).await?
                    || !lock_verified_user(scope, &pending.user_id).await?
                {
                    return Ok(EduConfirmOutcome::Invalid);
                }
                let cap = u64::from(max_orgs);
                if count_active_edu_orgs_by_user(scope, &pending.user_id).await? >= cap
                    || count_active_edu_orgs_by_digest(scope, &pending.address_digest).await? >= cap
                {
                    return Ok(EduConfirmOutcome::CapReached);
                }
                if !upgrade_free_to_edu(scope, &pending.org_id, now).await? {
                    return Ok(EduConfirmOutcome::NotEligible);
                }
                record_edu_verification(scope, &pending, now).await?;
                delete_request(scope, &pending.org_id).await?;
                let entry = AuditEntry::new(
                    "",
                    &pending.user_id,
                    AuditAction::EduVerified,
                    &pending.org_id,
                );
                audit::record_entry_in(scope, &pending.org_id, &entry).await?;
                Ok(EduConfirmOutcome::Upgraded {
                    org_id: pending.org_id,
                })
            })
            .await
    }
}

struct PendingEdu {
    org_id: String,
    user_id: String,
    address_digest: String,
}

async fn lock_edu_verification(scope: &mut Scope<'_>) -> Result<(), StoreError> {
    scope
        .wait_for_turn(LockRank::EduTurn, "edu", EDU_VERIFY_LOCK)
        .await
}

async fn delete_expired_requests(scope: &mut Scope<'_>, now: i64) -> Result<(), StoreError> {
    let mut sql = scope.sql("DELETE FROM edu_verification_requests WHERE expires_at <= ");
    sql.bind(Time(now));
    scope.execute(sql).await?;
    Ok(())
}

async fn is_live_shared_org_admin(
    scope: &mut Scope<'_>,
    org_id: &str,
    user_id: &str,
) -> Result<bool, StoreError> {
    let mut sql = scope.sql(
        "SELECT 1 FROM organizations AS o \
         JOIN organization_members AS m ON m.org_id = o.id \
         WHERE o.id = ",
    );
    sql.bind(Id(org_id))
        .push(" AND o.deleted_at IS NULL AND o.kind = 'shared' AND NOT o.is_system")
        .push_bind(" AND m.user_id = ", Id(user_id))
        .push_bind(" AND m.role = ", OrgRole::Admin.as_str());
    scope.exists(sql).await
}

async fn account_email_verified(scope: &mut Scope<'_>, user_id: &str) -> Result<bool, StoreError> {
    let mut sql = scope.sql("SELECT 1 FROM users WHERE id = ");
    sql.bind(Id(user_id))
        .push(" AND deleted_at IS NULL AND email_verified_at IS NOT NULL");
    scope.exists(sql).await
}

/// Locks the live shared organization row and the requester's admin membership row (`FOR SHARE`,
/// both at [`LockRank::Organization`]) so admin standing cannot be revoked mid-commit.
async fn lock_live_shared_org_admin(
    scope: &mut Scope<'_>,
    org_id: &str,
    user_id: &str,
) -> Result<bool, StoreError> {
    let mut org_sql = scope.sql("SELECT 1 FROM organizations WHERE id = ");
    org_sql
        .bind(Id(org_id))
        .push(" AND deleted_at IS NULL AND kind = 'shared' AND NOT is_system");
    org_sql.push_lock(scope.row_lock(LockRank::Organization, org_id, RowLock::Share));
    if !scope.exists(org_sql).await? {
        return Ok(false);
    }
    let mut member_sql = scope.sql("SELECT 1 FROM organization_members WHERE org_id = ");
    member_sql
        .bind(Id(org_id))
        .push_bind(" AND user_id = ", Id(user_id))
        .push_bind(" AND role = ", OrgRole::Admin.as_str());
    member_sql.push_lock(scope.row_lock(LockRank::Organization, org_id, RowLock::Share));
    scope.exists(member_sql).await
}

/// Locks the requester's `users` row (`FOR SHARE`, [`LockRank::Users`]) before acquiring
/// `OrgPlan`, preventing email-verification/deletion races and deadlocks with `issue_api_token`.
async fn lock_verified_user(scope: &mut Scope<'_>, user_id: &str) -> Result<bool, StoreError> {
    let mut sql = scope.sql("SELECT 1 FROM users WHERE id = ");
    sql.bind(Id(user_id))
        .push(" AND deleted_at IS NULL AND email_verified_at IS NOT NULL");
    sql.push_lock(scope.row_lock(LockRank::Users, user_id, RowLock::Share));
    scope.exists(sql).await
}

async fn upsert_request(
    scope: &mut Scope<'_>,
    request: &EduVerificationRequest<'_>,
) -> Result<(), StoreError> {
    let mut sql = scope.sql(
        "INSERT INTO edu_verification_requests \
         (org_id, user_id, address_digest, created_at, expires_at, \
          token_mail_queued_at, token_mail_id) VALUES (",
    );
    sql.bind(Id(request.org_id))
        .push_bind(", ", Id(request.user_id))
        .push_bind(", ", request.address_digest)
        .push_bind(", ", Time(request.now))
        .push_bind(
            ", ",
            Time(request.now.saturating_add(EDU_REQUEST_LIFETIME_MILLIS)),
        )
        .push_bind(", ", Time(request.mail.now))
        .push_bind(", ", Id(request.mail.id))
        .push(
            ") ON CONFLICT (org_id) DO UPDATE SET \
             user_id = EXCLUDED.user_id, \
             address_digest = EXCLUDED.address_digest, \
             token_hash = NULL, \
             token_expires_at = NULL, \
             token_mail_queued_at = EXCLUDED.token_mail_queued_at, \
             token_mail_id = EXCLUDED.token_mail_id, \
             created_at = EXCLUDED.created_at, \
             expires_at = EXCLUDED.expires_at",
        );
    scope.execute(sql).await?;
    Ok(())
}

async fn withdraw_open_edu_mail(
    scope: &mut Scope<'_>,
    org_id: &str,
    now: i64,
) -> Result<(), StoreError> {
    let mut sql = scope.sql("UPDATE mail_outbox SET ");
    mail_outbox::push_outcome(&mut sql, MailOutcome::Withdrawn, now);
    sql.push(", recipient = '' WHERE org_id = ")
        .bind(Id(org_id))
        .push_bind(" AND kind = ", MailKind::EduVerification.as_str())
        .push(" AND outcome IS NULL");
    scope.execute(sql).await?;
    Ok(())
}

async fn find_pending_by_token(
    scope: &mut Scope<'_>,
    digest: &str,
    now: i64,
) -> Result<Option<PendingEdu>, StoreError> {
    let mut sql = scope.sql(
        "SELECT org_id, user_id, address_digest FROM edu_verification_requests \
         WHERE token_hash = ",
    );
    sql.bind(digest)
        .push_bind(" AND token_expires_at > ", Time(now))
        .push_bind(" AND expires_at > ", Time(now));
    let Some(row) = scope.fetch_optional(sql).await? else {
        return Ok(None);
    };
    Ok(Some(PendingEdu {
        org_id: row.id(0)?,
        user_id: row.id(1)?,
        address_digest: row.text(2)?,
    }))
}

async fn record_edu_verification(
    scope: &mut Scope<'_>,
    pending: &PendingEdu,
    now: i64,
) -> Result<(), StoreError> {
    let mut sql = scope.sql(
        "INSERT INTO edu_verifications (org_id, user_id, address_digest, verified_at) VALUES (",
    );
    sql.bind(Id(&pending.org_id))
        .push_bind(", ", Id(&pending.user_id))
        .push_bind(", ", pending.address_digest.as_str())
        .push_bind(", ", Time(now))
        .push(
            ") ON CONFLICT (org_id) DO UPDATE SET \
             user_id = EXCLUDED.user_id, \
             address_digest = EXCLUDED.address_digest, \
             verified_at = EXCLUDED.verified_at",
        );
    scope.execute(sql).await?;
    Ok(())
}

async fn delete_request(scope: &mut Scope<'_>, org_id: &str) -> Result<(), StoreError> {
    let mut sql = scope.sql("DELETE FROM edu_verification_requests WHERE org_id = ");
    sql.bind(Id(org_id));
    scope.execute(sql).await?;
    Ok(())
}
