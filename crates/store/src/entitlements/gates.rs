//! Where an organization grows or enables plan-gated capabilities: members, invitations,
//! API tokens, webhooks, board automations, SSO, enterprise policies, form badges, and
//! audit exports. Each holds the organization's plan ([`LockRank::OrgPlan`]) before
//! checking, so concurrent writes and plan changes serialize. With the plans off nothing
//! is read or held.

use fvoci_model::{Capability, EntitlementMode, Entitlements, Limit, MailKind, OrgKind};

use super::OverPlan;
use super::ledger::counted;
use super::plans::{OrgPlan, PlanRead, read_plan};
use crate::Store;
use crate::api_tokens::TokenToIssue;
use crate::db::{Id, Scope, Time};
use crate::error::StoreError;
use crate::mail_outbox::{self, NewMail};

/// Lets `user_id` become a member of the scope's organization only while its plan
/// allows one more: a member already, who is let in again, is not counted anew. The plan
/// is held for shared organizations (not an account's own space, which joins its
/// organization in the transaction of the account).
///
/// # Errors
///
/// Returns [`StoreError::OverPlan`] ([`Capability::MaxMembers`]) if the organization
/// has as many members as its plan allows.
pub(crate) async fn room_for_member(
    scope: &mut Scope<'_>,
    user_id: &str,
) -> Result<(), StoreError> {
    let mode = scope.entitlement_mode();
    if matches!(mode, EntitlementMode::Off) {
        return Ok(());
    }
    let org_id = scope.org_id().ok_or(StoreError::NoOrganization)?;
    let initial = read_plan(scope, &org_id, PlanRead::Read).await?;
    if initial.kind == OrgKind::Personal {
        return Ok(());
    }
    let most = read_plan(scope, &org_id, PlanRead::Held)
        .await?
        .resolve(mode)
        .max_members;
    if most == Limit::Unlimited {
        return Ok(());
    }
    let mut sql = scope.sql("SELECT COUNT(*), COALESCE(bool_or(user_id = ");
    sql.bind(Id(user_id)).push_bind(
        "), false) FROM organization_members WHERE org_id = ",
        Id(&org_id),
    );
    let row = scope
        .fetch_optional(sql)
        .await?
        .ok_or_else(|| StoreError::not_found("organization members"))?;
    if row.bool(1)? || most.admits(counted(row.int(0)?)?.saturating_add(1)) {
        Ok(())
    } else {
        Err(OverPlan::Limit(Capability::MaxMembers).into())
    }
}

/// Lets a new member invitation be created or emailed only while the scope's
/// organization plan allows at least one more member, holding `OrgPlan` against
/// concurrent joins or plan downgrades.
///
/// # Errors
///
/// Returns [`StoreError::OverPlan`] ([`Capability::MaxMembers`]) if the organization is
/// already at or above its `max_members` cap.
pub(crate) async fn room_for_new_member(scope: &mut Scope<'_>) -> Result<(), StoreError> {
    let mode = scope.entitlement_mode();
    if matches!(mode, EntitlementMode::Off) {
        return Ok(());
    }
    let org_id = scope.org_id().ok_or(StoreError::NoOrganization)?;
    let initial = read_plan(scope, &org_id, PlanRead::Read).await?;
    if initial.kind == OrgKind::Personal {
        return Ok(());
    }
    let most = read_plan(scope, &org_id, PlanRead::Held)
        .await?
        .resolve(mode)
        .max_members;
    if most == Limit::Unlimited {
        return Ok(());
    }
    let mut sql = scope.sql("SELECT COUNT(*) FROM organization_members WHERE org_id = ");
    sql.bind(Id(&org_id));
    let members = counted(scope.first(sql).await?.unwrap_or(0))?;
    if most.admits(members.saturating_add(1)) {
        Ok(())
    } else {
        Err(OverPlan::Limit(Capability::MaxMembers).into())
    }
}

impl Store {
    /// Queues member-invitation emails only while the handle's organization plan allows
    /// at least one more member, holding `OrgPlan` in the same transaction.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::OverPlan`] ([`Capability::MaxMembers`]) when full,
    /// [`StoreError::NoOrganization`] if the handle names none, or
    /// [`StoreError::Database`] if a statement fails.
    pub async fn queue_member_invitation_mail(
        &self,
        mails: &[NewMail<'_>],
    ) -> Result<Vec<MailKind>, StoreError> {
        self.transaction(async |scope| {
            room_for_new_member(scope).await?;
            let mut held = Vec::new();
            for mail in mails {
                if mail_outbox::insert_mail(scope, mail).await? {
                    held.push(mail.kind);
                }
            }
            Ok(held)
        })
        .await
    }
}

/// Lets `token` be stored only while the plan of each organization it reaches allows
/// its maker one more token that reaches it: those of the maker that are not taken back
/// or past their end, and reach the organization, are counted. The plans that bound the
/// tokens are held, in the order of the organizations' identifiers.
///
/// # Errors
///
/// Returns [`StoreError::OverPlan`] ([`Capability::MaxApiTokensPerMember`]) for the
/// first organization whose plan allows no more.
pub(crate) async fn room_for_tokens(
    scope: &mut Scope<'_>,
    token: &TokenToIssue<'_>,
) -> Result<(), StoreError> {
    let mode = scope.entitlement_mode();
    if matches!(mode, EntitlementMode::Off) {
        return Ok(());
    }
    let mut org_ids: Vec<&str> = token
        .workspaces
        .iter()
        .map(|granted| granted.org_id)
        .collect();
    org_ids.sort_unstable();
    org_ids.dedup();
    let bound = |plan: OrgPlan| plan.resolve(mode).max_api_tokens_per_member;
    for org_id in org_ids {
        // Held only where it bounds the tokens, as for the members.
        if bound(read_plan(scope, org_id, PlanRead::Read).await?) == Limit::Unlimited {
            continue;
        }
        let most = bound(read_plan(scope, org_id, PlanRead::Held).await?);
        if most == Limit::Unlimited {
            continue;
        }
        let mut sql = scope.sql(
            "SELECT COUNT(DISTINCT t.id) FROM api_tokens AS t \
             JOIN api_token_workspaces AS a ON a.token_id = t.id WHERE t.user_id = ",
        );
        sql.bind(Id(token.user_id))
            .push_bind(" AND a.org_id = ", Id(org_id))
            .push(" AND t.revoked_at IS NULL")
            .push_bind(" AND t.expires_at > ", Time(token.created_at));
        let live: i64 = scope.first(sql).await?.unwrap_or(0);
        if !most.admits(counted(live)?.saturating_add(1)) {
            return Err(OverPlan::Limit(Capability::MaxApiTokensPerMember).into());
        }
    }
    Ok(())
}

/// Lets a webhook endpoint be created only while the scope's organization plan allows
/// org webhooks (`can_use_org_webhooks`) and another endpoint (`max_org_webhooks`).
/// Holds `OrgPlan` (after `Organization`) so concurrent creations and downgrades serialize.
///
/// # Errors
///
/// Returns [`StoreError::OverPlan`] ([`Capability::CanUseOrgWebhooks`] or
/// [`Capability::MaxOrgWebhooks`]) when disallowed or at the plan limit.
pub(crate) async fn room_for_webhook(scope: &mut Scope<'_>) -> Result<(), StoreError> {
    let mode = scope.entitlement_mode();
    if matches!(mode, EntitlementMode::Off) {
        return Ok(());
    }
    let org_id = scope.org_id().ok_or(StoreError::NoOrganization)?;
    let resolved = read_plan(scope, &org_id, PlanRead::Held)
        .await?
        .resolve(mode);
    if !resolved.can_use_org_webhooks {
        return Err(OverPlan::Limit(Capability::CanUseOrgWebhooks).into());
    }
    if resolved.max_org_webhooks == Limit::Unlimited {
        return Ok(());
    }
    let mut sql = scope.sql("SELECT COUNT(*) FROM webhook_endpoints WHERE org_id = ");
    sql.bind(Id(&org_id));
    let live: i64 = scope.first(sql).await?.unwrap_or(0);
    if resolved
        .max_org_webhooks
        .admits(counted(live)?.saturating_add(1))
    {
        Ok(())
    } else {
        Err(OverPlan::Limit(Capability::MaxOrgWebhooks).into())
    }
}

/// Requires `can_use_org_webhooks` and a non-zero `max_org_webhooks` limit on the scope's
/// organization (for testing endpoints), holding `OrgPlan`.
pub(crate) async fn require_org_webhooks(scope: &mut Scope<'_>) -> Result<(), StoreError> {
    let mode = scope.entitlement_mode();
    if matches!(mode, EntitlementMode::Off) {
        return Ok(());
    }
    let org_id = scope.org_id().ok_or(StoreError::NoOrganization)?;
    let resolved = read_plan(scope, &org_id, PlanRead::Held)
        .await?
        .resolve(mode);
    if !resolved.can_use_org_webhooks {
        return Err(OverPlan::Limit(Capability::CanUseOrgWebhooks).into());
    }
    if resolved.max_org_webhooks == Limit::AtMost(0) {
        return Err(OverPlan::Limit(Capability::MaxOrgWebhooks).into());
    }
    Ok(())
}

/// Requires `can_use_board_automations` on the scope's organization, holding `OrgPlan`.
pub(crate) async fn require_board_automations(scope: &mut Scope<'_>) -> Result<(), StoreError> {
    require_flag(
        scope,
        PlanRead::Held,
        Capability::CanUseBoardAutomations,
        |plan| plan.can_use_board_automations,
    )
    .await
}

/// Requires `can_require_sso` on the scope's organization, holding `OrgPlan`.
pub(crate) async fn require_sso_entitlement(scope: &mut Scope<'_>) -> Result<(), StoreError> {
    require_flag(scope, PlanRead::Held, Capability::CanRequireSso, |plan| {
        plan.can_require_sso
    })
    .await
}

/// Whether the scope's organization currently has `can_hide_form_badge`.
pub(crate) async fn can_hide_form_badge(
    scope: &mut Scope<'_>,
    org_id: &str,
) -> Result<bool, StoreError> {
    let mode = scope.entitlement_mode();
    if matches!(mode, EntitlementMode::Off) {
        return Ok(true);
    }
    Ok(read_plan(scope, org_id, PlanRead::Read)
        .await?
        .resolve(mode)
        .can_hide_form_badge)
}

/// Requires `can_hide_form_badge` on the scope's organization, holding `OrgPlan` against
/// concurrent plan changes.
pub(crate) async fn require_hide_form_badge(scope: &mut Scope<'_>) -> Result<(), StoreError> {
    require_flag(
        scope,
        PlanRead::Held,
        Capability::CanHideFormBadge,
        |plan| plan.can_hide_form_badge,
    )
    .await
}

/// Requires `can_export_audit_log` on the scope's organization, holding `OrgPlan` against
/// concurrent plan changes.
pub(crate) async fn require_audit_export(scope: &mut Scope<'_>) -> Result<(), StoreError> {
    require_flag(
        scope,
        PlanRead::Held,
        Capability::CanExportAuditLog,
        |plan| plan.can_export_audit_log,
    )
    .await
}

/// Checks `can_export_audit_log` on the scope's organization without taking a write lock,
/// used on each streamed cursor page after `begin_org_audit_export`.
pub(crate) async fn check_audit_export(scope: &mut Scope<'_>) -> Result<(), StoreError> {
    require_flag(
        scope,
        PlanRead::Read,
        Capability::CanExportAuditLog,
        |plan| plan.can_export_audit_log,
    )
    .await
}

async fn require_flag(
    scope: &mut Scope<'_>,
    how: PlanRead,
    capability: Capability,
    pick: fn(&Entitlements) -> bool,
) -> Result<(), StoreError> {
    let mode = scope.entitlement_mode();
    if matches!(mode, EntitlementMode::Off) {
        return Ok(());
    }
    let org_id = scope.org_id().ok_or(StoreError::NoOrganization)?;
    if pick(&read_plan(scope, &org_id, how).await?.resolve(mode)) {
        Ok(())
    } else {
        Err(OverPlan::Limit(capability).into())
    }
}

/// Whether the scope's organization currently has `can_use_fsrs`.
pub(crate) async fn can_use_fsrs(scope: &mut Scope<'_>) -> Result<bool, StoreError> {
    let mode = scope.entitlement_mode();
    if matches!(mode, EntitlementMode::Off) {
        return Ok(true);
    }
    let org_id = scope.org_id().ok_or(StoreError::NoOrganization)?;
    Ok(read_plan(scope, &org_id, PlanRead::Read)
        .await?
        .resolve(mode)
        .can_use_fsrs)
}

/// Requires `can_use_fsrs` on the scope's organization, holding `OrgPlan` against
/// concurrent plan changes.
pub(crate) async fn require_fsrs(scope: &mut Scope<'_>) -> Result<(), StoreError> {
    let mode = scope.entitlement_mode();
    if matches!(mode, EntitlementMode::Off) {
        return Ok(());
    }
    let org_id = scope.org_id().ok_or(StoreError::NoOrganization)?;
    if read_plan(scope, &org_id, PlanRead::Held)
        .await?
        .resolve(mode)
        .can_use_fsrs
    {
        Ok(())
    } else {
        Err(OverPlan::Limit(Capability::CanUseFsrs).into())
    }
}
