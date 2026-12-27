//! Storage for personal `.ics` calendar subscription tokens (`calendar_feed_tokens`)
//! and organization-scoped calendar feed item queries.
//!
//! Plaintext tokens are never persisted or accepted by this module beyond their
//! lower-case hex SHA-256 digest (`token_hash`). Diary containers (`ContainerKind::Diary`)
//! and diary entries (`BlockType::Entry`) are never queried by any function in this
//! module.

use fvoci_model::{
    BlockType, ContainerKind, ContainerVisibility, OrgKind, Recurrence, WorkspaceRole,
};

mod rows;
mod tokens;

use rows::{card_from_row, exam_from_row, meeting_from_row, review_from_row};
pub(crate) use tokens::revoke_of_user;
pub use tokens::{
    CalendarFeedIssuance, CalendarFeedTokenRecord, LiveCalendarFeedToken, NewCalendarFeedToken,
};

use crate::Store;
use crate::containers::inherited_members_source;
use crate::db::{Id, Param, Scope, Sql, SqlFragment, Time};
use crate::error::StoreError;

/// Date and timestamp bounds used when querying calendar feed items in one workspace.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CalendarFeedWindow<'a> {
    /// Lower-bound calendar date (`YYYY-MM-DD`, inclusive).
    pub min_date: &'a str,
    /// Upper-bound calendar date (`YYYY-MM-DD`, inclusive).
    pub max_date: &'a str,
    /// Anchor "today" calendar date (`YYYY-MM-DD`) used to prioritize upcoming items.
    pub today_date: &'a str,
    /// Lower-bound epoch milliseconds for timestamped meetings (inclusive).
    pub min_millis: i64,
    /// Upper-bound epoch milliseconds for timestamped meetings (inclusive).
    pub max_millis: i64,
    /// Anchor "now" epoch milliseconds used to prioritize upcoming meetings.
    pub now_millis: i64,
    /// Maximum rows fetched per category within one workspace.
    pub limit: i64,
}

/// An incomplete card with a due point assigned to the feed owner on a readable board.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CalendarFeedCard {
    /// Card block identifier.
    pub card_id: String,
    /// Optional per-board sequential card number.
    pub card_number: Option<u32>,
    /// Card title.
    pub title: String,
    /// Board container identifier.
    pub board_id: String,
    /// Board title.
    pub board_title: String,
    /// Indexed `YYYY-MM-DD` due date.
    pub due_date: String,
    /// Exact due timestamp in milliseconds, if the due property stores a timestamp.
    pub due_at_millis: Option<i64>,
    /// Start and end timestamps in milliseconds of what the card is due for: a timed span
    /// (`{"from": start, "to": end}`, due at its end), or the slot it was booked for
    /// (due at its start).
    pub due_span_millis: Option<(i64, i64)>,
    /// The first `YYYY-MM-DD` date of a due range of dates, whose last is `due_date`;
    /// `None` for a card due on one date or at a time.
    pub due_first_date: Option<String>,
    /// Optional recurrence rule configured on the card (for RFC 5545 `RRULE` export).
    pub recurrence: Option<Recurrence>,
    /// Where the whole day it is due on ends, which its event names.
    pub deadline_tz_mode: fvoci_model::scheduling::deadline::DeadlineTzMode,
    /// Last modification timestamp in milliseconds.
    pub updated_at: i64,
}

/// A study meeting on a readable course.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CalendarFeedMeeting {
    /// Study meeting identifier.
    pub meeting_id: String,
    /// Course container identifier.
    pub course_id: String,
    /// Course title.
    pub course_title: String,
    /// Meeting title.
    pub title: String,
    /// Meeting start timestamp in milliseconds.
    pub starts_at: i64,
    /// Meeting location text (may be empty).
    pub location: String,
    /// Meeting notes text (may be empty).
    pub notes: String,
    /// Last modification timestamp in milliseconds.
    pub updated_at: i64,
}

/// A dated exam on a readable course (never includes individual exam scores).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CalendarFeedExam {
    /// Exam identifier.
    pub exam_id: String,
    /// Course container identifier.
    pub course_id: String,
    /// Course title.
    pub course_title: String,
    /// Exam title.
    pub title: String,
    /// Calendar date (`YYYY-MM-DD`).
    pub exam_date: String,
    /// Exam description text (may be empty).
    pub description: String,
    /// Last modification timestamp in milliseconds.
    pub updated_at: i64,
    /// The time zone its day ends in as a deadline.
    pub deadline_tz_mode: fvoci_model::scheduling::deadline::DeadlineTzMode,
}

/// A pending personal spaced-repetition review on an enrolled course unit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CalendarFeedReview {
    /// Review identifier.
    pub review_id: String,
    /// Unit block identifier.
    pub unit_id: String,
    /// Course container identifier.
    pub course_id: String,
    /// Course title.
    pub course_title: String,
    /// Unit title.
    pub unit_title: String,
    /// Scheduled review date (`YYYY-MM-DD`).
    pub scheduled_date: String,
    /// Configured spaced-repetition interval in days.
    pub interval_days: u32,
    /// Last modification timestamp in milliseconds.
    pub updated_at: i64,
}

/// Calendar feed items collected from a single workspace inside an organization.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorkspaceCalendarFeedItems {
    /// Assigned incomplete cards with due dates on readable boards.
    pub cards: Vec<CalendarFeedCard>,
    /// Study meetings on readable courses.
    pub meetings: Vec<CalendarFeedMeeting>,
    /// Dated exams on readable courses.
    pub exams: Vec<CalendarFeedExam>,
    /// Pending personal unit reviews on enrolled courses.
    pub reviews: Vec<CalendarFeedReview>,
}

impl Store {
    /// Reads calendar feed items (`due_point` cards, course meetings, course exams, and
    /// personal `unit_reviews`) that `user_id` has read permission for inside
    /// `workspace_id`, evaluated on an organization-scoped handle.
    ///
    /// Never queries `ContainerKind::Diary` or `BlockType::Entry`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`] if the handle names no organization, and
    /// [`StoreError::Database`] if any query fails.
    pub async fn workspace_calendar_feed_items(
        &self,
        workspace_id: &str,
        user_id: &str,
        window: &CalendarFeedWindow<'_>,
    ) -> Result<WorkspaceCalendarFeedItems, StoreError> {
        let of = (workspace_id, user_id);
        self.feed_items(of, window, CardsHeld::DueIn).await
    }

    /// As [`Store::workspace_calendar_feed_items`], with every card whose due range has a
    /// day in the window: one that is under way in it too, due after its end.
    ///
    /// # Errors
    ///
    /// As [`Store::workspace_calendar_feed_items`].
    pub async fn workspace_agenda_items(
        &self,
        workspace_id: &str,
        user_id: &str,
        window: &CalendarFeedWindow<'_>,
    ) -> Result<WorkspaceCalendarFeedItems, StoreError> {
        let of = (workspace_id, user_id);
        self.feed_items(of, window, CardsHeld::UnderWayIn).await
    }

    async fn feed_items(
        &self,
        (workspace_id, user_id): (&str, &str),
        window: &CalendarFeedWindow<'_>,
        held: CardsHeld,
    ) -> Result<WorkspaceCalendarFeedItems, StoreError> {
        self.with_conn(async |scope| {
            Ok(WorkspaceCalendarFeedItems {
                cards: query_cards(scope, (workspace_id, user_id), window, held).await?,
                meetings: query_meetings(scope, workspace_id, user_id, window).await?,
                exams: query_exams(scope, workspace_id, user_id, window).await?,
                reviews: query_reviews(scope, workspace_id, user_id, window).await?,
            })
        })
        .await
    }
}

/// Which cards a window holds.
#[derive(Debug, Clone, Copy)]
enum CardsHeld {
    /// Those due in it.
    DueIn,
    /// Those due in it or after it whose range began by its end.
    UnderWayIn,
}

async fn query_cards(
    scope: &mut Scope<'_>,
    (workspace_id, user_id): (&str, &str),
    window: &CalendarFeedWindow<'_>,
    held: CardsHeld,
) -> Result<Vec<CalendarFeedCard>, StoreError> {
    let org = scope.org()?;
    let inherited = inherited_members_source(scope);
    let mut sql = scope.sql(
        "SELECT b.id, b.number, b.title, b.fields, c.id, c.title, \
         b.due_date, b.due_at, b.updated_at, c.card_properties, c.due_date_property_id, \
         (SELECT bs.slot_end FROM booking_slots AS bs WHERE bs.org_id = b.org_id \
           AND bs.card_id = b.id AND bs.slot_start = b.due_at AND bs.status = 'booked' \
           ORDER BY bs.slot_end LIMIT 1) \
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
        .push(" AND b.is_done = false AND b.due_date IS NOT NULL AND ")
        .push(&scope.json_is_not_true("b.fields", fvoci_model::TEMPLATE_FIELD))
        .push_bind(" AND b.due_date >= ", window.min_date)
        .push_bind(" AND (b.due_date <= ", window.max_date);
    if let CardsHeld::UnderWayIn = held {
        push_or_begun_by_the_end(&mut sql, window);
    }
    sql.push_bind(") AND w.org_id = ", org.clone())
        .push_bind(" AND o.kind = ", OrgKind::Shared.as_str())
        .push_bind(" AND o.is_system = ", false)
        .push_bind(" AND w.is_system = ", false)
        .push(" AND w.deleted_at IS NULL AND o.deleted_at IS NULL")
        .push(&scope.same_organization(&[("ca", "b"), ("b", "c"), ("c", "w"), ("wm", "w")]));
    push_container_read_filter(&mut sql, scope, org, &inherited);
    let (now, today) = (window.now_millis, window.today_date);
    let push_upcoming = |sql: &mut Sql| {
        sql.push("CASE WHEN (b.due_at IS NOT NULL AND b.due_at >= ")
            .bind(Time(now))
            .push_bind(") OR (b.due_at IS NULL AND b.due_date >= ", today)
            .push(") THEN ");
    };
    sql.push(" ORDER BY ");
    push_upcoming(&mut sql);
    sql.push("0 ELSE 1 END ASC, ");
    push_upcoming(&mut sql);
    sql.push("b.due_date END ASC, ");
    push_upcoming(&mut sql);
    sql.push("CASE WHEN b.due_at IS NULL THEN 0 ELSE 1 END END ASC, ")
        .push_bind("CASE WHEN b.due_at IS NOT NULL AND b.due_at >= ", Time(now))
        .push(
            " THEN b.due_at END ASC, b.due_date DESC, \
             CASE WHEN b.due_at IS NULL THEN 0 ELSE 1 END ASC, b.due_at DESC, b.id ASC LIMIT ",
        )
        .bind(window.limit);

    let rows = scope.fetch_all(sql).await?;
    rows.iter()
        .filter_map(|row| card_from_row(row).transpose())
        .collect()
}

/// Appends, for the cards due later, that the due range of the card `b` began by the end
/// of the window: the `from` of its value of the property its board `c` takes for the due
/// date ([`fvoci_model::due_date_property_of`]), a day or a time. No column holds it.
fn push_or_begun_by_the_end(sql: &mut Sql, window: &CalendarFeedWindow<'_>) {
    sql.push(" OR (SELECT CASE jsonb_typeof(due.value -> 'from') WHEN 'string' THEN ")
        .push_bind("due.value ->> 'from' <= ", window.max_date)
        .push(" WHEN 'number' THEN (due.value -> 'from')::numeric <= ")
        .bind(window.max_millis)
        .push(" ELSE false END FROM (SELECT b.fields -> '")
        .push(fvoci_model::CARD_VALUES_FIELD)
        .push(
            "' -> (SELECT p.value ->> 'id' \
             FROM jsonb_array_elements(c.card_properties) WITH ORDINALITY AS p(value, place) \
             WHERE p.value ->> 'type' = 'date' \
             ORDER BY p.value ->> 'id' = c.due_date_property_id DESC NULLS LAST, p.place \
             LIMIT 1) AS value) AS due)",
        );
}

async fn query_meetings(
    scope: &mut Scope<'_>,
    workspace_id: &str,
    user_id: &str,
    window: &CalendarFeedWindow<'_>,
) -> Result<Vec<CalendarFeedMeeting>, StoreError> {
    let org = scope.org()?;
    let inherited = inherited_members_source(scope);
    let mut sql = scope.sql(
        "SELECT m.id, m.container_id, c.title, m.title, m.starts_at, \
         m.location, m.notes, m.updated_at \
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
        .push_bind(" AND m.starts_at >= ", Time(window.min_millis))
        .push_bind(" AND m.starts_at <= ", Time(window.max_millis))
        .push_bind(" AND w.org_id = ", org.clone())
        .push_bind(" AND o.kind = ", OrgKind::Shared.as_str())
        .push_bind(" AND o.is_system = ", false)
        .push_bind(" AND w.is_system = ", false)
        .push(" AND w.deleted_at IS NULL")
        .push(" AND o.deleted_at IS NULL")
        .push(&scope.same_organization(&[("m", "c"), ("c", "w"), ("wm", "w")]));
    push_container_read_filter(&mut sql, scope, org, &inherited);
    sql.push_bind(
        " ORDER BY CASE WHEN m.starts_at >= ",
        Time(window.now_millis),
    )
    .push(" THEN 0 ELSE 1 END ASC, CASE WHEN m.starts_at >= ")
    .bind(Time(window.now_millis))
    .push(" THEN m.starts_at END ASC, m.starts_at DESC, m.id ASC LIMIT ")
    .bind(window.limit);

    let rows = scope.fetch_all(sql).await?;
    rows.iter().map(meeting_from_row).collect()
}

async fn query_exams(
    scope: &mut Scope<'_>,
    workspace_id: &str,
    user_id: &str,
    window: &CalendarFeedWindow<'_>,
) -> Result<Vec<CalendarFeedExam>, StoreError> {
    let org = scope.org()?;
    let inherited = inherited_members_source(scope);
    let mut sql = scope.sql(
        "SELECT e.id, e.container_id, c.title, e.title, e.exam_date, \
         e.description, e.updated_at, e.deadline_tz_mode \
         FROM course_exams AS e \
         JOIN containers AS c ON c.id = e.container_id \
         JOIN workspaces AS w ON w.id = c.workspace_id \
         JOIN organizations AS o ON o.id = w.org_id \
         JOIN workspace_members AS wm \
           ON wm.workspace_id = w.id AND wm.user_id = ",
    );
    sql.bind(Id(user_id))
        .push_bind(" WHERE e.org_id = ", org.clone())
        .push_bind(" AND c.workspace_id = ", Id(workspace_id))
        .push_bind(" AND c.kind = ", ContainerKind::Course.as_str())
        .push(" AND c.is_template = false")
        .push(" AND e.exam_date IS NOT NULL")
        .push_bind(" AND e.exam_date >= ", window.min_date)
        .push_bind(" AND e.exam_date <= ", window.max_date)
        .push_bind(" AND w.org_id = ", org.clone())
        .push_bind(" AND o.kind = ", OrgKind::Shared.as_str())
        .push_bind(" AND o.is_system = ", false)
        .push_bind(" AND w.is_system = ", false)
        .push(" AND w.deleted_at IS NULL")
        .push(" AND o.deleted_at IS NULL")
        .push(&scope.same_organization(&[("e", "c"), ("c", "w"), ("wm", "w")]));
    push_container_read_filter(&mut sql, scope, org, &inherited);
    sql.push_bind(" ORDER BY CASE WHEN e.exam_date >= ", window.today_date)
        .push(" THEN 0 ELSE 1 END ASC, CASE WHEN e.exam_date >= ")
        .bind(window.today_date)
        .push(" THEN e.exam_date END ASC, e.exam_date DESC, e.id ASC LIMIT ")
        .bind(window.limit);

    let rows = scope.fetch_all(sql).await?;
    rows.iter().map(exam_from_row).collect()
}

async fn query_reviews(
    scope: &mut Scope<'_>,
    workspace_id: &str,
    user_id: &str,
    window: &CalendarFeedWindow<'_>,
) -> Result<Vec<CalendarFeedReview>, StoreError> {
    let org = scope.org()?;
    let inherited = inherited_members_source(scope);
    let mut sql = scope.sql(
        "SELECT ur.id, ur.unit_id, ur.container_id, c.title, b.title, \
         ur.scheduled_date, CAST(ur.interval_days AS BIGINT), ur.updated_at \
         FROM unit_reviews AS ur \
         JOIN blocks AS b ON b.id = ur.unit_id \
         JOIN containers AS c ON c.id = b.container_id \
         JOIN workspaces AS w ON w.id = c.workspace_id \
         JOIN organizations AS o ON o.id = w.org_id \
         JOIN workspace_members AS wm \
           ON wm.workspace_id = w.id AND wm.user_id = ur.user_id \
         WHERE ur.user_id = ",
    );
    sql.bind(Id(user_id))
        .push_bind(" AND ur.org_id = ", org.clone())
        .push(" AND ur.completed_at IS NULL")
        .push_bind(" AND ur.scheduled_date >= ", window.min_date)
        .push_bind(" AND ur.scheduled_date <= ", window.max_date)
        .push(" AND b.container_id = ur.container_id")
        .push_bind(" AND b.type = ", BlockType::Unit.as_str())
        .push_bind(" AND c.workspace_id = ", Id(workspace_id))
        .push_bind(" AND c.kind = ", ContainerKind::Course.as_str())
        .push(" AND c.is_template = false")
        .push_bind(" AND w.org_id = ", org.clone())
        .push_bind(" AND o.kind = ", OrgKind::Shared.as_str())
        .push_bind(" AND o.is_system = ", false)
        .push_bind(" AND w.is_system = ", false)
        .push(" AND w.deleted_at IS NULL")
        .push(" AND o.deleted_at IS NULL")
        .push(&scope.same_organization(&[("ur", "b"), ("b", "c"), ("c", "w"), ("wm", "w")]));
    push_enrolled_course_filter(&mut sql, scope, org, &inherited);
    sql.push_bind(
        " ORDER BY CASE WHEN ur.scheduled_date >= ",
        window.today_date,
    )
    .push(" THEN 0 ELSE 1 END ASC, CASE WHEN ur.scheduled_date >= ")
    .bind(window.today_date)
    .push(" THEN ur.scheduled_date END ASC, ur.scheduled_date DESC, ur.id ASC LIMIT ")
    .bind(window.limit);

    let rows = scope.fetch_all(sql).await?;
    rows.iter().map(review_from_row).collect()
}

/// Restricts container rows `c` to those the workspace member `wm` holds read permission
/// (`ContainerPermission::View`) on: open non-template containers for non-guests, explicit
/// `container_members`, or team-inherited membership for non-guests.
fn push_container_read_filter(
    sql: &mut Sql,
    scope: &Scope<'_>,
    org: Param,
    inherited: &SqlFragment,
) {
    sql.push(" AND ((wm.role <> ")
        .bind(WorkspaceRole::Guest.as_str())
        .push_bind(" AND c.visibility = ", ContainerVisibility::Open.as_str())
        .push(
            ") OR EXISTS (SELECT 1 FROM container_members AS cm \
             WHERE cm.container_id = c.id AND cm.user_id = wm.user_id",
        )
        .push(&scope.same_organization(&[("cm", "c")]))
        .push(") OR (wm.role <> ")
        .bind(WorkspaceRole::Guest.as_str())
        .push(" AND EXISTS (SELECT 1 FROM ")
        .push(inherited)
        .push(" AS im WHERE im.container_id = c.id AND im.user_id = wm.user_id")
        .push_bind(" AND im.org_id = ", org)
        .push(&scope.same_organization(&[("im", "c")]))
        .push(")))");
}

/// Restricts course rows `c` to those where the workspace member `wm` holds active course
/// enrollment (direct `container_members` or non-guest team membership).
fn push_enrolled_course_filter(
    sql: &mut Sql,
    scope: &Scope<'_>,
    org: Param,
    inherited: &SqlFragment,
) {
    sql.push(
        " AND (EXISTS (SELECT 1 FROM container_members AS cm \
         WHERE cm.container_id = c.id AND cm.user_id = wm.user_id",
    )
    .push(&scope.same_organization(&[("cm", "c")]))
    .push(") OR (wm.role <> ")
    .bind(WorkspaceRole::Guest.as_str())
    .push(" AND EXISTS (SELECT 1 FROM ")
    .push(inherited)
    .push(" AS im WHERE im.container_id = c.id AND im.user_id = wm.user_id")
    .push_bind(" AND im.org_id = ", org)
    .push(&scope.same_organization(&[("im", "c")]))
    .push(")))");
}
