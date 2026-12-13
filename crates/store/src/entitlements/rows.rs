//! SQL column projections, row decoding, and grant writes for `entitlement_tiers` and
//! `org_entitlements`.

use fvoci_model::{
    BillingMode, BillingSelection, EntitlementOverrides, Entitlements, Limit,
    ParseBillingModeError, ParseTierError, PerSeatScaling, Tier,
};

use super::plans::{OrgPlan, PlanGrant};
use crate::db::{Id, OptId, Param, Row, Scope, Time};
use crate::directory::org_kind;
use crate::error::StoreError;

/// A row of `entitlement_tiers`: the tier, its flat capability pools, and its optional
/// per-seat scaling rules.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TierRow {
    /// The capability tier.
    pub tier: Tier,
    /// Flat-rate capability values and boolean feature flags.
    pub values: Entitlements,
    /// Per-seat pool scaling parameters (`None` on flat-only tiers).
    pub per_seat: Option<PerSeatScaling>,
}

/// The 4 per-seat scaling columns of `entitlement_tiers` (`t`).
const TIER_PER_SEAT_COLUMNS: &str = "t.per_seat_break_even_seats::bigint, \
     t.per_seat_storage_bytes, t.per_seat_mail_per_month, t.per_seat_forms_per_month";

/// The 22 capability columns of `entitlement_tiers` (`t`), in [`fvoci_model::Capability::ALL`]
/// order.
const TIER_CAP_COLUMNS: &str = "t.max_members, t.max_storage_bytes, t.max_file_bytes, \
     t.form_submissions_per_month, t.workspace_mail_per_month, t.can_require_sso, \
     t.max_api_tokens_per_member, t.max_org_webhooks, t.can_hide_form_badge, \
     t.can_export_audit_log, t.trash_retention_days::bigint, t.can_use_byok_embeddings, \
     t.can_use_hosted_embeddings, t.can_enforce_private_embeddings, t.can_use_hwp_rag, \
     t.can_edit_hwp_studio, t.can_ingest_doi_arxiv, t.can_use_fsrs, t.can_seal_revisions, \
     t.can_use_board_automations, t.can_use_org_webhooks, t.can_manage_enterprise_policies";

/// The 22 override columns of `org_entitlements` (`e`), matching [`TIER_CAP_COLUMNS`].
const OVERRIDE_CAP_COLUMNS: &str = "e.max_members, e.max_storage_bytes, e.max_file_bytes, \
     e.form_submissions_per_month, e.workspace_mail_per_month, e.can_require_sso, \
     e.max_api_tokens_per_member, e.max_org_webhooks, e.can_hide_form_badge, \
     e.can_export_audit_log, e.trash_retention_days::bigint, e.can_use_byok_embeddings, \
     e.can_use_hosted_embeddings, e.can_enforce_private_embeddings, e.can_use_hwp_rag, \
     e.can_edit_hwp_studio, e.can_ingest_doi_arxiv, e.can_use_fsrs, e.can_seal_revisions, \
     e.can_use_board_automations, e.can_use_org_webhooks, e.can_manage_enterprise_policies";

/// Leading columns of a plan read before per-seat scaling, tier values, and overrides.
const PLAN_HEAD_COLUMNS: &str = "e.org_id, o.kind, o.name, e.tier, e.billing_mode, \
     e.licensed_seats::bigint, e.alpha_early_adopter, e.granted_by, e.granted_at, e.reason, \
     (o.kind = 'shared' AND NOT o.is_system AND o.deleted_at IS NULL)";

/// Parts of the plan `SELECT` list, up to the `WHERE e.org_id = ` placeholder.
pub(super) const PLAN_SELECT_PARTS: [&str; 8] = [
    "SELECT ",
    PLAN_HEAD_COLUMNS,
    ", ",
    TIER_PER_SEAT_COLUMNS,
    ", ",
    TIER_CAP_COLUMNS,
    ", ",
    OVERRIDE_CAP_COLUMNS,
];

/// The tables of [`PLAN_SELECT_PARTS`], up to the organization's identifier.
pub(super) const PLAN_FROM: &str = " FROM org_entitlements AS e \
     JOIN entitlement_tiers AS t ON t.tier = e.tier \
     JOIN organizations AS o ON o.id = e.org_id WHERE e.org_id = ";

/// Parts of the `entitlement_tiers` catalog `SELECT`.
pub(super) const TIERS_SELECT_PARTS: [&str; 5] = [
    "SELECT t.tier, ",
    TIER_PER_SEAT_COLUMNS,
    ", ",
    TIER_CAP_COLUMNS,
    " FROM entitlement_tiers AS t",
];

const PER_SEAT_AT: usize = 11;
const TIER_VALUES_AT: usize = PER_SEAT_AT + 4;
const OVERRIDES_AT: usize = TIER_VALUES_AT + 22;
/// Total columns selected by [`PLAN_SELECT_PARTS`].
pub(super) const PLAN_COLUMN_COUNT: usize = OVERRIDES_AT + 22;

/// Decodes a row of [`TIERS_SELECT_PARTS`].
pub(super) fn tier_row_from_row(row: &Row) -> Result<TierRow, StoreError> {
    let tier: Tier = row
        .text(0)?
        .parse()
        .map_err(|error: ParseTierError| StoreError::Corrupt {
            column: "tier",
            reason: error.to_string(),
        })?;
    Ok(TierRow {
        tier,
        per_seat: per_seat_scaling(row, 1)?,
        values: tier_values(row, 5)?,
    })
}

/// Decodes a row of [`PLAN_SELECT_PARTS`].
pub(super) fn plan_from_row(row: &Row) -> Result<OrgPlan, StoreError> {
    let tier: Tier = row
        .text(3)?
        .parse()
        .map_err(|error: ParseTierError| StoreError::Corrupt {
            column: "tier",
            reason: error.to_string(),
        })?;
    let billing_mode: BillingMode =
        row.text(4)?
            .parse()
            .map_err(|error: ParseBillingModeError| StoreError::Corrupt {
                column: "billing_mode",
                reason: error.to_string(),
            })?;
    Ok(OrgPlan {
        org_id: row.id(0)?,
        kind: org_kind(row, 1)?,
        name: row.text(2)?,
        tier,
        billing_mode,
        licensed_seats: opt_u32(row, 5, "licensed_seats")?,
        alpha_early_adopter: row.bool(6)?,
        granted_by: row.opt_id(7)?,
        granted_at: row.time(8)?,
        reason: row.text(9)?,
        grantable: row.bool(10)?,
        per_seat: per_seat_scaling(row, PER_SEAT_AT)?,
        tier_values: tier_values(row, TIER_VALUES_AT)?,
        overrides: overrides(row, OVERRIDES_AT)?,
    })
}

/// Writes `grant` with resolved `tier` and `billing` to the plan of `org_id`, held already.
pub(super) async fn write_grant(
    scope: &mut Scope<'_>,
    org_id: &str,
    grant: &PlanGrant<'_>,
    tier: Tier,
    billing: BillingSelection,
) -> Result<(), StoreError> {
    let now = scope.now_millis();
    let set = grant.grant;
    let ov = &set.overrides;
    let mut sql = scope.sql("UPDATE org_entitlements SET tier = ");
    sql.bind(tier.as_str())
        .push_bind(", billing_mode = ", billing.billing_mode.as_str())
        .push_bind(", licensed_seats = ", opt_u32_param(billing.licensed_seats))
        .push("::integer")
        .push_bind(", alpha_early_adopter = ", set.alpha_early_adopter)
        .push_bind(
            ", granted_by = ",
            OptId(grant.granted_by.unwrap_or_default()),
        )
        .push_bind(", granted_at = ", Time(now))
        .push_bind(", reason = ", set.reason.as_str())
        .push_bind(", max_members = ", count(ov.max_members)?)
        .push_bind(", max_storage_bytes = ", count(ov.max_storage_bytes)?)
        .push_bind(", max_file_bytes = ", count(ov.max_file_bytes)?)
        .push_bind(
            ", form_submissions_per_month = ",
            count(ov.form_submissions_per_month)?,
        )
        .push_bind(
            ", workspace_mail_per_month = ",
            count(ov.workspace_mail_per_month)?,
        )
        .push_bind(", can_require_sso = ", flag(ov.can_require_sso))
        .push_bind(
            ", max_api_tokens_per_member = ",
            count(ov.max_api_tokens_per_member)?,
        )
        .push_bind(", max_org_webhooks = ", count(ov.max_org_webhooks)?)
        .push_bind(", can_hide_form_badge = ", flag(ov.can_hide_form_badge))
        .push_bind(", can_export_audit_log = ", flag(ov.can_export_audit_log))
        .push_bind(
            ", trash_retention_days = ",
            opt_u32_param(ov.trash_retention_days),
        )
        .push("::integer")
        .push_bind(
            ", can_use_byok_embeddings = ",
            flag(ov.can_use_byok_embeddings),
        )
        .push_bind(
            ", can_use_hosted_embeddings = ",
            flag(ov.can_use_hosted_embeddings),
        )
        .push_bind(
            ", can_enforce_private_embeddings = ",
            flag(ov.can_enforce_private_embeddings),
        )
        .push_bind(", can_use_hwp_rag = ", flag(ov.can_use_hwp_rag))
        .push_bind(", can_edit_hwp_studio = ", flag(ov.can_edit_hwp_studio))
        .push_bind(", can_ingest_doi_arxiv = ", flag(ov.can_ingest_doi_arxiv))
        .push_bind(", can_use_fsrs = ", flag(ov.can_use_fsrs))
        .push_bind(", can_seal_revisions = ", flag(ov.can_seal_revisions))
        .push_bind(
            ", can_use_board_automations = ",
            flag(ov.can_use_board_automations),
        )
        .push_bind(", can_use_org_webhooks = ", flag(ov.can_use_org_webhooks))
        .push_bind(
            ", can_manage_enterprise_policies = ",
            flag(ov.can_manage_enterprise_policies),
        )
        .push_bind(" WHERE org_id = ", Id(org_id));
    scope.execute(sql).await?;
    Ok(())
}

/// An override of a number, as a `bigint` that may be `NULL`.
fn count(value: Option<u64>) -> Result<Param, StoreError> {
    let value = value
        .map(i64::try_from)
        .transpose()
        .map_err(|error| StoreError::Corrupt {
            column: "(parameter)",
            reason: error.to_string(),
        })?;
    Ok(Param::OptInt(value))
}

/// A `u32` parameter castable to PostgreSQL `integer` or `NULL`.
fn opt_u32_param(value: Option<u32>) -> Param {
    Param::OptInt(value.map(i64::from))
}

/// An override of a flag, as a `boolean` that may be `NULL`.
const fn flag(value: Option<bool>) -> Param {
    Param::OptBool(value)
}

/// A `bigint` column decoded as `Option<u64>`.
fn number(row: &Row, index: usize) -> Result<Option<u64>, StoreError> {
    row.opt_int(index)?
        .map(u64::try_from)
        .transpose()
        .map_err(|error| StoreError::Corrupt {
            column: "(a capability)",
            reason: error.to_string(),
        })
}

/// An `integer` column (cast to `bigint` in SQL) decoded as `Option<u32>`.
fn opt_u32(row: &Row, index: usize, column: &'static str) -> Result<Option<u32>, StoreError> {
    row.opt_int(index)?
        .map(u32::try_from)
        .transpose()
        .map_err(|error| StoreError::Corrupt {
            column,
            reason: error.to_string(),
        })
}

/// Decodes the 4 per-seat scaling columns starting at `at`.
fn per_seat_scaling(row: &Row, at: usize) -> Result<Option<PerSeatScaling>, StoreError> {
    let break_even = opt_u32(row, at, "per_seat_break_even_seats")?;
    let storage = number(row, at + 1)?;
    let mail = number(row, at + 2)?;
    let forms = number(row, at + 3)?;
    match (break_even, storage, mail, forms) {
        (None, None, None, None) => Ok(None),
        (
            Some(break_even_seats),
            Some(storage_bytes),
            Some(mail_per_month),
            Some(forms_per_month),
        ) if break_even_seats >= 2 => Ok(Some(PerSeatScaling {
            break_even_seats,
            storage_bytes,
            mail_per_month,
            forms_per_month,
        })),
        _ => Err(StoreError::Corrupt {
            column: "per_seat_break_even_seats",
            reason: "incomplete or invalid per-seat scaling columns".to_owned(),
        }),
    }
}

/// Decodes the 22 tier capability columns starting at `at`.
fn tier_values(row: &Row, at: usize) -> Result<Entitlements, StoreError> {
    let limit = |offset: usize| number(row, at + offset).map(Limit::of);
    Ok(Entitlements {
        max_members: limit(0)?,
        max_storage_bytes: limit(1)?,
        max_file_bytes: limit(2)?,
        form_submissions_per_month: limit(3)?,
        workspace_mail_per_month: limit(4)?,
        can_require_sso: row.bool(at + 5)?,
        max_api_tokens_per_member: limit(6)?,
        max_org_webhooks: limit(7)?,
        can_hide_form_badge: row.bool(at + 8)?,
        can_export_audit_log: row.bool(at + 9)?,
        trash_retention_days: opt_u32(row, at + 10, "trash_retention_days")?,
        can_use_byok_embeddings: row.bool(at + 11)?,
        can_use_hosted_embeddings: row.bool(at + 12)?,
        can_enforce_private_embeddings: row.bool(at + 13)?,
        can_use_hwp_rag: row.bool(at + 14)?,
        can_edit_hwp_studio: row.bool(at + 15)?,
        can_ingest_doi_arxiv: row.bool(at + 16)?,
        can_use_fsrs: row.bool(at + 17)?,
        can_seal_revisions: row.bool(at + 18)?,
        can_use_board_automations: row.bool(at + 19)?,
        can_use_org_webhooks: row.bool(at + 20)?,
        can_manage_enterprise_policies: row.bool(at + 21)?,
    })
}

/// Decodes the 22 override capability columns starting at `at`.
fn overrides(row: &Row, at: usize) -> Result<EntitlementOverrides, StoreError> {
    Ok(EntitlementOverrides {
        max_members: number(row, at)?,
        max_storage_bytes: number(row, at + 1)?,
        max_file_bytes: number(row, at + 2)?,
        form_submissions_per_month: number(row, at + 3)?,
        workspace_mail_per_month: number(row, at + 4)?,
        can_require_sso: row.opt_bool(at + 5)?,
        max_api_tokens_per_member: number(row, at + 6)?,
        max_org_webhooks: number(row, at + 7)?,
        can_hide_form_badge: row.opt_bool(at + 8)?,
        can_export_audit_log: row.opt_bool(at + 9)?,
        trash_retention_days: opt_u32(row, at + 10, "trash_retention_days")?,
        can_use_byok_embeddings: row.opt_bool(at + 11)?,
        can_use_hosted_embeddings: row.opt_bool(at + 12)?,
        can_enforce_private_embeddings: row.opt_bool(at + 13)?,
        can_use_hwp_rag: row.opt_bool(at + 14)?,
        can_edit_hwp_studio: row.opt_bool(at + 15)?,
        can_ingest_doi_arxiv: row.opt_bool(at + 16)?,
        can_use_fsrs: row.opt_bool(at + 17)?,
        can_seal_revisions: row.opt_bool(at + 18)?,
        can_use_board_automations: row.opt_bool(at + 19)?,
        can_use_org_webhooks: row.opt_bool(at + 20)?,
        can_manage_enterprise_policies: row.opt_bool(at + 21)?,
    })
}
