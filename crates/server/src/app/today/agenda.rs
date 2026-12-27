//! What is ahead of one person in a workspace, for the agent that acts for them: the cards
//! given to them by the day they are due ([`App::work_ahead`]), and what is dated in it
//! within a window of days ([`App::agenda_between`]).

use fvoci_model::{
    ContainerKind, DiaryDate, TimeZone, TodayWorkspaceMeta, WorkspaceToday, add_days, day_at,
    days_between,
};
use fvoci_store::{CalendarFeedCard, CalendarFeedWindow, TodayWindow, WorkspaceCalendarFeedItems};

use crate::app::unit_reviews::day_in;
use crate::app::{App, CourseEnrollment, Device};
use crate::auth::now_millis;
use crate::error::AppError;

const DAY_MILLIS: i64 = 24 * 60 * 60 * 1_000;

/// The most rows of each kind an agenda reads, those to come first.
const ROWS_PER_KIND: i64 = 300;

/// The most courses an agenda reads the schedules of.
const COURSES_READ: usize = 30;

/// Something dated of a workspace, from `date` to `end_date` (both `YYYY-MM-DD`, in the
/// reader's time zone), at a time where it has one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DatedItem {
    /// What it is: `card`, `meeting`, `exam`, `review` or `unit`.
    pub(crate) kind: &'static str,
    /// The card, the meeting, the exam, or the unit reviewed or studied.
    pub(crate) id: String,
    pub(crate) title: String,
    pub(crate) container_id: String,
    pub(crate) container_title: String,
    pub(crate) date: String,
    pub(crate) end_date: Option<String>,
    pub(crate) starts_at: Option<i64>,
    pub(crate) ends_at: Option<i64>,
}

impl DatedItem {
    /// Whether a day of it is one of `from` to `to`.
    fn meets(&self, (from, to): (&str, &str)) -> bool {
        self.date.as_str() <= to && self.end_date.as_deref().unwrap_or(&self.date) >= from
    }
}

/// The day (`YYYY-MM-DD`) it is at `millis` in `zone`, or in UTC where `zone` has none.
fn day_of(millis: i64, zone: &TimeZone) -> Option<String> {
    day_at(millis, zone).or_else(|| day_at(millis, &TimeZone::default()))
}

impl App {
    /// The incomplete cards given to `user_id` on the boards of `workspace_id` they read
    /// that are overdue or due within `days` days, the longest due first, as
    /// [`App::workspace_today`] finds those due by tomorrow.
    ///
    /// # Errors
    ///
    /// Returns the store's error if a query fails.
    pub(crate) async fn work_ahead(
        &self,
        workspace_id: &str,
        user_id: &str,
        days: i64,
    ) -> Result<WorkspaceToday, AppError> {
        let zone = self.user_time_zone(user_id, &Device::default()).await?;
        let now = now_millis();
        let today_text = day_in(now, &zone)?;
        let today: DiaryDate = today_text
            .parse()
            .map_err(|_| AppError::internal("computed today date is invalid"))?;
        let last = add_days(&today_text, days).unwrap_or(today_text);
        // A card due at a time is indexed by its day in UTC, a day off at most.
        let last_indexed = add_days(&last, 1).unwrap_or_else(|| last.clone());
        let window = TodayWindow {
            today,
            soon_date: &last,
            sql_max_due_date: &last_indexed,
            now_millis: now,
            meetings_until_millis: now,
            day_of_millis: |millis| day_of(millis, &zone),
        };
        let unnamed = TodayWorkspaceMeta::default();
        Ok(self
            .store()
            .workspace_today(
                workspace_id,
                unnamed,
                user_id,
                &window,
                self.allowed_kinds(),
            )
            .await?)
    }

    /// What is dated from the day `from` to the day `to` (`YYYY-MM-DD`, in `zone`) in
    /// `workspace_id`, of what `user_id` reads there: the incomplete cards given to them,
    /// the meetings and exams of courses and their own pending reviews, as their calendar
    /// feed has them (nothing of a person's own space), and the units of the courses they
    /// joined. In no order; and whether there was more than is read.
    ///
    /// # Errors
    ///
    /// Returns the store's error if a query fails.
    pub(crate) async fn agenda_between(
        &self,
        (workspace_id, user_id): (&str, &str),
        (from, to): (&str, &str),
        zone: &TimeZone,
    ) -> Result<(Vec<DatedItem>, bool), AppError> {
        let now = now_millis();
        let today = day_in(now, zone)?;
        let (Some(first), Some(last)) = (utc_millis(from), utc_millis(to)) else {
            return Ok((Vec::new(), false));
        };
        // A day wider on either side than what is asked for, which is in `zone`.
        let min_date = add_days(from, -1).unwrap_or_else(|| from.to_owned());
        let max_date = add_days(to, 1).unwrap_or_else(|| to.to_owned());
        let window = CalendarFeedWindow {
            min_date: &min_date,
            max_date: &max_date,
            today_date: &today,
            min_millis: first.saturating_sub(DAY_MILLIS),
            max_millis: last.saturating_add(2 * DAY_MILLIS),
            now_millis: now,
            limit: ROWS_PER_KIND,
        };
        let feed = self
            .store()
            .workspace_calendar_feed_items(workspace_id, user_id, &window)
            .await?;
        let full = usize::try_from(ROWS_PER_KIND).unwrap_or(usize::MAX);
        let mut more = [
            feed.cards.len(),
            feed.meetings.len(),
            feed.exams.len(),
            feed.reviews.len(),
        ]
        .into_iter()
        .any(|rows| rows >= full);
        let mut items = items_of_feed(feed, zone);
        more |= self
            .add_scheduled_units((workspace_id, user_id), &mut items)
            .await?;
        items.retain(|item| item.meets((from, to)));
        Ok((items, more))
    }

    /// Adds the units of the courses `user_id` joined that are planned for a day and not
    /// completed, of [`COURSES_READ`] courses; whether they joined more.
    async fn add_scheduled_units(
        &self,
        (workspace_id, user_id): (&str, &str),
        items: &mut Vec<DatedItem>,
    ) -> Result<bool, AppError> {
        let mut courses = self.joined_containers(user_id, workspace_id).await?;
        courses.retain(|container| container.kind == ContainerKind::Course);
        let more = courses.len() > COURSES_READ;
        for course in courses.into_iter().take(COURSES_READ) {
            let schedule = self
                .course_schedule_view(
                    &course.id,
                    user_id,
                    CourseEnrollment::Enrolled,
                    &Device::default(),
                )
                .await?;
            for unit in schedule.units {
                if let (false, Some(date)) = (unit.completed, unit.effective_date) {
                    items.push(DatedItem {
                        kind: "unit",
                        id: unit.unit_id,
                        title: unit.title,
                        container_id: course.id.clone(),
                        container_title: course.title.clone(),
                        date,
                        end_date: None,
                        starts_at: None,
                        ends_at: None,
                    });
                }
            }
        }
        Ok(more)
    }
}

/// The start of the day `date` (`YYYY-MM-DD`) in UTC, in milliseconds since the Unix epoch.
fn utc_millis(date: &str) -> Option<i64> {
    days_between("1970-01-01", date)?.checked_mul(DAY_MILLIS)
}

/// The items of a calendar feed, each on its day in `zone`.
fn items_of_feed(feed: WorkspaceCalendarFeedItems, zone: &TimeZone) -> Vec<DatedItem> {
    let mut items: Vec<DatedItem> = feed
        .cards
        .into_iter()
        .map(|card| item_of_card(card, zone))
        .collect();
    items.extend(feed.meetings.into_iter().filter_map(|meeting| {
        Some(DatedItem {
            kind: "meeting",
            id: meeting.meeting_id,
            title: meeting.title,
            container_id: meeting.course_id,
            container_title: meeting.course_title,
            date: day_of(meeting.starts_at, zone)?,
            end_date: None,
            starts_at: Some(meeting.starts_at),
            ends_at: None,
        })
    }));
    items.extend(feed.exams.into_iter().map(|exam| DatedItem {
        kind: "exam",
        id: exam.exam_id,
        title: exam.title,
        container_id: exam.course_id,
        container_title: exam.course_title,
        date: exam.exam_date,
        end_date: None,
        starts_at: None,
        ends_at: None,
    }));
    items.extend(feed.reviews.into_iter().map(|review| DatedItem {
        kind: "review",
        id: review.unit_id,
        title: review.unit_title,
        container_id: review.course_id,
        container_title: review.course_title,
        date: review.scheduled_date,
        end_date: None,
        starts_at: None,
        ends_at: None,
    }));
    items
}

/// A card over the days, or from and to the times, it is due for.
fn item_of_card(card: CalendarFeedCard, zone: &TimeZone) -> DatedItem {
    let (starts_at, ends_at) = match (card.due_span_millis, card.due_at_millis) {
        (Some((start, end)), _) => (Some(start), Some(end)),
        (None, at) => (at, None),
    };
    let last = ends_at
        .or(starts_at)
        .and_then(|millis| day_of(millis, zone))
        .unwrap_or(card.due_date);
    let first = starts_at
        .and_then(|millis| day_of(millis, zone))
        .or(card.due_first_date)
        .unwrap_or_else(|| last.clone());
    DatedItem {
        kind: "card",
        id: card.card_id,
        title: card.title,
        container_id: card.board_id,
        container_title: card.board_title,
        end_date: (first != last).then_some(last),
        date: first,
        starts_at,
        ends_at,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dated(date: &str, end_date: Option<&str>) -> DatedItem {
        DatedItem {
            kind: "card",
            id: String::new(),
            title: String::new(),
            container_id: String::new(),
            container_title: String::new(),
            date: date.to_owned(),
            end_date: end_date.map(str::to_owned),
            starts_at: None,
            ends_at: None,
        }
    }

    #[test]
    fn an_item_is_in_a_window_that_holds_a_day_of_it() {
        let window = ("2027-01-04", "2027-01-08");
        for (date, end, inside) in [
            ("2027-01-03", None, false),
            ("2027-01-04", None, true),
            ("2027-01-08", None, true),
            ("2027-01-09", None, false),
            ("2027-01-01", Some("2027-01-04"), true),
            ("2027-01-01", Some("2027-01-03"), false),
            ("2027-01-01", Some("2027-02-01"), true),
        ] {
            assert_eq!(dated(date, end).meets(window), inside, "{date} {end:?}");
        }
        assert_eq!(utc_millis("1970-01-03"), Some(2 * DAY_MILLIS));
        assert_eq!(utc_millis("soon"), None);
    }
}
