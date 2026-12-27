//! Workspace `'Today'` queries consolidated onto a single shared [`Scope`].

use fvoci_model::goal::TodayGoalCheckin;
use fvoci_model::{
    BlockType, ContainerKind, ContainerKinds, OrgKind, TEMPLATE_FIELD, TODAY_SECTION_LIMIT,
    TodayCardItem, TodayMeetingItem, TodayReviewEntry, TodayUnitEntry, TodayWorkspaceMeta,
    WorkspaceRole, WorkspaceToday,
};

use super::rows::today_card_from_row;
use super::{TodayWindow, push_board_read_filter};
use crate::Store;
use crate::containers::inherited_members_source;
use crate::db::{Id, Scope, Sql, Time};
use crate::error::StoreError;

/// Loads workspace & organization metadata for `workspace_id` within `scope`'s org.
pub(super) async fn workspace_meta_in(
    scope: &mut Scope<'_>,
    workspace_id: &str,
) -> Result<TodayWorkspaceMeta, StoreError> {
    let org = scope.org()?;
    let mut sql = scope.sql(
        "SELECT w.name, o.id, o.name, o.kind \
         FROM workspaces AS w \
         JOIN organizations AS o ON o.id = w.org_id \
         WHERE w.id = ",
    );
    sql.bind(Id(workspace_id))
        .push_bind(" AND w.org_id = ", org)
        .push(" AND w.deleted_at IS NULL AND o.deleted_at IS NULL");
    let row = scope
        .fetch_optional(sql)
        .await?
        .ok_or_else(|| StoreError::not_found("workspace"))?;
    let kind = crate::directory::org_kind(&row, 3)?;
    let is_personal = kind == OrgKind::Personal;
    Ok(TodayWorkspaceMeta {
        workspace_id: workspace_id.to_owned(),
        workspace_name: if is_personal {
            String::new()
        } else {
            row.text(0)?
        },
        org_id: row.id(1)?,
        org_name: if is_personal {
            String::new()
        } else {
            row.text(2)?
        },
        is_personal,
    })
}

/// Runs due-goal check-ins and every workspace `'Today'` section on one shared `scope`.
pub(super) async fn workspace_today_with_goals_in<F>(
    scope: &mut Scope<'_>,
    workspace_id: &str,
    workspace: TodayWorkspaceMeta,
    user_id: &str,
    window: &TodayWindow<'_, F>,
    kinds: ContainerKinds,
) -> Result<(WorkspaceToday, Vec<TodayGoalCheckin>, bool), StoreError>
where
    F: Fn(i64) -> Option<String>,
{
    let (goals, has_more_goals) = crate::goals::due_goal_checkins_in(
        scope,
        workspace_id,
        &workspace,
        user_id,
        window.now_millis,
    )
    .await?;
    let today = workspace_today_in(scope, workspace_id, workspace, user_id, window, kinds).await?;
    Ok((today, goals, has_more_goals))
}

/// Computes every `'Today'` section for `user_id` inside `workspace_id` on one `scope`.
pub(super) async fn workspace_today_in<F>(
    scope: &mut Scope<'_>,
    workspace_id: &str,
    workspace: TodayWorkspaceMeta,
    user_id: &str,
    window: &TodayWindow<'_, F>,
    kinds: ContainerKinds,
) -> Result<WorkspaceToday, StoreError>
where
    F: Fn(i64) -> Option<String>,
{
    let today_str = window.today.to_string();
    let (cards, has_more_cards) =
        workspace_today_cards_in(scope, workspace_id, &workspace, user_id, &today_str, window)
            .await?;

    let learning = crate::course_schedules::workspace_learning_today_in(
        scope,
        workspace_id,
        user_id,
        window.today,
    )
    .await?;
    let mut all_units =
        Vec::with_capacity(learning.today_units.len() + learning.overdue_units.len());
    all_units.extend(learning.overdue_units);
    all_units.extend(learning.today_units);
    let has_more_units = all_units.len() > TODAY_SECTION_LIMIT;
    all_units.truncate(TODAY_SECTION_LIMIT);
    let units = all_units
        .into_iter()
        .map(|unit| TodayUnitEntry {
            unit,
            workspace: workspace.clone(),
        })
        .collect();

    let mut all_reviews =
        crate::unit_reviews::workspace_today_reviews_in(scope, workspace_id, user_id, &today_str)
            .await?;
    let has_more_reviews = all_reviews.len() > TODAY_SECTION_LIMIT;
    all_reviews.truncate(TODAY_SECTION_LIMIT);
    let reviews = all_reviews
        .into_iter()
        .map(|review| TodayReviewEntry {
            review,
            workspace: workspace.clone(),
        })
        .collect();

    let (meetings, has_more_meetings) = workspace_today_meetings_in(
        scope,
        workspace_id,
        &workspace,
        user_id,
        window.now_millis,
        window.meetings_until_millis,
    )
    .await?;

    let trip_today = if kinds.holds(ContainerKind::Trip) {
        crate::trips::workspace_today_trips_in(scope, workspace_id, &workspace, user_id, &today_str)
            .await?
    } else {
        crate::trips::empty_today_trips()
    };

    Ok(WorkspaceToday {
        today: today_str,
        workspace,
        cards,
        has_more_cards,
        units,
        has_more_units,
        reviews,
        has_more_reviews,
        meetings,
        has_more_meetings,
        trips: trip_today.trips,
        has_more_trips: trip_today.has_more_trips,
    })
}

/// The query for the incomplete cards with a due date given to `user_id` on the boards of
/// `workspace_id` they read, as [`today_card_from_row`] reads them, up to its order (literal
/// `is_template = false` and `is_done = false` so PostgreSQL generic prepared plans prove
/// partial index predicates).
fn assigned_cards_sql(
    scope: &Scope<'_>,
    workspace_id: &str,
    user_id: &str,
) -> Result<Sql, StoreError> {
    let org = scope.org()?;
    let inherited = inherited_members_source(scope);
    let mut sql = scope.sql(
        "SELECT b.id, b.number, b.title, b.fields, c.id, c.title, c.icon, \
         b.due_date, b.due_at, b.updated_at, c.card_properties, c.due_date_property_id \
         FROM card_assignees AS ca \
         JOIN blocks AS b ON b.id = ca.card_id AND b.container_id = ca.container_id \
         JOIN containers AS c ON c.id = ca.container_id \
         JOIN workspaces AS w ON w.id = c.workspace_id \
         JOIN organizations AS o ON o.id = w.org_id \
         JOIN workspace_members AS wm \
           ON wm.workspace_id = w.id AND wm.user_id = ca.user_id \
         WHERE ca.org_id = ",
    );
    sql.bind(org.clone())
        .push_bind(" AND ca.user_id = ", Id(user_id))
        .push_bind(" AND c.workspace_id = ", Id(workspace_id))
        .push_bind(" AND c.kind = ", ContainerKind::Board.as_str())
        .push(" AND c.is_template = false")
        .push_bind(" AND b.type = ", BlockType::Card.as_str())
        .push(" AND b.is_done = false")
        .push(" AND b.due_date IS NOT NULL")
        .push_bind(" AND w.org_id = ", org.clone())
        .push(" AND w.deleted_at IS NULL")
        .push(" AND o.deleted_at IS NULL")
        .push(&scope.same_organization(&[("ca", "b"), ("b", "c"), ("c", "w"), ("wm", "w")]));
    push_board_read_filter(&mut sql, scope, Some(org), &inherited);
    Ok(sql)
}

/// Builds the workspace `'Today'` due-cards query.
pub(crate) fn workspace_today_cards_sql(
    scope: &Scope<'_>,
    workspace_id: &str,
    user_id: &str,
    sql_max_due_date: &str,
) -> Result<Sql, StoreError> {
    let fetch_limit = i64::try_from(TODAY_SECTION_LIMIT + 32).unwrap_or(132);
    let mut sql = assigned_cards_sql(scope, workspace_id, user_id)?;
    sql.push_bind(" AND b.due_date <= ", sql_max_due_date)
        .push_bind(
            " ORDER BY b.due_date ASC, b.created_at ASC, b.id ASC LIMIT ",
            fetch_limit,
        );
    Ok(sql)
}

impl Store {
    /// The incomplete cards given to `user_id` on the boards of `workspace_id` they read
    /// that are overdue or due by the end of the day `last_day` (`YYYY-MM-DD`), which ends
    /// for them at `ends_at`: the first to be due first, at most `limit`, on their days as
    /// `day_of_millis` tells them, `today` being theirs.
    ///
    /// The statement alone chooses and orders them, so that one more than is wanted tells
    /// whether there are more: a card due at a time is due then, one due on a day at the
    /// end of it, as many whole days before `ends_at` as it is before `last_day`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`] if the handle names no organization, and
    /// [`StoreError::Database`] if the query fails.
    pub async fn workspace_cards_due_by<F>(
        &self,
        (workspace_id, user_id): (&str, &str),
        (today, last_day, ends_at): (&str, &str, i64),
        day_of_millis: F,
        limit: i64,
    ) -> Result<Vec<TodayCardItem>, StoreError>
    where
        F: Fn(i64) -> Option<String>,
    {
        self.with_conn(async |scope| {
            let mut sql = assigned_cards_sql(scope, workspace_id, user_id)?;
            sql.push(" AND ")
                .push(&scope.json_is_not_true("b.fields", TEMPLATE_FIELD))
                .push_bind(
                    " AND CASE WHEN b.due_at IS NULL THEN b.due_date <= ",
                    last_day,
                )
                .push_bind(" ELSE b.due_at < ", Time(ends_at))
                .push_bind(" END ORDER BY COALESCE(b.due_at, ", Time(ends_at))
                .push_bind(" - (", last_day)
                .push("::date - b.due_date::date) * interval '24 hours') ASC, b.id ASC LIMIT ")
                .bind(limit);
            let unnamed = TodayWorkspaceMeta::default();
            let rows = scope.fetch_all(sql).await?;
            let mut cards = Vec::with_capacity(rows.len());
            for row in &rows {
                cards.extend(today_card_from_row(
                    row,
                    &unnamed,
                    today,
                    last_day,
                    &day_of_millis,
                )?);
            }
            Ok(cards)
        })
        .await
    }
}

async fn workspace_today_cards_in<F>(
    scope: &mut Scope<'_>,
    workspace_id: &str,
    workspace: &TodayWorkspaceMeta,
    user_id: &str,
    today_str: &str,
    window: &TodayWindow<'_, F>,
) -> Result<(Vec<TodayCardItem>, bool), StoreError>
where
    F: Fn(i64) -> Option<String>,
{
    let sql = workspace_today_cards_sql(scope, workspace_id, user_id, window.sql_max_due_date)?;

    let mut matched = Vec::new();
    for row in scope.fetch_all(sql).await? {
        if let Some(item) = today_card_from_row(
            &row,
            workspace,
            today_str,
            window.soon_date,
            &window.day_of_millis,
        )? {
            matched.push(item);
        }
    }
    matched.sort_by(|a, b| {
        a.due_date
            .cmp(&b.due_date)
            .then_with(|| a.card_id.cmp(&b.card_id))
    });
    let has_more = matched.len() > TODAY_SECTION_LIMIT;
    matched.truncate(TODAY_SECTION_LIMIT);
    Ok((matched, has_more))
}

/// Builds the workspace `'Today'` upcoming study-meetings query.
pub(crate) fn workspace_today_meetings_sql(
    scope: &Scope<'_>,
    workspace_id: &str,
    user_id: &str,
    now_millis: i64,
    until_millis: i64,
) -> Result<Sql, StoreError> {
    let fetch_limit = i64::try_from(TODAY_SECTION_LIMIT + 1).unwrap_or(101);
    let org = scope.org()?;
    let inherited = inherited_members_source(scope);
    let mut sql = scope.sql(
        "SELECT m.id, m.container_id, c.title, m.title, m.starts_at, m.location \
         FROM course_meetings AS m \
         JOIN containers AS c ON c.id = m.container_id \
         JOIN workspaces AS w ON w.id = c.workspace_id \
         JOIN organizations AS o ON o.id = w.org_id \
         JOIN workspace_members AS wm \
           ON wm.workspace_id = w.id AND wm.user_id = ",
    );
    sql.bind(Id(user_id))
        .push_bind(" WHERE m.org_id = ", org.clone())
        .push_bind(" AND c.workspace_id = ", Id(workspace_id))
        .push_bind(" AND c.kind = ", ContainerKind::Course.as_str())
        .push(" AND c.is_template = false")
        .push_bind(" AND m.starts_at >= ", Time(now_millis))
        .push_bind(" AND m.starts_at <= ", Time(until_millis))
        .push_bind(" AND w.org_id = ", org.clone())
        .push(" AND w.deleted_at IS NULL")
        .push(" AND o.deleted_at IS NULL")
        .push(&scope.same_organization(&[("m", "c"), ("c", "w"), ("wm", "w")]))
        .push(
            " AND (EXISTS (SELECT 1 FROM container_members AS cm \
             WHERE cm.container_id = c.id AND cm.user_id = wm.user_id",
        )
        .push(&scope.same_organization(&[("cm", "c")]))
        .push(") OR (wm.role <> ")
        .bind(WorkspaceRole::Guest.as_str())
        .push(" AND EXISTS (SELECT 1 FROM ")
        .push(&inherited)
        .push(" AS im WHERE im.container_id = c.id AND im.user_id = wm.user_id")
        .push_bind(" AND im.org_id = ", org)
        .push(&scope.same_organization(&[("im", "c")]))
        .push("))) ORDER BY m.starts_at ASC, m.id ASC LIMIT ")
        .bind(fetch_limit);
    Ok(sql)
}

async fn workspace_today_meetings_in(
    scope: &mut Scope<'_>,
    workspace_id: &str,
    workspace: &TodayWorkspaceMeta,
    user_id: &str,
    now_millis: i64,
    until_millis: i64,
) -> Result<(Vec<TodayMeetingItem>, bool), StoreError> {
    let sql = workspace_today_meetings_sql(scope, workspace_id, user_id, now_millis, until_millis)?;

    let mut meetings = Vec::new();
    for row in scope.fetch_all(sql).await? {
        meetings.push(TodayMeetingItem {
            meeting_id: row.id(0)?,
            container_id: row.id(1)?,
            course_title: row.text(2)?,
            title: row.text(3)?,
            starts_at: row.time(4)?,
            ends_at: None,
            location: row.text(5)?,
            workspace: workspace.clone(),
        });
    }
    let has_more = meetings.len() > TODAY_SECTION_LIMIT;
    meetings.truncate(TODAY_SECTION_LIMIT);
    Ok((meetings, has_more))
}
