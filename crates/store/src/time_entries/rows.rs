//! Row decoding, session-wall visibility checks, and filter clauses for `time_entries`.

use fvoci_model::{
    OrgKind, TimeEntry, TimeEntryKind, TimeEntryList, TimeEntrySummary, TimeTargetKind,
};

use super::{TimeEntryFilter, TimeReader};
use crate::db::{FromRow, Id, Row, Scope, Sql, Time};
use crate::directory::{Making, SessionTaken};
use crate::error::StoreError;

pub(super) const TIME_ENTRY_COLUMNS: &str = "id, org_id, workspace_id, container_id, block_id, target_kind, \
     target_title, kind, started_at, ended_at, note, created_at, updated_at";

/// Single-row `SELECT` joining the user, organization, and SSO provider so session-wall
/// visibility is evaluated atomically on the target row itself (O(1), fail-closed, zero
/// TOCTOU). The trailing `p.sso_required = ` takes a `true` boolean bind.
const VISIBLE_ENTRY_SELECT: &str = "\
    SELECT te.id, te.org_id, te.workspace_id, te.container_id, te.block_id, \
           te.target_kind, te.target_title, te.kind, te.started_at, te.ended_at, \
           te.note, te.created_at, te.updated_at, o.kind, o.deleted_at, p.id, \
           CASE WHEN u.password_hash = '' THEN '' ELSE 'set' END, \
           (o.kind = 'personal' OR o.owner_id = te.user_id \
            OR EXISTS (SELECT 1 FROM organization_members AS om \
              WHERE om.org_id = te.org_id AND om.user_id = te.user_id) \
            OR EXISTS (SELECT 1 FROM workspace_members AS wm \
              JOIN workspaces AS w ON w.id = wm.workspace_id \
              WHERE w.org_id = te.org_id AND w.deleted_at IS NULL AND wm.user_id = te.user_id)) \
    FROM time_entries AS te \
    JOIN users AS u ON u.id = te.user_id \
    LEFT JOIN organizations AS o ON o.id = te.org_id \
    LEFT JOIN oidc_providers AS p ON p.org_id = te.org_id AND p.sso_required = ";

/// Single row paired with whether the caller's session opens its organization.
pub(super) struct VisibleRow {
    pub(super) entry: TimeEntry,
    pub(super) visible: bool,
}

pub(super) async fn select_active_with_visibility(
    scope: &mut Scope<'_>,
    reader: TimeReader<'_>,
) -> Result<Option<VisibleRow>, StoreError> {
    let mut sql = scope.sql(VISIBLE_ENTRY_SELECT);
    sql.bind(true)
        .push_bind(" WHERE te.user_id = ", Id(reader.user_id))
        .push(" AND te.ended_at IS NULL");
    scope
        .fetch_optional(sql)
        .await?
        .map(|row| row_to_visible(&row, reader.making))
        .transpose()
}

pub(super) async fn select_entry_with_visibility(
    scope: &mut Scope<'_>,
    reader: TimeReader<'_>,
    entry_id: &str,
) -> Result<Option<VisibleRow>, StoreError> {
    let mut sql = scope.sql(VISIBLE_ENTRY_SELECT);
    sql.bind(true)
        .push_bind(" WHERE te.user_id = ", Id(reader.user_id))
        .push_bind(" AND te.id = ", Id(entry_id));
    scope
        .fetch_optional(sql)
        .await?
        .map(|row| row_to_visible(&row, reader.making))
        .transpose()
}

pub(super) fn push_filter_clauses(filter: &TimeEntryFilter<'_>, sql: &mut Sql) {
    // The entries that meet the window: a finished one that started in it, one that ran
    // into it from before, and the running one, which runs until now, if the window began
    // by then. A running one meets no window to come by its start: a patch may have moved
    // the start past now, and it has run no time yet.
    if let Some(from) = filter.from {
        sql.push_bind(" AND ((started_at >= ", Time(from))
            .push_bind(" AND ended_at IS NOT NULL) OR ended_at > ", Time(from));
        if filter.now.is_none_or(|now| now > from) {
            sql.push(" OR ended_at IS NULL");
        }
        sql.push(")");
    }
    if let Some(to) = filter.to {
        sql.push_bind(" AND started_at <= ", Time(to));
    }
    if let Some(kind) = filter.kind {
        sql.push_bind(" AND kind = ", kind.as_str());
    }
    if let Some(block_id) = filter.block_id {
        sql.push_bind(" AND block_id = ", Id(block_id));
    }
    if let Some(container_id) = filter.container_id {
        sql.push_bind(" AND container_id = ", Id(container_id));
    }
}

pub(super) fn empty_list() -> TimeEntryList {
    TimeEntryList {
        entries: Vec::new(),
        summary: TimeEntrySummary::default(),
    }
}

pub(super) fn org_opened_by(
    kind: OrgKind,
    required_provider: Option<String>,
    password: &str,
    making: Making<&str>,
) -> bool {
    let takes = match kind {
        OrgKind::Personal => SessionTaken::of_space(password),
        OrgKind::Shared => SessionTaken::of_organization(required_provider),
    };
    takes.opened_by(making)
}

fn row_to_visible(row: &Row, making: Making<&str>) -> Result<VisibleRow, StoreError> {
    let mut entry = TimeEntry::from_row(row)?;
    let visible = match row.opt_text(13)? {
        Some(kind_text) => {
            let kind = parse_org_kind(&kind_text)?;
            let deleted = row.opt_time(14)?.is_some();
            let required = opt_id(row, 15)?;
            let password = row.text(16)?;
            let present = row.bool(17)?;
            if !present {
                mask_former_org_target(&mut entry);
            }
            !deleted && org_opened_by(kind, required, &password, making)
        }
        None => false,
    };
    Ok(VisibleRow { entry, visible })
}

pub(super) fn mask_former_org_target(entry: &mut TimeEntry) {
    entry.workspace_id = None;
    entry.container_id = None;
    entry.block_id = None;
    entry.target_kind = None;
    entry.target_title = None;
}

impl FromRow for TimeEntry {
    fn from_row(row: &Row) -> Result<Self, StoreError> {
        let target_kind = row
            .opt_text(5)?
            .map(|text| parse_target_kind(&text))
            .transpose()?;
        Ok(TimeEntry {
            id: row.id(0)?,
            workspace_id: opt_id(row, 2)?,
            container_id: opt_id(row, 3)?,
            block_id: opt_id(row, 4)?,
            target_kind,
            target_title: row.opt_text(6)?,
            kind: parse_entry_kind(&row.text(7)?)?,
            started_at: row.time(8)?,
            ended_at: row.opt_time(9)?,
            note: row.text(10)?,
            created_at: row.time(11)?,
            updated_at: row.time(12)?,
        })
    }
}

pub(super) fn opt_id(row: &Row, index: usize) -> Result<Option<String>, StoreError> {
    Ok(Some(row.id(index)?).filter(|id| !id.is_empty()))
}

pub(super) fn parse_entry_kind(text: &str) -> Result<TimeEntryKind, StoreError> {
    text.parse().map_err(|error| StoreError::Corrupt {
        column: "kind",
        reason: format!("{error}"),
    })
}

fn parse_target_kind(text: &str) -> Result<TimeTargetKind, StoreError> {
    text.parse().map_err(|error| StoreError::Corrupt {
        column: "target_kind",
        reason: format!("{error}"),
    })
}

pub(super) fn parse_org_kind(text: &str) -> Result<OrgKind, StoreError> {
    text.parse().map_err(|error| StoreError::Corrupt {
        column: "kind",
        reason: format!("{error}"),
    })
}
