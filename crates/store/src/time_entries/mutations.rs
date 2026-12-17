//! Timer transitions and time entry create, patch, and delete writes.

use fvoci_model::{StartedTimeEntry, TimeEntry, TimeEntryPatch, new_id};

use super::rows::{select_active_with_visibility, select_entry_with_visibility};
use super::{NewStoredTimeEntry, TimeEntryPatchOutcome, TimeReader};
use crate::db::{Id, OptId, OptTime, Param, Scope, Time};
use crate::error::StoreError;
use crate::users;

pub(super) async fn start_time_entry(
    scope: &mut Scope<'_>,
    reader: TimeReader<'_>,
    org_id: &str,
    new: &NewStoredTimeEntry<'_>,
    now: i64,
) -> Result<StartedTimeEntry, StoreError> {
    users::lock_user(scope, reader.user_id).await?;
    if !user_present_in_active_org(scope, reader.user_id, org_id).await? {
        return Err(StoreError::NotFound("target".to_owned()));
    }
    let mut stopped_visible = None;
    if let Some(mut active) = select_active_with_visibility(scope, reader).await? {
        let stop_at = now.max(active.entry.started_at);
        let stop_updated_at = now.max(active.entry.updated_at);
        stop_active_row(
            scope,
            &active.entry.id,
            reader.user_id,
            stop_at,
            stop_updated_at,
        )
        .await?;
        active.entry.ended_at = Some(stop_at);
        active.entry.updated_at = stop_updated_at;
        if active.visible {
            stopped_visible = Some(active.entry);
        }
    }
    let entry = build_entry(new, now, None, now);
    insert_row(scope, org_id, reader.user_id, &entry).await?;
    Ok(StartedTimeEntry {
        entry,
        stopped: stopped_visible,
    })
}

pub(super) async fn stop_time_entry(
    scope: &mut Scope<'_>,
    reader: TimeReader<'_>,
    now: i64,
) -> Result<Option<TimeEntry>, StoreError> {
    if !lock_user_if_in_use(scope, reader.user_id).await? {
        return Ok(None);
    }
    let Some(mut active) = select_active_with_visibility(scope, reader).await? else {
        return Ok(None);
    };
    if !active.visible {
        return Ok(None);
    }
    let stop_at = now.max(active.entry.started_at);
    let stop_updated_at = now.max(active.entry.updated_at);
    stop_active_row(
        scope,
        &active.entry.id,
        reader.user_id,
        stop_at,
        stop_updated_at,
    )
    .await?;
    active.entry.ended_at = Some(stop_at);
    active.entry.updated_at = stop_updated_at;
    Ok(Some(active.entry))
}

pub(super) async fn create_time_entry(
    scope: &mut Scope<'_>,
    user_id: &str,
    new: &NewStoredTimeEntry<'_>,
    started_at: i64,
    ended_at: i64,
    now: i64,
) -> Result<TimeEntry, StoreError> {
    let org_id = scope.org_id().ok_or(StoreError::NoOrganization)?;
    if !users::hold_in_use(scope, user_id).await? {
        return Err(StoreError::UserNotFound(user_id.to_owned()));
    }
    if !user_present_in_active_org(scope, user_id, &org_id).await? {
        return Err(StoreError::NotFound("target".to_owned()));
    }
    let entry = build_entry(new, started_at, Some(ended_at), now);
    insert_row(scope, &org_id, user_id, &entry).await?;
    Ok(entry)
}

pub(super) async fn patch_time_entry(
    scope: &mut Scope<'_>,
    reader: TimeReader<'_>,
    entry_id: &str,
    patch: &TimeEntryPatch,
    now: i64,
) -> Result<TimeEntryPatchOutcome, StoreError> {
    if !lock_user_if_in_use(scope, reader.user_id).await? {
        return Ok(TimeEntryPatchOutcome::NotFound);
    }
    let Some(found) = select_entry_with_visibility(scope, reader, entry_id).await? else {
        return Ok(TimeEntryPatchOutcome::NotFound);
    };
    if !found.visible {
        return Ok(TimeEntryPatchOutcome::NotFound);
    }
    let mut entry = found.entry;
    apply_patch(&mut entry, patch);
    if entry
        .ended_at
        .is_some_and(|ended_at| ended_at < entry.started_at)
    {
        return Ok(TimeEntryPatchOutcome::EndedBeforeStarted);
    }
    entry.updated_at = now.max(entry.updated_at);
    let mut update = scope.sql("UPDATE time_entries SET kind = ");
    update
        .bind(entry.kind.as_str())
        .push_bind(", started_at = ", Time(entry.started_at))
        .push_bind(", ended_at = ", OptTime(entry.ended_at))
        .push_bind(", note = ", entry.note.as_str())
        .push_bind(", updated_at = ", Time(entry.updated_at))
        .push_bind(" WHERE id = ", Id(&entry.id))
        .push_bind(" AND user_id = ", Id(reader.user_id));
    scope.execute(update).await?;
    Ok(TimeEntryPatchOutcome::Updated(entry))
}

pub(super) async fn delete_time_entry(
    scope: &mut Scope<'_>,
    reader: TimeReader<'_>,
    entry_id: &str,
) -> Result<bool, StoreError> {
    if !lock_user_if_in_use(scope, reader.user_id).await? {
        return Ok(false);
    }
    let Some(found) = select_entry_with_visibility(scope, reader, entry_id).await? else {
        return Ok(false);
    };
    if !found.visible {
        return Ok(false);
    }
    let mut sql = scope.sql("DELETE FROM time_entries WHERE id = ");
    sql.bind(Id(entry_id))
        .push_bind(" AND user_id = ", Id(reader.user_id));
    Ok(scope.execute(sql).await? > 0)
}

/// Lock-free check (never locks `organizations` after `users`, preserving the global lock
/// order) that `org_id` is still active and `user_id` still owns or belongs to it.
pub(super) async fn user_present_in_active_org(
    scope: &mut Scope<'_>,
    user_id: &str,
    org_id: &str,
) -> Result<bool, StoreError> {
    let mut sql = scope.sql("SELECT 1 FROM organizations AS o WHERE o.id = ");
    sql.bind(Id(org_id))
        .push(" AND o.deleted_at IS NULL AND (o.owner_id = ")
        .bind(Id(user_id))
        .push(
            " OR EXISTS (SELECT 1 FROM organization_members AS om WHERE om.org_id = o.id \
               AND om.user_id = ",
        )
        .bind(Id(user_id))
        .push(
            ") OR EXISTS (SELECT 1 FROM workspace_members AS wm \
               JOIN workspaces AS w ON w.id = wm.workspace_id \
               WHERE w.org_id = o.id AND w.deleted_at IS NULL AND wm.user_id = ",
        )
        .bind(Id(user_id))
        .push(&scope.same_organization(&[("wm", "w")]))
        .push("))");
    scope.exists(sql).await
}

pub(super) async fn lock_user_if_in_use(
    scope: &mut Scope<'_>,
    user_id: &str,
) -> Result<bool, StoreError> {
    match users::lock_user(scope, user_id).await {
        Ok(()) => Ok(true),
        Err(StoreError::UserNotFound(_)) => Ok(false),
        Err(error) => Err(error),
    }
}

async fn stop_active_row(
    scope: &mut Scope<'_>,
    entry_id: &str,
    user_id: &str,
    ended_at: i64,
    updated_at: i64,
) -> Result<(), StoreError> {
    let mut sql = scope.sql("UPDATE time_entries SET ended_at = ");
    sql.bind(Time(ended_at))
        .push_bind(", updated_at = ", Time(updated_at))
        .push_bind(" WHERE id = ", Id(entry_id))
        .push_bind(" AND user_id = ", Id(user_id))
        .push(" AND ended_at IS NULL");
    scope.execute(sql).await?;
    Ok(())
}

pub(super) fn apply_patch(entry: &mut TimeEntry, patch: &TimeEntryPatch) {
    if let Some(kind) = patch.kind {
        entry.kind = kind;
    }
    if let Some(started_at) = patch.started_at {
        entry.started_at = started_at;
    }
    if let Some(ended_at) = patch.ended_at {
        entry.ended_at = Some(ended_at);
    }
    if let Some(note) = &patch.note {
        entry.note.clone_from(note);
    }
}

fn build_entry(
    new: &NewStoredTimeEntry<'_>,
    started_at: i64,
    ended_at: Option<i64>,
    now: i64,
) -> TimeEntry {
    TimeEntry {
        id: new_id(),
        workspace_id: new.workspace_id.map(str::to_owned),
        container_id: new.container_id.map(str::to_owned),
        block_id: new.block_id.map(str::to_owned),
        target_kind: new.target_kind,
        target_title: new.target_title.map(str::to_owned),
        kind: new.kind,
        started_at,
        ended_at,
        note: new.note.to_owned(),
        created_at: now,
        updated_at: now,
    }
}

async fn insert_row(
    scope: &mut Scope<'_>,
    org_id: &str,
    user_id: &str,
    entry: &TimeEntry,
) -> Result<(), StoreError> {
    let mut sql = scope.sql(
        "INSERT INTO time_entries (id, org_id, user_id, workspace_id, container_id, block_id, \
         target_kind, target_title, kind, started_at, ended_at, note, created_at, updated_at) \
         VALUES (",
    );
    sql.bind(Id(&entry.id))
        .push_bind(", ", Id(org_id))
        .push_bind(", ", Id(user_id))
        .push_bind(", ", OptId(entry.workspace_id.as_deref().unwrap_or("")))
        .push_bind(", ", OptId(entry.container_id.as_deref().unwrap_or("")))
        .push_bind(", ", OptId(entry.block_id.as_deref().unwrap_or("")))
        .push_bind(
            ", ",
            Param::OptText(entry.target_kind.map(|kind| kind.as_str().to_owned())),
        )
        .push_bind(", ", Param::OptText(entry.target_title.clone()))
        .push_bind(", ", entry.kind.as_str())
        .push_bind(", ", Time(entry.started_at))
        .push_bind(", ", OptTime(entry.ended_at))
        .push_bind(", ", entry.note.as_str())
        .push_bind(", ", Time(entry.created_at))
        .push_bind(", ", Time(entry.updated_at))
        .push(")");
    scope.execute(sql).await?;
    Ok(())
}
