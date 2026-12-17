//! An organization's deletion by its administrators: asked, it waits 30 days out of use
//! (`deleted_at`, `purge_after`), in which an administrator takes it back; after them,
//! the hourly housekeeping removes it for good, as an operator may at once.
//!
//! An organization asked to be deleted is out of use as one put out of use by its last
//! administrator's erasure is (`account_erasure`): nobody enters it, and it is in no
//! list. What tells them apart is `purge_after`, which only an asking sets.
//!
//! The removal is the one of an erasure (`org_erasure::remove_organization`), in
//! one transaction with what is written of it: every file object of the organization is
//! doomed (`loose_objects`) and removed from the storage after the commit, and the
//! privacy destruction register keeps a record that names the organization by a digest
//! only.

pub(crate) mod policy;
pub use policy::{OrgPasskeyRequirement, PasskeyStepUpFailure};

use fvoci_model::org_deletion::{
    OrgDeletion, OrgDeletionRefusal, PendingOrgDeletion, PendingOrgDeletionCursor,
    PendingOrgDeletionPage, ScheduledOrgDeletion,
};
use fvoci_model::{
    AuditAction, OperatorAuditChannel, OperatorAuditOutcome, OrgRole, PrivacyDestructionChannel,
    PrivacyDestructionKind,
};
use serde_json::json;

use crate::account_erasure::RemovedOrganization;
use crate::audit::{self, AuditEntry};
use crate::db::{Id, LockRank, Row, RowLock, Scope, Time, TimeMicros};
use crate::error::StoreError;
use crate::operator_compliance::{
    NewOperatorAudit, NewPrivacyDestruction, record_operator_audit_in_tx,
    record_privacy_destruction_in_tx, subject_ref_hash,
};
use crate::org_erasure::remove_organization;
use crate::{Store, loose_objects, org_admin};
use fvoci_model::BlobKey;

/// What came of asking to delete the handle's organization.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OrgDeletionAsked {
    /// It is out of use, till `purge_after`.
    Scheduled(ScheduledOrgDeletion),
    /// The name typed is not the organization's.
    NameMismatch,
    /// It is one that is not deleted so.
    Refused(OrgDeletionRefusal),
    /// It was asked before.
    AskedBefore,
    /// The actor administers no such organization in use.
    NotFound,
}

/// Who removes an organization for good, and so what the registers say.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OrgPurger<'a> {
    /// The housekeeping, its 30 days over.
    Housekeeping,
    /// An operator of the server, at once, from the console.
    Operator {
        /// The operator's account.
        actor_user_id: &'a str,
        /// Why, as the operator wrote it.
        reason: &'a str,
        /// Where the request came from.
        client_ip: &'a str,
        /// Its `User-Agent`.
        user_agent: &'a str,
    },
}

/// The columns read for an organization's standing, `o` of `organizations`.
const STANDING: &str = "o.id, o.name, o.kind, o.is_system, o.deleted_at, o.purge_after, \
                        o.deletion_requested_by, o.require_passkey";

impl Store {
    /// Where the handle's organization stands as to its deletion, in use or asked to be
    /// deleted; `None` for one there is not, or that is out of use for another reason.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`] for a handle that names none, and
    /// [`StoreError::Database`] if a query fails.
    pub async fn org_deletion(&self) -> Result<Option<OrgDeletion>, StoreError> {
        // The organization's wall hides the others: the oldest is asked past it.
        let first = self.instance_organization().await?;
        self.with_conn(async |scope| {
            let mut sql = scope.sql([
                "SELECT ",
                STANDING,
                " FROM organizations AS o WHERE o.id = ",
            ]);
            sql.bind(scope.org()?)
                .push(" AND (o.deleted_at IS NULL OR o.purge_after IS NOT NULL)");
            let Some(row) = scope.fetch_optional(sql).await? else {
                return Ok(None);
            };
            standing(&row, first.as_deref()).map(Some)
        })
        .await
    }

    /// Asks to delete the handle's organization for `actor_id`, its administrator, who
    /// typed `typed_name`: it is out of use from `now`, till `purge_after`. Recorded in
    /// its audit log and the operator's.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a statement fails; nothing is changed then.
    pub async fn ask_org_deletion(
        &self,
        actor_id: &str,
        typed_name: &str,
        now: i64,
        purge_after: i64,
    ) -> Result<OrgDeletionAsked, StoreError> {
        // Asked before the transaction, past the wall; no organization becomes older.
        let first = self.instance_organization().await?;
        self.transaction(async |scope| {
            let Some(row) = hold_standing(scope, actor_id, RowLock::Update).await? else {
                return Ok(OrgDeletionAsked::NotFound);
            };
            let standing = standing(&row, first.as_deref())?;
            if standing.scheduled.is_some() {
                return Ok(OrgDeletionAsked::AskedBefore);
            }
            if row.opt_time(4)?.is_some() {
                return Ok(OrgDeletionAsked::NotFound);
            }
            if let Some(refusal) = standing.refusal {
                return Ok(OrgDeletionAsked::Refused(refusal));
            }
            if typed_name.trim() != standing.name {
                return Ok(OrgDeletionAsked::NameMismatch);
            }
            let mut sql = scope.sql("UPDATE organizations SET deleted_at = ");
            sql.bind(Time(now))
                .push_bind(", purge_after = ", Time(purge_after))
                .push_bind(", deletion_requested_by = ", Id(actor_id))
                .push_bind(", updated_at = ", Time(now))
                .push_bind(" WHERE deleted_at IS NULL AND id = ", scope.org()?);
            scope.execute(sql).await?;
            record(scope, actor_id, AuditAction::OrgDeletionScheduled, now).await?;
            Ok(OrgDeletionAsked::Scheduled(ScheduledOrgDeletion {
                requested_at: now,
                purge_after,
                requested_by: Some(actor_id.to_owned()),
            }))
        })
        .await
    }

    /// Takes back the asking to delete the handle's organization, for `actor_id`, its
    /// administrator: it is in use again as it was. Says whether there was an asking to
    /// take back that `actor_id` may.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a statement fails; nothing is changed then.
    pub async fn cancel_org_deletion(&self, actor_id: &str, now: i64) -> Result<bool, StoreError> {
        self.transaction(async |scope| {
            let Some(row) = hold_standing(scope, actor_id, RowLock::NoKeyUpdate).await? else {
                return Ok(false);
            };
            // Its 30 days over, it goes, whether the housekeeping came by yet or not.
            if row.opt_time(5)?.is_none_or(|due| due <= now) {
                return Ok(false);
            }
            let mut sql = scope.sql(
                "UPDATE organizations SET deleted_at = NULL, purge_after = NULL, \
                 deletion_requested_by = NULL, updated_at = ",
            );
            sql.bind(Time(now))
                .push_bind(" WHERE purge_after IS NOT NULL AND id = ", scope.org()?);
            scope.execute(sql).await?;
            crate::embeddings::upkeep::requeue_org_sources(scope).await?;
            crate::paper::pages::requeue_org_ingest_jobs(scope, now).await?;
            record(scope, actor_id, AuditAction::OrgDeletionCancelled, now).await?;
            Ok(true)
        })
        .await
    }

    /// The organizations asked to be deleted that `user_id` administers, the soonest to
    /// go first: what the person is told of, and may take back.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    #[expect(
        clippy::disallowed_methods,
        reason = "lists the caller's organizations"
    )]
    pub async fn org_deletions_of_user(
        &self,
        user_id: &str,
    ) -> Result<Vec<OrgDeletion>, StoreError> {
        self.system()
            .with_conn(async |scope| {
                let mut sql = scope.sql([
                    "SELECT ",
                    STANDING,
                    " FROM organizations AS o JOIN organization_members AS om \
                     ON om.org_id = o.id WHERE o.purge_after IS NOT NULL AND om.role = 'admin' \
                     AND om.user_id = ",
                ]);
                sql.bind(Id(user_id)).push(" ORDER BY o.purge_after, o.id");
                let rows = scope.fetch_all(sql).await?;
                rows.iter().map(|row| standing(row, None)).collect()
            })
            .await
    }

    /// The organizations whose 30 days ended by `now`, the earliest first, at most
    /// `limit`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    #[expect(clippy::disallowed_methods, reason = "finds what housekeeping removes")]
    pub async fn org_deletions_due(&self, now: i64, limit: i64) -> Result<Vec<String>, StoreError> {
        self.system()
            .with_conn(async |scope| {
                let mut sql =
                    scope.sql("SELECT id FROM organizations WHERE purge_after IS NOT NULL AND purge_after <= ");
                sql.bind(Time(now))
                    .push(" ORDER BY purge_after, id LIMIT ")
                    .bind(limit);
                scope.all(sql).await
            })
            .await
    }

    /// Cursor-paged list of shared organizations scheduled for deletion, ordered soonest
    /// to be purged first (`purge_after ASC, id ASC`), for the operator console.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    #[expect(
        clippy::disallowed_methods,
        reason = "operator lists pending org deletions"
    )]
    pub async fn pending_org_deletions(
        &self,
        cursor: Option<&PendingOrgDeletionCursor>,
        limit: u32,
    ) -> Result<PendingOrgDeletionPage, StoreError> {
        self.system()
            .with_conn(async |scope| {
                let mut sql = scope.sql(
                    "SELECT o.id, o.name, o.deleted_at, o.purge_after, req.id FROM organizations \
                     AS o LEFT JOIN users AS req ON req.id = o.deletion_requested_by AND \
                     req.erased_at IS NULL WHERE o.purge_after IS NOT NULL AND o.deleted_at IS \
                     NOT NULL AND o.kind = 'shared' AND NOT o.is_system",
                );
                if let Some(cursor) = cursor {
                    sql.push(" AND (o.purge_after, o.id) > (")
                        .bind(TimeMicros(cursor.purge_after_micros))
                        .push_bind(", ", Id(&cursor.org_id))
                        .push(")");
                }
                sql.push(" ORDER BY o.purge_after ASC, o.id ASC LIMIT ")
                    .bind(i64::from(limit).saturating_add(1));
                let rows = scope.fetch_all(sql).await?;
                let page_len = usize::try_from(limit).unwrap_or(usize::MAX);
                let has_more = rows.len() > page_len;
                let page_rows = &rows[..rows.len().min(page_len)];
                let mut entries = Vec::with_capacity(page_rows.len());
                let mut next_cursor = None;
                for (index, row) in page_rows.iter().enumerate() {
                    let org_id = row.id(0)?;
                    let purge_after_micros = row.time_micros(3)?;
                    if has_more && index + 1 == page_rows.len() {
                        next_cursor = Some(
                            PendingOrgDeletionCursor::new(purge_after_micros, org_id.clone())
                                .to_string(),
                        );
                    }
                    entries.push(PendingOrgDeletion {
                        org_id,
                        name: row.text(1)?,
                        requested_at: row.time(2)?,
                        purge_due_at: row.time(3)?,
                        requested_by: row.opt_id(4)?,
                    });
                }
                Ok(PendingOrgDeletionPage {
                    entries,
                    next_cursor,
                })
            })
            .await
    }

    /// Removes the handle's organization for good, if it was asked to be deleted, and
    /// for the housekeeping, if its 30 days ended by `now`: with every file object of it
    /// doomed, and the registers written, in one transaction. `None` where there was
    /// nothing to remove.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a statement fails; nothing is changed then.
    pub async fn purge_organization(
        &self,
        purger: OrgPurger<'_>,
        now: i64,
    ) -> Result<Option<RemovedOrganization>, StoreError> {
        self.transaction(async |scope| {
            let held = crate::org_erasure::hold_for_removal(scope).await?;
            let org_id = scope.org_id().unwrap_or_default();
            let mut sql = scope.sql("SELECT purge_after FROM organizations WHERE id = ");
            sql.bind(scope.org()?).push(" AND purge_after IS NOT NULL");
            if purger == OrgPurger::Housekeeping {
                sql.push_bind(" AND purge_after <= ", Time(now));
            }
            if scope.fetch_optional(sql).await?.is_none() {
                return Ok(None);
            }
            let mut sql = scope.sql("SELECT blob_id FROM blobs WHERE org_id = ");
            sql.bind(scope.org()?).push(" ORDER BY blob_id");
            let blobs: Vec<String> = scope.all(sql).await?;
            let mut sql = scope.sql("SELECT count(*) FROM workspaces WHERE org_id = ");
            sql.bind(scope.org()?);
            let workspaces: i64 = scope.one(sql, "a count of workspaces").await?;
            let removed = remove_organization(scope, held).await?;
            // What went with the organization's row: the objects of its files that no
            // workspace held. Every object of the organization is doomed, once.
            let doomed: Vec<(String, Option<String>)> = blobs
                .iter()
                .map(|blob_id| (BlobKey::for_id(blob_id), Some(org_id.clone())))
                .collect();
            loose_objects::doom(scope, &doomed).await?;
            let items = json!({
                "workspaces": workspaces,
                "records": removed.purged.records,
                "files": removed.purged.files.len(),
                "blobs": blobs.len(),
            });
            write_registers(scope, &org_id, purger, items, now).await?;
            Ok(Some(removed))
        })
        .await
    }
}

/// Holds the handle's organization's row, if `actor_id` administers it and it is in use
/// or asked to be deleted, and reads its standing. Whether `actor_id` administers it is
/// read by a statement of its own once the row is held: one who stopped meanwhile, while
/// a change of roles held the row, is seen to.
async fn hold_standing(
    scope: &mut Scope<'_>,
    actor_id: &str,
    lock: RowLock,
) -> Result<Option<Row>, StoreError> {
    let org_key = scope.org_id().unwrap_or_default();
    let mut sql = scope.sql([
        "SELECT ",
        STANDING,
        " FROM organizations AS o WHERE o.id = ",
    ]);
    sql.bind(scope.org()?)
        .push(" AND (o.deleted_at IS NULL OR o.purge_after IS NOT NULL)");
    sql.push_lock(scope.row_lock(LockRank::Organization, &org_key, lock));
    let Some(row) = scope.fetch_optional(sql).await? else {
        return Ok(None);
    };
    let administers = org_admin::org_role_of(scope, actor_id).await? == Some(OrgRole::Admin);
    Ok(administers.then_some(row))
}

/// The standing of the organization of a row of [`STANDING`]; `first` is the server's
/// first organization, if it is known.
fn standing(row: &Row, first: Option<&str>) -> Result<OrgDeletion, StoreError> {
    let org_id = row.id(0)?;
    let refusal = if row.text(2)? != "shared" {
        Some(OrgDeletionRefusal::OwnSpace)
    } else if row.bool(3)? || first == Some(org_id.as_str()) {
        Some(OrgDeletionRefusal::ServerOrganization)
    } else {
        None
    };
    let scheduled = match (row.opt_time(4)?, row.opt_time(5)?) {
        (Some(requested_at), Some(purge_after)) => Some(ScheduledOrgDeletion {
            requested_at,
            purge_after,
            requested_by: row.opt_id(6)?,
        }),
        _ => None,
    };
    Ok(OrgDeletion {
        org_id,
        name: row.text(1)?,
        scheduled,
        refusal,
        grace_days: fvoci_model::org_deletion::ORG_DELETION_GRACE_DAYS,
        require_passkey: row.bool(7)?,
    })
}

/// Records what `actor_id` did to the handle's organization at `now`: in its audit log,
/// and in the operator's, which outlives it.
async fn record(
    scope: &mut Scope<'_>,
    actor_id: &str,
    action: AuditAction,
    now: i64,
) -> Result<(), StoreError> {
    let org_id = scope.org_id().unwrap_or_default();
    let entry = AuditEntry::new("", actor_id, action, &org_id);
    audit::record_entry(scope, &entry).await?;
    let reason = action.as_str();
    record_operator_audit_in_tx(
        scope,
        &NewOperatorAudit {
            actor_user_id: Some(actor_id),
            actor_channel: OperatorAuditChannel::OrgAdmin,
            client_ip: "",
            user_agent: "",
            action: reason,
            subject_user_id: None,
            target_org_id: Some(&org_id),
            reason,
            outcome: OperatorAuditOutcome::Succeeded,
            detail: json!({}).into(),
            created_at: now,
        },
    )
    .await?;
    Ok(())
}

/// Writes what the removal of `org_id` destroyed: in the privacy destruction register by
/// the organization's digest, and in the operator's audit log.
async fn write_registers(
    scope: &mut Scope<'_>,
    org_id: &str,
    purger: OrgPurger<'_>,
    items: serde_json::Value,
    now: i64,
) -> Result<(), StoreError> {
    let (kind, channel, operator_channel, actor, reason, client_ip, user_agent) = match purger {
        OrgPurger::Housekeeping => (
            PrivacyDestructionKind::OrgPurgedGrace,
            PrivacyDestructionChannel::Housekeeping,
            OperatorAuditChannel::Housekeeping,
            None,
            "org_deletion_grace_expired",
            "",
            "",
        ),
        OrgPurger::Operator {
            actor_user_id,
            reason,
            client_ip,
            user_agent,
        } => (
            PrivacyDestructionKind::OrgPurgedOperator,
            PrivacyDestructionChannel::WebAdmin,
            OperatorAuditChannel::WebAdmin,
            Some(actor_user_id),
            reason,
            client_ip,
            user_agent,
        ),
    };
    let subject_ref = subject_ref_hash("organization", org_id);
    record_privacy_destruction_in_tx(
        scope,
        &NewPrivacyDestruction {
            subject_ref: &subject_ref,
            kind,
            actor_channel: channel,
            actor_user_id: actor,
            destroyed_items: items.clone().into(),
            created_at: now,
        },
    )
    .await?;
    record_operator_audit_in_tx(
        scope,
        &NewOperatorAudit {
            actor_user_id: actor,
            actor_channel: operator_channel,
            client_ip,
            user_agent,
            action: "org_purged",
            subject_user_id: None,
            target_org_id: Some(org_id),
            reason,
            outcome: OperatorAuditOutcome::Succeeded,
            detail: items.into(),
            created_at: now,
        },
    )
    .await?;
    Ok(())
}
