//! Korean PIPA legal registers, instance policy versions, data subject consent/portability,
//! and SaaS operator compliance metadata queries.
//!
//! Strict boundary invariant: every query touching organization tables filters to
//! `o.kind = 'shared' AND o.is_system = false AND o.deleted_at IS NULL`. Personal spaces,
//! diaries, boards, wikis, courses, blocks, comments, and file contents are never read here.

mod package;
mod records;
mod registers;

pub use registers::canonical_destruction_reason;

use std::collections::HashMap;

use fvoci_model::{
    ConsentSource, OPERATOR_SEARCH_MAX_RESULTS, OperatorOverview, OperatorPolicies,
    OperatorSuspensionResult, OperatorUserOrganization, OperatorUserSummary, OrgRole,
    PersonalDataPackage, User,
};

use crate::Store;
use crate::db::{Id, Scope, Time};
use crate::error::StoreError;
use crate::sessions::{self, SessionsEnded};
use crate::users;
pub use records::{
    AgeConfirmation, AuditListScope, ErasureAudit, NewAdminPrivilege, NewConsent, NewOperatorAudit,
    NewPrivacyDestruction, PrivilegeChange, ReconsentInput, RegisterQuery, SuspensionAction,
    SuspensionApplied, SuspensionOutcome, VerifyEmailOutcome, subject_ref_hash,
};
pub(crate) use records::{
    ErasedCounts, record_account_erasure_registers, record_admin_privilege_in_tx,
    record_operator_audit_in_tx, record_privacy_destruction_in_tx, record_user_consent_in_tx,
};

impl Store {
    /// Reads the active instance policy versions (`terms_version`, `privacy_version`,
    /// `policy_updated_at`).
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    pub async fn instance_policies(&self) -> Result<OperatorPolicies, StoreError> {
        self.with_conn(async |scope| read_instance_policies(scope).await)
            .await
    }

    /// Updates the active instance policy versions (`terms_version`, `privacy_version`),
    /// stamps `policy_updated_at = now`, and optionally commits `audit` into
    /// `operator_audit_log` in the same transaction.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a statement fails.
    pub async fn update_instance_policies(
        &self,
        terms_version: &str,
        privacy_version: &str,
        now: i64,
        audit: Option<&NewOperatorAudit<'_>>,
    ) -> Result<OperatorPolicies, StoreError> {
        self.transaction(async |scope| {
            let mut sql = scope.sql("UPDATE instance SET terms_version = ");
            sql.bind(terms_version)
                .push_bind(", privacy_version = ", privacy_version)
                .push_bind(", policy_updated_at = ", Time(now))
                .push(" WHERE id = 1");
            scope.execute(sql).await?;
            let policies = read_instance_policies(scope).await?;
            if let Some(entry) = audit {
                record_operator_audit_in_tx(scope, entry).await?;
            }
            Ok(policies)
        })
        .await
    }

    /// Records explicit re-consent on `users` and appends a `reconsent` entry to
    /// `user_consent_log` in the same transaction.
    ///
    /// Idempotent: when the account already accepted the exact requested active policy
    /// versions and age confirmation, returns the existing user without duplicating a
    /// `user_consent_log` row.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::UserNotFound`] if no active user has `user_id`, and
    /// [`StoreError::Database`] if a statement fails.
    pub async fn record_reconsent(
        &self,
        user_id: &str,
        input: ReconsentInput<'_>,
    ) -> Result<User, StoreError> {
        self.transaction(async |scope| {
            users::lock_user(scope, user_id).await?;
            let current = users::get_user_by_id(scope, user_id).await?;
            let terms_already = input.terms_version.is_none_or(|version| {
                current.terms_accepted_at.is_some()
                    && current.terms_version.as_deref() == Some(version)
            });
            let privacy_already = input.privacy_version.is_none_or(|version| {
                current.privacy_accepted_at.is_some()
                    && current.privacy_version.as_deref() == Some(version)
            });
            let age_already = input.age_confirmation == AgeConfirmation::NotConfirmed
                || current.age_confirmed_at.is_some();
            if terms_already && privacy_already && age_already {
                return Ok(current);
            }
            let mut sql = scope.sql("UPDATE users SET updated_at = ");
            sql.bind(Time(input.now));
            if let Some(version) = input.terms_version {
                sql.push_bind(", terms_version = ", version)
                    .push_bind(", terms_accepted_at = ", Time(input.now));
            }
            if let Some(version) = input.privacy_version {
                sql.push_bind(", privacy_version = ", version)
                    .push_bind(", privacy_accepted_at = ", Time(input.now));
            }
            if input.age_confirmation == AgeConfirmation::Confirmed {
                sql.push_bind(", age_confirmed_at = ", Time(input.now));
            }
            sql.push_bind(" WHERE id = ", Id(user_id));
            scope.execute(sql).await?;

            record_user_consent_in_tx(
                scope,
                &NewConsent {
                    user_id,
                    terms_version: input.terms_version.unwrap_or_default(),
                    privacy_version: input.privacy_version.unwrap_or_default(),
                    age_confirmation: input.age_confirmation,
                    source: ConsentSource::Reconsent,
                    created_at: input.now,
                },
            )
            .await?;
            users::get_user_by_id(scope, user_id).await
        })
        .await
    }

    /// Returns `true` if `user_id` currently has `processing_suspended_at IS NOT NULL`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    pub async fn is_processing_suspended(&self, user_id: &str) -> Result<bool, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope
                .sql("SELECT 1 FROM users WHERE processing_suspended_at IS NOT NULL AND id = ");
            sql.bind(Id(user_id)).push(" LIMIT 1");
            scope.exists(sql).await
        })
        .await
    }

    /// Builds a PIPA Article 35 personal data package for `user_id`. Personal spaces,
    /// diaries, and customer content are strictly excluded.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the account does not exist or has been erased,
    /// and [`StoreError::Database`] if a query fails.
    #[expect(
        clippy::disallowed_methods,
        reason = "PIPA package spans user shared orgs"
    )]
    pub async fn personal_data_package(
        &self,
        user_id: &str,
        now: i64,
    ) -> Result<PersonalDataPackage, StoreError> {
        self.system()
            .with_conn(async |scope| package::read_package(scope, user_id, now).await)
            .await
    }

    /// Reads the SaaS operator compliance overview (metadata counts and active policy
    /// versions only; personal spaces are never counted).
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if any query fails.
    #[expect(
        clippy::disallowed_methods,
        reason = "operator overview counts shared orgs"
    )]
    pub async fn operator_overview(&self) -> Result<OperatorOverview, StoreError> {
        self.system()
            .with_conn(async |scope| {
                let active_user_count =
                    count_query(scope, "SELECT COUNT(*) FROM users WHERE deleted_at IS NULL")
                        .await?;
                let suspended_user_count = count_query(
                    scope,
                    "SELECT COUNT(*) FROM users \
                     WHERE deleted_at IS NULL AND processing_suspended_at IS NOT NULL",
                )
                .await?;
                let pending_deletion_user_count = count_query(
                    scope,
                    "SELECT COUNT(*) FROM users \
                     WHERE delete_after IS NOT NULL AND erased_at IS NULL",
                )
                .await?;
                let shared_organization_count = {
                    let mut sql = scope.sql(
                        "SELECT COUNT(*) FROM organizations \
                         WHERE kind = 'shared' AND deleted_at IS NULL AND is_system = ",
                    );
                    sql.bind(false);
                    scope.first(sql).await?.unwrap_or(0)
                };
                let uninspected_audit_count = count_query(
                    scope,
                    "SELECT COUNT(*) FROM operator_audit_log WHERE inspected_at IS NULL",
                )
                .await?;
                let sql = scope.sql(
                    "SELECT MAX(inspected_at) FROM operator_audit_log \
                     WHERE inspected_at IS NOT NULL",
                );
                let last_audit_inspected_at = scope
                    .fetch_optional(sql)
                    .await?
                    .map(|row| row.opt_time(0))
                    .transpose()?
                    .flatten();
                let policies = read_instance_policies(scope).await?;
                let valve = crate::signup_valve::read_signup_valve_in_tx(scope).await?;
                let waitlist_count =
                    count_query(scope, "SELECT COUNT(*) FROM signup_waitlist").await?;
                Ok(OperatorOverview {
                    active_user_count,
                    suspended_user_count,
                    pending_deletion_user_count,
                    shared_organization_count,
                    uninspected_audit_count,
                    last_audit_inspected_at,
                    terms_version: policies.terms_version,
                    privacy_version: policies.privacy_version,
                    policy_updated_at: policies.policy_updated_at,
                    signup_valve: valve.valve,
                    waitlist_count,
                })
            })
            .await
    }

    /// Searches non-erased accounts by exact ID or case-insensitive substring on
    /// `username`, `email`, or `display_name`, attaching only `shared` organization
    /// memberships (personal spaces are never returned).
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a query fails.
    #[expect(
        clippy::disallowed_methods,
        reason = "operator search lists shared orgs"
    )]
    pub async fn operator_search_users(
        &self,
        query: &str,
        limit: u32,
    ) -> Result<Vec<OperatorUserSummary>, StoreError> {
        let cap = i64::from(limit.clamp(1, OPERATOR_SEARCH_MAX_RESULTS));
        let needle = query.trim().to_lowercase();
        if needle.is_empty() || needle.contains('\0') {
            return Ok(Vec::new());
        }
        self.system()
            .with_conn(async |scope| {
                let mut sql = scope.sql(
                    "SELECT id, username, email, display_name, is_admin, email_verified_at, \
                     created_at, deleted_at, delete_after, processing_suspended_at, \
                     processing_suspended_reason, terms_version, privacy_version \
                     FROM users WHERE erased_at IS NULL AND (",
                );
                if fvoci_model::is_id(&needle) {
                    sql.push_bind("id = ", Id(&needle)).push(" OR ");
                }
                sql.push_bind("strpos(lower(username), ", needle.as_str())
                    .push(") > 0 OR ")
                    .push_bind("strpos(lower(email), ", needle.as_str())
                    .push(") > 0 OR ")
                    .push_bind("strpos(lower(display_name), ", needle.as_str())
                    .push_bind(") > 0) ORDER BY created_at DESC, id DESC LIMIT ", cap);
                let mut matched = Vec::new();
                for row in scope.fetch_all(sql).await? {
                    matched.push(OperatorUserSummary {
                        id: row.id(0)?,
                        username: row.text(1)?,
                        email: row.text(2)?,
                        display_name: row.text(3)?,
                        is_admin: row.bool(4)?,
                        email_verified_at: row.opt_time(5)?,
                        created_at: row.time(6)?,
                        deleted_at: row.opt_time(7)?,
                        delete_after: row.opt_time(8)?,
                        processing_suspended_at: row.opt_time(9)?,
                        processing_suspended_reason: row.opt_text(10)?,
                        terms_version: row.opt_text(11)?,
                        privacy_version: row.opt_text(12)?,
                        shared_organizations: Vec::new(),
                    });
                }
                attach_shared_organizations(scope, &mut matched).await?;
                Ok(matched)
            })
            .await
    }

    /// Sets or clears processing suspension on an active account, optionally committing
    /// `audit` into `operator_audit_log` in the same transaction.
    ///
    /// Suspending holds the instance lock and refuses (`SuspensionOutcome::LastAdmin`) if
    /// the target is the last active, unsuspended instance administrator. Active login
    /// sessions are ended while personal API tokens stay in place so token calls receive
    /// `403 processing_suspended`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::UserNotFound`] if no active user has `user_id`, and
    /// [`StoreError::Database`] if a statement fails.
    #[expect(
        clippy::disallowed_methods,
        reason = "invalidates user personal space visibility"
    )]
    pub async fn operator_set_processing_suspended(
        &self,
        user_id: &str,
        action: SuspensionAction<'_>,
        now: i64,
        audit: Option<&NewOperatorAudit<'_>>,
    ) -> Result<SuspensionOutcome, StoreError> {
        self.system()
            .transaction(async |scope| {
                let _held_instance = users::lock_instance(scope).await?;
                users::lock_user(scope, user_id).await?;
                let (suspended_at, suspended_reason, ended) = match action {
                    SuspensionAction::Suspend { reason } => {
                        let mut admin_sql = scope.sql("SELECT is_admin FROM users WHERE id = ");
                        admin_sql.bind(Id(user_id));
                        if scope.first::<bool>(admin_sql).await?.unwrap_or(false)
                            && !users::has_another_active_admin(scope, user_id).await?
                        {
                            return Ok(SuspensionOutcome::LastAdmin);
                        }
                        let mut sql = scope.sql("UPDATE users SET processing_suspended_at = ");
                        sql.bind(Time(now))
                            .push_bind(", processing_suspended_reason = ", reason)
                            .push_bind(", updated_at = ", Time(now))
                            .push_bind(" WHERE id = ", Id(user_id));
                        scope.execute(sql).await?;
                        let ended = sessions::end_sessions_for_suspension(scope, user_id).await?;
                        (Some(now), Some(reason.to_owned()), ended)
                    }
                    SuspensionAction::Resume => {
                        let mut sql = scope.sql(
                            "UPDATE users SET processing_suspended_at = NULL, \
                             processing_suspended_reason = NULL, updated_at = ",
                        );
                        sql.bind(Time(now)).push_bind(" WHERE id = ", Id(user_id));
                        scope.execute(sql).await?;
                        (None, None, SessionsEnded::none())
                    }
                };
                if let Some(space) = crate::directory::space_of(scope, user_id).await? {
                    scope.invalidate_visibility_of(&space)?;
                }
                if let Some(entry) = audit {
                    record_operator_audit_in_tx(scope, entry).await?;
                }
                Ok(SuspensionOutcome::Applied(SuspensionApplied {
                    result: OperatorSuspensionResult {
                        user_id: user_id.to_owned(),
                        processing_suspended_at: suspended_at,
                        processing_suspended_reason: suspended_reason,
                    },
                    ended,
                }))
            })
            .await
    }

    /// Marks an active user's email address as verified at `now`, optionally committing
    /// `audit` into `operator_audit_log` in the same transaction when the outcome is
    /// [`VerifyEmailOutcome::Verified`] or [`VerifyEmailOutcome::AlreadyVerified`].
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::UserNotFound`] if no active user has `user_id`, and
    /// [`StoreError::Database`] if a statement fails.
    pub async fn operator_verify_user_email(
        &self,
        user_id: &str,
        now: i64,
        audit: Option<&NewOperatorAudit<'_>>,
    ) -> Result<VerifyEmailOutcome, StoreError> {
        self.transaction(async |scope| {
            users::lock_user(scope, user_id).await?;
            let mut sql = scope.sql("SELECT email, email_verified_at FROM users WHERE id = ");
            sql.bind(Id(user_id));
            let Some(row) = scope.fetch_optional(sql).await? else {
                return Err(StoreError::UserNotFound(user_id.to_owned()));
            };
            if row.text(0)?.trim().is_empty() {
                return Ok(VerifyEmailOutcome::NoEmail);
            }
            let outcome = if row.opt_time(1)?.is_some() {
                VerifyEmailOutcome::AlreadyVerified
            } else {
                let mut update = scope.sql("UPDATE users SET email_verified_at = ");
                update
                    .bind(Time(now))
                    .push_bind(", updated_at = ", Time(now))
                    .push_bind(" WHERE id = ", Id(user_id));
                scope.execute(update).await?;
                VerifyEmailOutcome::Verified
            };
            if let Some(entry) = audit {
                record_operator_audit_in_tx(scope, entry).await?;
            }
            Ok(outcome)
        })
        .await
    }
}

async fn read_instance_policies(scope: &mut Scope<'_>) -> Result<OperatorPolicies, StoreError> {
    let sql = scope
        .sql("SELECT terms_version, privacy_version, policy_updated_at FROM instance WHERE id = 1");
    match scope.fetch_optional(sql).await? {
        Some(row) => Ok(OperatorPolicies {
            terms_version: row.text(0)?,
            privacy_version: row.text(1)?,
            policy_updated_at: row.opt_time(2)?,
        }),
        None => Ok(OperatorPolicies::default()),
    }
}

async fn count_query(scope: &mut Scope<'_>, query: &'static str) -> Result<i64, StoreError> {
    let sql = scope.sql(query);
    Ok(scope.first(sql).await?.unwrap_or(0))
}

async fn attach_shared_organizations(
    scope: &mut Scope<'_>,
    users: &mut [OperatorUserSummary],
) -> Result<(), StoreError> {
    if users.is_empty() {
        return Ok(());
    }
    let mut sql = scope.sql(
        "SELECT om.user_id, o.id, o.name, om.role \
         FROM organization_members AS om \
         JOIN organizations AS o ON o.id = om.org_id \
         WHERE om.user_id IN (",
    );
    sql.bind_list(users.iter().map(|user| Id(&user.id)))
        .push_bind(") AND o.kind = 'shared' AND o.is_system = ", false)
        .push(" AND o.deleted_at IS NULL ORDER BY om.created_at ASC, o.id ASC");
    let mut by_user: HashMap<String, Vec<OperatorUserOrganization>> = HashMap::new();
    for row in scope.fetch_all(sql).await? {
        let user_id = row.id(0)?;
        let role = row
            .text(3)?
            .parse::<OrgRole>()
            .map_err(|error| StoreError::Corrupt {
                column: "role",
                reason: error.to_string(),
            })?;
        by_user
            .entry(user_id)
            .or_default()
            .push(OperatorUserOrganization {
                org_id: row.id(1)?,
                name: row.text(2)?,
                role,
            });
    }
    for user in users {
        if let Some(orgs) = by_user.remove(&user.id) {
            user.shared_organizations = orgs;
        }
    }
    Ok(())
}
