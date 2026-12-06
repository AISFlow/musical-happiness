//! Cursor-based streaming export of an organization's audit log.
//!
//! Each export atomically checks `can_export_audit_log`, records `org_audit_exported`
//! in `audit_log`, and uses that record's `(created_at, id)` as an immutable upper
//! bound so subsequent cursor pages terminate deterministically in bounded memory.

use fvoci_model::{AuditAction, AuditRecord, Organization, OrganizationPatch, new_id};

use crate::Store;
use crate::audit::{self, AuditEntry, INSERT_ENTRY, Identities, push_entry_with_id, record};
use crate::db::{Id, Scope, Time};
use crate::error::StoreError;

/// Records organization-level audit entries for every boolean toggle changed by `patch`.
pub(crate) async fn record_org_toggles(
    scope: &mut Scope<'_>,
    actor_id: &str,
    before: &Organization,
    patch: &OrganizationPatch,
) -> Result<(), StoreError> {
    let toggles = [
        (
            patch.public_links,
            before.public_links,
            AuditAction::PublicLinksEnabled,
            AuditAction::PublicLinksDisabled,
        ),
        (
            patch.allow_copy_out,
            before.allow_copy_out,
            AuditAction::CopyOutEnabled,
            AuditAction::CopyOutDisabled,
        ),
        (
            patch.allow_api_tokens,
            before.allow_api_tokens,
            AuditAction::ApiTokensEnabled,
            AuditAction::ApiTokensDisabled,
        ),
        (
            patch.hide_form_badge,
            before.hide_form_badge,
            AuditAction::FormBadgeHidden,
            AuditAction::FormBadgeShown,
        ),
    ];
    for (next, prev, enabled, disabled) in toggles {
        if let Some(on) = next
            && on != prev
        {
            let action = if on { enabled } else { disabled };
            audit::record_entry(scope, &AuditEntry::new("", actor_id, action, &before.id)).await?;
        }
    }
    Ok(())
}

/// Composite cursor bounding a streamed organization audit-log export.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditExportCutoff {
    /// Timestamp of the boundary record in milliseconds since the Unix epoch.
    pub created_at: i64,
    /// Identifier of the boundary record.
    pub id: String,
}

impl Store {
    /// Authorizes an organization audit-log export (`can_export_audit_log`), records
    /// `org_audit_exported` in `audit_log` atomically, and returns its `(created_at, id)`
    /// as the upper cursor bound for bounded-memory streaming.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if `actor_id` no longer administers the
    /// organization, [`StoreError::OverPlan`] if `can_export_audit_log` is denied, and
    /// [`StoreError::Database`] if a statement fails.
    pub async fn begin_org_audit_export(
        &self,
        actor_id: &str,
    ) -> Result<AuditExportCutoff, StoreError> {
        self.transaction(async |scope| {
            let (org, _) = crate::org_admin::held_by_admin(scope, actor_id).await?;
            crate::entitlements::require_audit_export(scope).await?;
            let id = new_id();
            let now = scope.now_millis();
            let entry = AuditEntry::new("", actor_id, AuditAction::OrgAuditExported, &org.id);
            let mut sql = scope.sql([INSERT_ENTRY, " VALUES ("]);
            push_entry_with_id(&mut sql, &id, scope.org()?, &entry, now);
            sql.push(")");
            scope.execute(sql).await?;
            Ok(AuditExportCutoff {
                created_at: now,
                id,
            })
        })
        .await
    }

    /// Reads one cursor page (oldest first, at most `limit` rows) of the organization's
    /// audit log up to `cutoff`, strictly after `after` when given.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails, and [`StoreError::Corrupt`]
    /// if a stored action cannot be decoded.
    pub async fn org_audit_export_page(
        &self,
        cutoff: &AuditExportCutoff,
        after: Option<&AuditExportCutoff>,
        limit: i64,
    ) -> Result<Vec<AuditRecord>, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope.sql(
                "SELECT a.id, a.action, a.actor_id, actor.username, actor.display_name, \
                 a.subject_id, subject.username, subject.display_name, a.target_id, w.name, \
                 a.created_at, a.actor_kind, a.detail, a.identity FROM audit_log AS a \
                 LEFT JOIN users AS actor ON actor.id = a.actor_id \
                 LEFT JOIN users AS subject ON subject.id = a.subject_id \
                 LEFT JOIN workspaces AS w ON w.id = a.target_id AND w.org_id = a.org_id \
                 WHERE a.org_id = ",
            );
            sql.bind(scope.org()?)
                .push(" AND a.workspace_id IS NULL AND (a.created_at, a.id) <= (")
                .bind(Time(cutoff.created_at))
                .push_bind(", ", Id(&cutoff.id))
                .push(")");
            if let Some(after) = after {
                sql.push(" AND (a.created_at, a.id) > (")
                    .bind(Time(after.created_at))
                    .push_bind(", ", Id(&after.id))
                    .push(")");
            }
            sql.push(" ORDER BY a.created_at ASC, a.id ASC LIMIT ")
                .bind(limit.max(1));
            scope
                .fetch_all(sql)
                .await?
                .iter()
                .map(|row| record(row, Identities::Told))
                .collect()
        })
        .await
    }
}
