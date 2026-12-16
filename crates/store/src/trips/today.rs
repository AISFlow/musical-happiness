//! The trips `'Today'` shows: the readable ones that are on or start within a week
//! (`D-7` .. `end_date`), each with its note of today and how far its checklists are.

use std::collections::BTreeMap;

use fvoci_model::{
    ContainerKind, ContainerVisibility, TODAY_SECTION_LIMIT, TodayTripItem, TodayTripNote,
    TodayWorkspaceMeta, WorkspaceRole, add_days, days_between,
};

use super::notes::days::DayPlaces;
use crate::containers::inherited_members_source;
use crate::db::{Id, Scope, Sql};
use crate::error::StoreError;

/// Output of [`workspace_today_trips_in`].
pub(crate) struct WorkspaceTodayTrips {
    pub trips: Vec<TodayTripItem>,
    pub has_more_trips: bool,
}

/// Reads the active and upcoming (`D-7`..`end_date`) trips `user_id` reads inside
/// `workspace_id`, with their notes' checklists, on an existing `scope`.
pub(crate) async fn workspace_today_trips_in(
    scope: &mut Scope<'_>,
    workspace_id: &str,
    workspace: &TodayWorkspaceMeta,
    user_id: &str,
    today_str: &str,
) -> Result<WorkspaceTodayTrips, StoreError> {
    let Some(upcoming_until) = add_days(today_str, 7) else {
        return Ok(empty_today_trips());
    };
    let visible = list_readable_trips(scope, workspace_id, user_id).await?;
    if visible.is_empty() {
        return Ok(empty_today_trips());
    }
    let trip_ids: Vec<&str> = visible.iter().map(|t| t.id.as_str()).collect();
    let tasks = load_note_tasks(scope, &trip_ids, today_str).await?;
    let (trips, has_more_trips) =
        assemble_today_trips(&visible, workspace, today_str, &upcoming_until, tasks);
    Ok(WorkspaceTodayTrips {
        trips,
        has_more_trips,
    })
}

pub(crate) fn empty_today_trips() -> WorkspaceTodayTrips {
    WorkspaceTodayTrips {
        trips: Vec::new(),
        has_more_trips: false,
    }
}

struct ReadableTripRow {
    id: String,
    title: String,
    icon: String,
    start_date: Option<String>,
    end_date: Option<String>,
}

/// Builds the query listing readable non-template trips in `workspace_id` for `user_id`.
pub(crate) fn readable_trips_sql(scope: &Scope<'_>, workspace_id: &str, user_id: &str) -> Sql {
    let inherited = inherited_members_source(scope);
    let mut sql = scope.sql(["SELECT c.id, c.title, c.icon, s.start_date, s.end_date \
         FROM containers AS c \
         LEFT JOIN trip_settings AS s ON s.container_id = c.id"]);
    sql.push(&scope.same_organization(&[("s", "c")]))
        .push(" LEFT JOIN container_members AS cm ON cm.container_id = c.id")
        .push_bind(" AND cm.user_id = ", Id(user_id))
        .push(&scope.same_organization(&[("cm", "c")]))
        .push(" LEFT JOIN ")
        .push(&inherited)
        .push(" AS im ON im.container_id = c.id")
        .push_bind(" AND im.user_id = ", Id(user_id))
        .push(&scope.same_organization(&[("im", "c")]))
        .push(" LEFT JOIN workspace_members AS wm ON wm.workspace_id = c.workspace_id")
        .push_bind(" AND wm.user_id = ", Id(user_id))
        .push(&scope.same_organization(&[("wm", "c")]))
        .push_bind(" WHERE c.workspace_id = ", Id(workspace_id))
        .push_bind(" AND c.kind = ", ContainerKind::Trip.as_str())
        .push(" AND c.is_template = false")
        .push(" AND (cm.user_id IS NOT NULL OR im.user_id IS NOT NULL OR (c.visibility = ")
        .bind(ContainerVisibility::Open.as_str())
        .push_bind(" AND wm.role IN (", WorkspaceRole::Admin.as_str())
        .push_bind(", ", WorkspaceRole::Member.as_str())
        .push("))) ORDER BY c.id ASC");
    sql
}

async fn list_readable_trips(
    scope: &mut Scope<'_>,
    workspace_id: &str,
    user_id: &str,
) -> Result<Vec<ReadableTripRow>, StoreError> {
    let sql = readable_trips_sql(scope, workspace_id, user_id);
    let mut out = Vec::new();
    for row in scope.fetch_all(sql).await? {
        out.push(ReadableTripRow {
            id: row.id(0)?,
            title: row.text(1)?,
            icon: row.text(2)?,
            start_date: row.opt_text(3)?,
            end_date: row.opt_text(4)?,
        });
    }
    Ok(out)
}

/// The checklist items of the notes of each of `trip_ids`, and its note of `today`.
#[derive(Debug, Default)]
struct NoteTasks {
    total: u32,
    done: u32,
    today: Option<TodayTripNote>,
}

/// Builds the query loading top-level trip note checklist counts for `trip_ids`.
pub(crate) fn note_tasks_sql(scope: &Scope<'_>, trip_ids: &[&str]) -> Result<Sql, StoreError> {
    let mut sql = scope.sql(
        "SELECT container_id, id, title, fields ->> 'tripSectionKind', fields ->> 'dayDate', \
         body_tasks_total, body_tasks_done, fields -> 'order' FROM blocks WHERE org_id = ",
    );
    sql.bind(scope.org()?)
        .push(" AND type = 'page' AND parent_id IS NULL AND container_id IN (")
        .bind_list(trip_ids.iter().copied().map(Id))
        .push(") ORDER BY container_id ASC, id ASC");
    Ok(sql)
}

async fn load_note_tasks(
    scope: &mut Scope<'_>,
    trip_ids: &[&str],
    today_str: &str,
) -> Result<BTreeMap<String, NoteTasks>, StoreError> {
    let sql = note_tasks_sql(scope, trip_ids)?;
    let mut map: BTreeMap<String, NoteTasks> = BTreeMap::new();
    let mut days = DayPlaces::default();
    for row in scope.fetch_all(sql).await? {
        let total = u32::try_from(row.int(5)?).unwrap_or(0);
        let done = u32::try_from(row.int(6)?).unwrap_or(0);
        let entry = map.entry(row.id(0)?).or_default();
        entry.total = entry.total.saturating_add(total);
        entry.done = entry.done.saturating_add(done);
        let is_day = row.opt_text(3)?.as_deref() == Some("day");
        if is_day {
            days.add_row(&row, [0, 1, 7])?;
        }
        if is_day && row.opt_text(4)?.as_deref() == Some(today_str) && entry.today.is_none() {
            entry.today = Some(TodayTripNote {
                note_id: row.id(1)?,
                title: row.text(2)?,
                place: 0,
                tasks_total: total,
                tasks_done: done,
            });
        }
    }
    let places = days.places();
    for note in map.values_mut().filter_map(|tasks| tasks.today.as_mut()) {
        note.place = places.get(&note.note_id).copied().unwrap_or_default();
    }
    Ok(map)
}

fn assemble_today_trips(
    visible: &[ReadableTripRow],
    workspace: &TodayWorkspaceMeta,
    today_str: &str,
    upcoming_until: &str,
    mut tasks: BTreeMap<String, NoteTasks>,
) -> (Vec<TodayTripItem>, bool) {
    let mut items = Vec::new();
    for trip in visible {
        let notes = tasks.remove(&trip.id).unwrap_or_default();
        let in_window = match (trip.start_date.as_deref(), trip.end_date.as_deref()) {
            (Some(start), Some(end)) => start <= upcoming_until && end >= today_str,
            (Some(start), None) => start <= upcoming_until && start >= today_str,
            (None, Some(end)) => end >= today_str,
            (None, None) => notes.today.is_some(),
        };
        if !in_window {
            continue;
        }
        let days_until_start = trip
            .start_date
            .as_deref()
            .and_then(|s| days_between(today_str, s))
            .and_then(|d| i32::try_from(d).ok())
            .unwrap_or(0);
        items.push(TodayTripItem {
            container_id: trip.id.clone(),
            trip_title: trip.title.clone(),
            trip_icon: trip.icon.clone(),
            start_date: trip.start_date.clone().unwrap_or_default(),
            end_date: trip.end_date.clone().unwrap_or_default(),
            days_until_start,
            today_note: notes.today,
            tasks_total: notes.total,
            tasks_done: notes.done,
            workspace: workspace.clone(),
        });
    }
    items.sort_by(|a, b| {
        a.days_until_start
            .cmp(&b.days_until_start)
            .then_with(|| a.container_id.cmp(&b.container_id))
    });
    let has_more = items.len() > TODAY_SECTION_LIMIT;
    items.truncate(TODAY_SECTION_LIMIT);
    (items, has_more)
}
