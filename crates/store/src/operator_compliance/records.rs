//! What the operator's routes ask and answer, and the rows they leave in the registers: the
//! audit of the operator, the privileges, what was destroyed, the consents.

use fvoci_model::{
    AdminPrivilegeChannel, AdminPrivilegePage, ConsentSource, DestroyedItems,
    OPERATOR_REGISTER_DEFAULT_LIMIT, OPERATOR_REGISTER_MAX_LIMIT, OperatorAuditChannel,
    OperatorAuditDetail, OperatorAuditInspectResult, OperatorAuditOutcome, OperatorAuditPage,
    OperatorSuspensionResult, PrivacyDestructionChannel, PrivacyDestructionKind,
    PrivacyDestructionPage, new_id,
};
use serde_json::json;

use super::registers;
use crate::Store;
use crate::db::{Id, OptId, Param, Scope, Time};
use crate::error::StoreError;
use crate::operator_compliance::registers::canonical_destruction_reason;
use crate::sessions::SessionsEnded;

/// Whether a privilege log entry grants or revokes instance administrator rights.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrivilegeChange {
    /// Administrator rights were granted.
    Grant,
    /// Administrator rights were revoked.
    Revoke,
}

impl PrivilegeChange {
    const fn is_granted(self) -> bool {
        matches!(self, Self::Grant)
    }
}

/// Whether 14+ age confirmation was recorded in a consent event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgeConfirmation {
    /// The subject confirmed being at least 14 years old.
    Confirmed,
    /// Age confirmation was not asserted.
    NotConfirmed,
}

impl AgeConfirmation {
    const fn as_bool(self) -> bool {
        matches!(self, Self::Confirmed)
    }
}

/// Requested processing suspension change for an account (PIPA Article 37).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SuspensionAction<'a> {
    /// Suspend processing with a non-empty reason and terminate active sessions.
    Suspend {
        /// Recorded suspension reason.
        reason: &'a str,
    },
    /// Lift processing suspension so the account may resume normal activity.
    Resume,
}

/// Filter for listing `operator_audit_log`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuditListScope {
    /// Include both inspected and uninspected entries.
    All,
    /// Return only entries awaiting monthly inspection (`inspected_at IS NULL`).
    UninspectedOnly,
}

/// Cursor pagination input for legal register listings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RegisterQuery<'a> {
    /// Maximum entries requested (`1..=OPERATOR_REGISTER_MAX_LIMIT`).
    pub limit: u32,
    /// Exclusive cursor entry ID from `next_before` of the previous page.
    pub before: Option<&'a str>,
}

impl RegisterQuery<'_> {
    pub(super) fn clamped_limit(self) -> usize {
        let raw = if self.limit == 0 {
            OPERATOR_REGISTER_DEFAULT_LIMIT
        } else {
            self.limit.min(OPERATOR_REGISTER_MAX_LIMIT)
        };
        usize::try_from(raw).unwrap_or(50)
    }
}

/// Input for inserting a row into `operator_audit_log`.
#[derive(Debug, Clone)]
pub struct NewOperatorAudit<'a> {
    /// Authenticated operator user ID (`None` for Unix socket commands).
    pub actor_user_id: Option<&'a str>,
    /// Channel through which the command arrived.
    pub actor_channel: OperatorAuditChannel,
    /// Client IP address (`""` for Unix socket).
    pub client_ip: &'a str,
    /// Client `User-Agent` (`""` for Unix socket).
    pub user_agent: &'a str,
    /// Action verb recorded in the register.
    pub action: &'a str,
    /// Target data subject user ID, if applicable.
    pub subject_user_id: Option<&'a str>,
    /// Target shared organization ID, if applicable.
    pub target_org_id: Option<&'a str>,
    /// Non-empty trimmed reason.
    pub reason: &'a str,
    /// Action outcome.
    pub outcome: OperatorAuditOutcome,
    /// Non-PII structured metadata object.
    pub detail: OperatorAuditDetail,
    /// Event timestamp in milliseconds since the Unix epoch.
    pub created_at: i64,
}

/// Input for inserting a row into `admin_privilege_log`.
#[derive(Debug, Clone, Copy)]
pub struct NewAdminPrivilege<'a> {
    /// Acting administrator user ID (`None` for bootstrap/Unix socket/housekeeping erasure).
    pub actor_user_id: Option<&'a str>,
    /// Channel through which privileges changed.
    pub actor_channel: AdminPrivilegeChannel,
    /// Target user ID whose administrator privilege changed.
    pub target_user_id: &'a str,
    /// Grant or revoke.
    pub change: PrivilegeChange,
    /// Non-empty trimmed reason.
    pub reason: &'a str,
    /// Client IP address, if triggered over HTTP.
    pub client_ip: &'a str,
    /// Event timestamp in milliseconds since the Unix epoch.
    pub created_at: i64,
}

/// Input for inserting a row into `privacy_destruction_log` (0% PII).
///
/// Its `reason` is the fixed code of [`Self::kind`] ([`canonical_destruction_reason`]):
/// no free-form operator text, and so no PII, reaches the destruction register.
#[derive(Debug, Clone)]
pub struct NewPrivacyDestruction<'a> {
    /// Irreversible reference digest (`sha256:<hex>`), never raw PII or raw user ID.
    pub subject_ref: &'a str,
    /// Destruction trigger kind.
    pub kind: PrivacyDestructionKind,
    /// Channel through which destruction occurred.
    pub actor_channel: PrivacyDestructionChannel,
    /// Acting operator or admin user ID, if applicable.
    pub actor_user_id: Option<&'a str>,
    /// Non-PII counts and categories of destroyed items.
    pub destroyed_items: DestroyedItems,
    /// Event timestamp in milliseconds since the Unix epoch.
    pub created_at: i64,
}

/// What `finish_account_erasure_with_audit` records in the registers, in its transaction.
#[derive(Debug, Clone, Copy)]
pub struct ErasureAudit<'a> {
    /// Destruction trigger kind.
    pub kind: PrivacyDestructionKind,
    /// Channel that triggered the erasure.
    pub actor_channel: PrivacyDestructionChannel,
    /// Acting operator account ID, if any.
    pub actor_user_id: Option<&'a str>,
    /// Whether the personal space was destroyed.
    pub personal_space_destroyed: bool,
}

/// Counts of destroyed user records captured during `finish_account_erasure`.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct ErasedCounts {
    pub(crate) identities: u64,
    pub(crate) sessions: u64,
    pub(crate) tokens: u64,
    pub(crate) consents: u64,
}

/// Input for inserting a row into `user_consent_log`.
#[derive(Debug, Clone, Copy)]
pub struct NewConsent<'a> {
    /// Subject user ID.
    pub user_id: &'a str,
    /// Terms of service version accepted (`""` if unversioned).
    pub terms_version: &'a str,
    /// Privacy policy version accepted (`""` if unversioned).
    pub privacy_version: &'a str,
    /// Whether 14+ age confirmation was asserted.
    pub age_confirmation: AgeConfirmation,
    /// Consent collection channel.
    pub source: ConsentSource,
    /// Consent timestamp in milliseconds since the Unix epoch.
    pub created_at: i64,
}

/// Input for `Store::record_reconsent`.
#[derive(Debug, Clone, Copy)]
pub struct ReconsentInput<'a> {
    /// Terms version accepted now (`Some` updates `users.terms_version`/`terms_accepted_at`).
    pub terms_version: Option<&'a str>,
    /// Privacy policy version accepted now (`Some` updates `users.privacy_version`/`privacy_accepted_at`).
    pub privacy_version: Option<&'a str>,
    /// Whether 14+ age confirmation was asserted now.
    pub age_confirmation: AgeConfirmation,
    /// Timestamp in milliseconds since the Unix epoch.
    pub now: i64,
}

/// Result of [`Store::operator_set_processing_suspended`].
#[must_use = "close ended WebSocket sessions with Hub::close"]
#[derive(Debug, PartialEq, Eq)]
pub enum SuspensionOutcome {
    /// Processing suspension state was updated (and any audit entry committed in the
    /// same transaction).
    Applied(SuspensionApplied),
    /// Suspending the target account would leave the instance without an active,
    /// unsuspended instance administrator; nothing changed.
    LastAdmin,
}

/// Applied suspension state and ended sessions.
#[must_use = "close ended WebSocket sessions with Hub::close"]
#[derive(Debug, PartialEq, Eq)]
pub struct SuspensionApplied {
    /// Updated suspension state for the response.
    pub result: OperatorSuspensionResult,
    /// Sessions ended when processing was suspended.
    pub ended: SessionsEnded,
}

/// Result of `Store::operator_verify_user_email`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VerifyEmailOutcome {
    /// The account's email address was marked verified now.
    Verified,
    /// The account's email address was already verified.
    AlreadyVerified,
    /// The account has no email address to verify.
    NoEmail,
}

/// Computes an irreversible SHA-256 reference key for `privacy_destruction_log.subject_ref`
/// so no raw email, username, or user ID is ever stored in the destruction register.
#[must_use]
pub fn subject_ref_hash(namespace: &str, raw_id: &str) -> String {
    let digest = fvoci_model::sha256_hex(format!("{namespace}:{raw_id}").as_bytes());
    format!("sha256:{digest}")
}

impl Store {
    /// Appends one immutable record to `operator_audit_log` and returns its ID.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the insert fails.
    pub async fn record_operator_audit(
        &self,
        entry: &NewOperatorAudit<'_>,
    ) -> Result<String, StoreError> {
        self.with_write_conn(async |scope| record_operator_audit_in_tx(scope, entry).await)
            .await
    }

    /// Lists one page of `operator_audit_log`, newest first.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a query fails.
    pub async fn list_operator_audit(
        &self,
        query: RegisterQuery<'_>,
        filter: AuditListScope,
    ) -> Result<OperatorAuditPage, StoreError> {
        self.with_conn(async |scope| registers::list_audit(scope, query, filter).await)
            .await
    }

    /// Signs off monthly inspection for uninspected `operator_audit_log` rows up to and
    /// including `up_to_id`, recording the sign-off audit entry in the same transaction.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if `up_to_id` does not exist in
    /// `operator_audit_log`, and [`StoreError::Database`] if a statement fails.
    pub async fn inspect_operator_audit(
        &self,
        actor_user_id: &str,
        up_to_id: &str,
        now: i64,
        audit_entry: &NewOperatorAudit<'_>,
    ) -> Result<OperatorAuditInspectResult, StoreError> {
        self.transaction(async |scope| {
            registers::inspect_audit(scope, actor_user_id, up_to_id, now, audit_entry).await
        })
        .await
    }

    /// Lists one page of `admin_privilege_log`, newest first.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a query fails.
    pub async fn list_admin_privileges(
        &self,
        query: RegisterQuery<'_>,
    ) -> Result<AdminPrivilegePage, StoreError> {
        self.with_conn(async |scope| registers::list_privileges(scope, query).await)
            .await
    }

    /// Lists one page of `privacy_destruction_log`, newest first.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a query fails.
    pub async fn list_privacy_destructions(
        &self,
        query: RegisterQuery<'_>,
    ) -> Result<PrivacyDestructionPage, StoreError> {
        self.with_conn(async |scope| registers::list_destructions(scope, query).await)
            .await
    }
}

pub(crate) async fn record_operator_audit_in_tx(
    scope: &mut Scope<'_>,
    entry: &NewOperatorAudit<'_>,
) -> Result<String, StoreError> {
    let id = new_id();
    let mut sql = scope.sql(
        "INSERT INTO operator_audit_log (id, actor_user_id, actor_channel, client_ip, \
         user_agent, action, subject_user_id, target_org_id, reason, outcome, detail, \
         created_at) VALUES (",
    );
    sql.bind(Id(&id))
        .push_bind(", ", OptId(entry.actor_user_id.unwrap_or_default()))
        .push_bind(", ", entry.actor_channel.as_str())
        .push_bind(", ", entry.client_ip)
        .push_bind(", ", entry.user_agent)
        .push_bind(", ", entry.action)
        .push_bind(", ", OptId(entry.subject_user_id.unwrap_or_default()))
        .push_bind(", ", OptId(entry.target_org_id.unwrap_or_default()))
        .push_bind(", ", entry.reason)
        .push_bind(", ", entry.outcome.as_str())
        .push_bind(", ", Param::jsonb(&entry.detail)?)
        .push_bind(", ", Time(entry.created_at))
        .push(")");
    scope.execute(sql).await?;
    Ok(id)
}

pub(crate) async fn record_admin_privilege_in_tx(
    scope: &mut Scope<'_>,
    entry: &NewAdminPrivilege<'_>,
) -> Result<(), StoreError> {
    let id = new_id();
    let mut sql = scope.sql(
        "INSERT INTO admin_privilege_log (id, actor_user_id, actor_channel, target_user_id, \
         granted, reason, client_ip, created_at) VALUES (",
    );
    sql.bind(Id(&id))
        .push_bind(", ", OptId(entry.actor_user_id.unwrap_or_default()))
        .push_bind(", ", entry.actor_channel.as_str())
        .push_bind(", ", Id(entry.target_user_id))
        .push_bind(", ", entry.change.is_granted())
        .push_bind(", ", entry.reason)
        .push_bind(", ", entry.client_ip)
        .push_bind(", ", Time(entry.created_at))
        .push(")");
    scope.execute(sql).await?;
    Ok(())
}

pub(crate) async fn record_privacy_destruction_in_tx(
    scope: &mut Scope<'_>,
    entry: &NewPrivacyDestruction<'_>,
) -> Result<(), StoreError> {
    let id = new_id();
    let reason = canonical_destruction_reason(entry.kind);
    let mut sql = scope.sql(
        "INSERT INTO privacy_destruction_log (id, subject_ref, kind, actor_channel, \
         actor_user_id, reason, destroyed_items, created_at) VALUES (",
    );
    sql.bind(Id(&id))
        .push_bind(", ", entry.subject_ref)
        .push_bind(", ", entry.kind.as_str())
        .push_bind(", ", entry.actor_channel.as_str())
        .push_bind(", ", OptId(entry.actor_user_id.unwrap_or_default()))
        .push_bind(", ", reason)
        .push_bind(", ", Param::jsonb(&entry.destroyed_items)?)
        .push_bind(", ", Time(entry.created_at))
        .push(")");
    scope.execute(sql).await?;
    Ok(())
}

pub(crate) async fn record_user_consent_in_tx(
    scope: &mut Scope<'_>,
    entry: &NewConsent<'_>,
) -> Result<(), StoreError> {
    let id = new_id();
    let mut sql = scope.sql(
        "INSERT INTO user_consent_log (id, user_id, terms_version, privacy_version, \
         age_confirmed, source, created_at) VALUES (",
    );
    sql.bind(Id(&id))
        .push_bind(", ", Id(entry.user_id))
        .push_bind(", ", entry.terms_version)
        .push_bind(", ", entry.privacy_version)
        .push_bind(", ", entry.age_confirmation.as_bool())
        .push_bind(", ", entry.source.as_str())
        .push_bind(", ", Time(entry.created_at))
        .push(")");
    scope.execute(sql).await?;
    Ok(())
}

/// Records legal registers inside `finish_account_erasure`: admin privilege revocation
/// (if the erased account was an admin) and the PII-free privacy destruction register.
pub(crate) async fn record_account_erasure_registers(
    scope: &mut Scope<'_>,
    user_id: &str,
    was_admin: Option<()>,
    counts: ErasedCounts,
    audit: ErasureAudit<'_>,
    now: i64,
) -> Result<(), StoreError> {
    if was_admin.is_some() {
        record_admin_privilege_in_tx(
            scope,
            &NewAdminPrivilege {
                actor_user_id: audit.actor_user_id,
                actor_channel: AdminPrivilegeChannel::Erasure,
                target_user_id: user_id,
                change: PrivilegeChange::Revoke,
                reason: canonical_destruction_reason(audit.kind),
                client_ip: "",
                created_at: now,
            },
        )
        .await?;
    }
    let subject_ref = subject_ref_hash("account", user_id);
    record_privacy_destruction_in_tx(
        scope,
        &NewPrivacyDestruction {
            subject_ref: &subject_ref,
            kind: audit.kind,
            actor_channel: audit.actor_channel,
            actor_user_id: audit.actor_user_id,
            destroyed_items: DestroyedItems(json!({
                "profile": true,
                "identities": counts.identities,
                "sessions": counts.sessions,
                "tokens": counts.tokens,
                "consents": counts.consents,
                "personalSpace": audit.personal_space_destroyed,
            })),
            created_at: now,
        },
    )
    .await
}
