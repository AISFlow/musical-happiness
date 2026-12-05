//! Where an organization grows by what its plan counts at once: a member, and an API
//! token of a member. Each holds the organization's plan ([`LockRank::OrgPlan`]) before
//! it counts, so that two at once are counted one after the other, and the second sees
//! the first. With the plans off nothing is read or held.

use fvoci_model::{Capability, EntitlementMode, Limit};

use super::OverPlan;
use super::ledger::counted;
use super::plans::{PlanRead, read_plan};
use crate::api_tokens::TokenToIssue;
use crate::db::{Id, Scope, Time};
use crate::error::StoreError;

/// Lets `user_id` become a member of the scope's organization only while its plan
/// allows one more: a member already, who is let in again, is not counted anew.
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
    let mut sql = scope.sql("SELECT 1 FROM organization_members WHERE org_id = ");
    sql.bind(Id(&org_id))
        .push_bind(" AND user_id = ", Id(user_id));
    if scope.exists(sql).await? {
        return Ok(());
    }
    let most = read_plan(scope, &org_id, PlanRead::Held)
        .await?
        .resolve(mode)
        .max_members;
    if matches!(most, Limit::Unlimited) {
        return Ok(());
    }
    let mut sql = scope.sql("SELECT COUNT(*) FROM organization_members WHERE org_id = ");
    sql.bind(Id(&org_id));
    let members: i64 = scope.first(sql).await?.unwrap_or(0);
    let one_more = counted(members)?.saturating_add(1);
    if most.admits(one_more) {
        Ok(())
    } else {
        Err(OverPlan::Limit(Capability::MaxMembers).into())
    }
}

/// Lets `token` be stored only while the plan of each organization it reaches allows
/// its maker one more token that reaches it: those of the maker that are not taken back
/// or past their end, and reach the organization, are counted. The plans are held in
/// the order of the organizations' identifiers.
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
    for org_id in org_ids {
        let most = read_plan(scope, org_id, PlanRead::Held)
            .await?
            .resolve(mode)
            .max_api_tokens_per_member;
        if matches!(most, Limit::Unlimited) {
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
