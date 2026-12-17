//! Cross-organization time entry reads, listing, and target workspace resolution.

use fvoci_model::{
    BlockType, ContainerKind, ContainerVisibility, TimeEntry, TimeEntryList, WorkspaceRole,
};

use super::rows::{
    TIME_ENTRY_COLUMNS, empty_list, mask_former_org_target, opt_id, org_opened_by, parse_org_kind,
    push_filter_clauses, select_active_with_visibility,
};
use super::workspace;
use super::{TimeEntryFilter, TimeReader};
use crate::blocks::Paging;
use crate::container_team_access;
use crate::db::{FromRow as _, Id, Scope, Sql};
use crate::directory::IN_USE;
use crate::error::StoreError;
use crate::snapshot::Snapshot;

impl TimeReader<'_> {
    /// Fail-closed allow-list of active organizations `(org_id, is_present_member)` holding
    /// at least one time entry of this user that `self.making` opens, as `snapshot` reads
    /// them: what else it reads of the entries agrees with the list.
    pub(super) async fn open_organizations(
        self,
        snapshot: &mut Snapshot<'_>,
    ) -> Result<Vec<(String, bool)>, StoreError> {
        let scope = snapshot.scope();
        let mut sql = scope.sql(
            "SELECT DISTINCT te.org_id, o.kind, o.deleted_at, p.id, \
             CASE WHEN u.password_hash = '' THEN '' ELSE 'set' END, \
             (o.kind = 'personal' OR o.owner_id = u.id \
              OR EXISTS (SELECT 1 FROM organization_members AS om \
                WHERE om.org_id = te.org_id AND om.user_id = u.id) \
              OR EXISTS (SELECT 1 FROM workspace_members AS wm \
                JOIN workspaces AS w ON w.id = wm.workspace_id \
                WHERE w.org_id = te.org_id AND w.deleted_at IS NULL AND wm.user_id = u.id",
        );
        sql.push(&scope.same_organization(&[("wm", "w")]))
            .push(
                ")) FROM time_entries AS te \
                 JOIN users AS u ON u.id = te.user_id \
                 JOIN organizations AS o ON o.id = te.org_id AND o.deleted_at IS NULL \
                 LEFT JOIN oidc_providers AS p ON p.org_id = te.org_id AND p.sso_required = ",
            )
            .bind(true)
            .push_bind(" WHERE te.user_id = ", Id(self.user_id));
        let mut open = Vec::new();
        for row in scope.fetch_all(sql).await? {
            let kind = parse_org_kind(&row.text(1)?)?;
            let deleted = row.opt_time(2)?.is_some();
            let required = opt_id(&row, 3)?;
            let password = row.text(4)?;
            let present = row.bool(5)?;
            if !deleted && org_opened_by(kind, required, &password, self.making) {
                open.push((row.id(0)?, present));
            }
        }
        Ok(open)
    }
}

pub(super) async fn active_time_entry(
    scope: &mut Scope<'_>,
    reader: TimeReader<'_>,
) -> Result<Option<TimeEntry>, StoreError> {
    Ok(select_active_with_visibility(scope, reader)
        .await?
        .filter(|row| row.visible)
        .map(|row| row.entry))
}

pub(super) async fn list_time_entries(
    snapshot: &mut Snapshot<'_>,
    reader: TimeReader<'_>,
    filter: &TimeEntryFilter<'_>,
    paging: Paging,
) -> Result<TimeEntryList, StoreError> {
    let open_all = reader.open_organizations(snapshot).await?;
    let scope = snapshot.scope();
    let targets_filtered = filter.block_id.is_some() || filter.container_id.is_some();
    let mut open = Vec::with_capacity(open_all.len());
    let mut former_orgs = std::collections::HashSet::new();
    for (org_id, present) in open_all {
        if !present {
            if targets_filtered {
                continue;
            }
            former_orgs.insert(org_id.clone());
        }
        open.push(org_id);
    }
    if open.is_empty() {
        return Ok(empty_list());
    }
    let mut list_sql = scope.sql([
        "SELECT ",
        TIME_ENTRY_COLUMNS,
        " FROM time_entries WHERE user_id = ",
    ]);
    push_filter(reader.user_id, &open, filter, &mut list_sql);
    list_sql
        .push(" ORDER BY started_at DESC, id DESC")
        .push_page(paging);
    let entries = scope
        .fetch_all(list_sql)
        .await?
        .iter()
        .map(|row| {
            let org_id = row.id(1)?;
            let mut entry = TimeEntry::from_row(row)?;
            if former_orgs.contains(&org_id) {
                mask_former_org_target(&mut entry);
            }
            Ok(entry)
        })
        .collect::<Result<Vec<_>, StoreError>>()?;

    let summary = workspace::read_summary_with(scope, filter, |sql| {
        push_filter(reader.user_id, &open, filter, sql);
    })
    .await?;
    Ok(TimeEntryList { entries, summary })
}

pub(super) async fn own_space_workspace_of(
    scope: &mut Scope<'_>,
    user_id: &str,
) -> Result<Option<String>, StoreError> {
    let mut sql = scope.sql(
        "SELECT o.default_workspace_id FROM organizations AS o \
         JOIN workspaces AS w ON w.id = o.default_workspace_id AND w.org_id = o.id \
         WHERE o.owner_id = ",
    );
    sql.bind(Id(user_id))
        .push(" AND o.deleted_at IS NULL AND w.deleted_at IS NULL");
    scope.first(sql).await
}

pub(super) async fn workspace_of_time_target(
    scope: &mut Scope<'_>,
    user_id: &str,
    container_id: Option<&str>,
    block_id: Option<&str>,
) -> Result<Option<String>, StoreError> {
    let mut sql = if let Some(bid) = block_id {
        target_block_workspace_sql(scope, user_id, bid, container_id)
    } else {
        target_container_workspace_sql(scope, user_id, container_id.unwrap_or_default())
    };
    sql.push(IN_USE)
        .push_bind(" AND b.is_template = ", false)
        .push_bind(" AND b.is_builtin = ", false);
    push_readable_container(&mut sql, scope, user_id);
    scope.first(sql).await
}

fn target_block_workspace_sql(
    scope: &Scope<'_>,
    user_id: &str,
    block_id: &str,
    container_id: Option<&str>,
) -> Sql {
    let no_card_template = scope.json_is_not_true("bl.fields", fvoci_model::TEMPLATE_FIELD);
    let mut sql = scope.sql(
        "SELECT t.id FROM blocks AS bl \
         JOIN containers AS b ON b.id = bl.container_id \
         JOIN workspaces AS t ON t.id = b.workspace_id \
         JOIN organizations AS o ON o.id = t.org_id \
         JOIN workspace_members AS wm \
           ON wm.workspace_id = t.id AND wm.user_id = ",
    );
    sql.bind(Id(user_id))
        .push_bind(" WHERE bl.id = ", Id(block_id))
        .push(&scope.same_organization(&[("bl", "b"), ("b", "t"), ("wm", "t")]))
        .push_bind(" AND ((bl.type = ", BlockType::Card.as_str())
        .push_bind(" AND b.kind = ", ContainerKind::Board.as_str())
        .push(" AND ")
        .push(&no_card_template)
        .push_bind(") OR (bl.type = ", BlockType::Unit.as_str())
        .push_bind(" AND b.kind = ", ContainerKind::Course.as_str())
        .push("))");
    if let Some(cid) = container_id {
        sql.push_bind(" AND b.id = ", Id(cid));
    }
    sql
}

fn target_container_workspace_sql(scope: &Scope<'_>, user_id: &str, container_id: &str) -> Sql {
    let mut sql = scope.sql(
        "SELECT t.id FROM containers AS b \
         JOIN workspaces AS t ON t.id = b.workspace_id \
         JOIN organizations AS o ON o.id = t.org_id \
         JOIN workspace_members AS wm \
           ON wm.workspace_id = t.id AND wm.user_id = ",
    );
    sql.bind(Id(user_id))
        .push_bind(" WHERE b.id = ", Id(container_id))
        .push(&scope.same_organization(&[("b", "t"), ("wm", "t")]))
        .push(" AND b.kind IN (")
        .bind_list([
            ContainerKind::Board.as_str(),
            ContainerKind::Course.as_str(),
        ])
        .push(")");
    sql
}

/// Appends the condition that `user_id` has read standing on container `b` (with workspace
/// membership `wm`).
fn push_readable_container(sql: &mut Sql, scope: &Scope<'_>, user_id: &str) {
    sql.push(
        " AND (EXISTS (SELECT 1 FROM container_members AS cm \
         WHERE cm.container_id = b.id AND cm.user_id = wm.user_id",
    )
    .push(&scope.same_organization(&[("cm", "b")]))
    .push(") OR ");
    container_team_access::push_has_team_role(sql, scope, user_id);
    sql.push_bind(" OR (b.visibility = ", ContainerVisibility::Open.as_str())
        .push(" AND b.kind IN (")
        .bind_list([
            ContainerKind::Board.as_str(),
            ContainerKind::Course.as_str(),
        ])
        .push_bind(") AND wm.role <> ", WorkspaceRole::Guest.as_str())
        .push("))");
}

fn push_filter(user_id: &str, open: &[String], filter: &TimeEntryFilter<'_>, sql: &mut Sql) {
    sql.bind(Id(user_id))
        .push(" AND org_id IN (")
        .bind_list(open.iter().map(|org_id| Id(org_id)))
        .push(")");
    push_filter_clauses(filter, sql);
}
