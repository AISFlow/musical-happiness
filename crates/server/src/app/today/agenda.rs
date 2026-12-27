//! What is ahead of one person in a workspace, for the agent that acts for them: the cards
//! given to them by the day they are due ([`App::work_ahead`]), what is dated in it
//! within a window of days ([`App::agenda_between`]), and the timer they run there
//! ([`App::workspace_timer`]).

use fvoci_model::computed::zone_of;
use fvoci_model::{ContainerKind, TimeEntry, TimeZone, TodayCardItem, add_days, day_at};
use fvoci_store::{CalendarFeedCard, CalendarFeedWindow, WorkspaceCalendarFeedItems};

use crate::app::unit_reviews::day_in;
use crate::app::{App, CourseEnrollment, Device};
use crate::auth::now_millis;
use crate::error::AppError;

/// The most rows of each kind an agenda reads, those to come first.
const ROWS_PER_KIND: i64 = 300;

/// The most courses an agenda reads the schedules of.
const COURSES_READ: usize = 30;

/// The cards ahead of somebody, on their days.
#[derive(Debug)]
pub(crate) struct WorkAhead {
    pub(crate) today: String,
    /// The last day looked at.
    pub(crate) until: String,
    /// The first to be due first.
    pub(crate) cards: Vec<TodayCardItem>,
    pub(crate) has_more: bool,
}

/// Something dated of a workspace, from `date` to `end_date` (both `YYYY-MM-DD`, in the
/// reader's time zone), at a time where it has one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DatedItem {
    /// What it is: `card`, `meeting`, `exam`, `review` or `unit`.
    pub(crate) kind: &'static str,
    /// The card, the meeting, the exam, the review, or the unit studied.
    pub(crate) id: String,
    /// The unit a review is of.
    pub(crate) unit_id: Option<String>,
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

/// When the day `day` begins in `zone`, in milliseconds since the Unix epoch.
fn day_begins(day: &str, zone: &TimeZone) -> Option<i64> {
    let day: jiff::civil::Date = day.parse().ok()?;
    let begins = zone_of(zone).to_timestamp(day.at(0, 0, 0, 0)).ok()?;
    Some(begins.as_millisecond())
}

/// When the day after `day` begins in `zone`.
fn day_ends(day: &str, zone: &TimeZone) -> Option<i64> {
    day_begins(&add_days(day, 1)?, zone)
}

impl App {
    /// The first and the last millisecond of the days `from` to `to` (`YYYY-MM-DD`) in
    /// `zone`; `None` for what is no day, or has no day after it.
    pub(crate) fn span_of((from, to): (&str, &str), zone: &TimeZone) -> Option<(i64, i64)> {
        Some((day_begins(from, zone)?, day_ends(to, zone)? - 1))
    }

    /// The incomplete cards given to `user_id` on the boards of `workspace_id` they read
    /// that are overdue or due within `days` days, at most `limit`, the longest due first.
    ///
    /// # Errors
    ///
    /// Returns the store's error if a query fails.
    pub(crate) async fn work_ahead(
        &self,
        (workspace_id, user_id): (&str, &str),
        days: i64,
        limit: usize,
    ) -> Result<WorkAhead, AppError> {
        let zone = self.user_time_zone(user_id, &Device::default()).await?;
        let today = day_in(now_millis(), &zone)?;
        let until = add_days(&today, days).unwrap_or_else(|| today.clone());
        let ends_at = day_ends(&until, &zone)
            .ok_or_else(|| AppError::internal("the last day looked at has no end"))?;
        // One more than is wanted tells whether there are more.
        let read = i64::try_from(limit).map_or(i64::MAX, |limit| limit.saturating_add(1));
        let mut cards = self
            .store()
            .workspace_cards_due_by(
                (workspace_id, user_id),
                (&today, &until, ends_at),
                |millis| day_of(millis, &zone),
                read,
            )
            .await?;
        let has_more = cards.len() > limit;
        cards.truncate(limit);
        Ok(WorkAhead {
            today,
            until,
            cards,
            has_more,
        })
    }

    /// The timer `user_id` runs in `workspace_id`, whatever else they logged there, to a
    /// time to come too; `None` if none runs, or one elsewhere.
    ///
    /// # Errors
    ///
    /// Returns 404 if this handle does not reach `workspace_id`, and the store's error if
    /// the query fails.
    pub(crate) async fn workspace_timer(
        &self,
        workspace_id: &str,
        user_id: &str,
    ) -> Result<Option<TimeEntry>, AppError> {
        if !self.reaches_workspace(workspace_id) {
            return Err(AppError::not_found("target"));
        }
        Ok(self
            .store()
            .active_workspace_time_entry(user_id, workspace_id)
            .await?)
    }

    /// What is dated from the day `from` to the day `to` (`YYYY-MM-DD`, in `zone`) in
    /// `workspace_id`, of what `user_id` reads there: the incomplete cards given to them,
    /// one due over several days on each of these; the meetings and exams of courses and
    /// their own pending reviews, as their calendar feed has them (nothing of a person's own
    /// space); and the units of the courses they joined. In no order; and whether there was
    /// more than is read.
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
        let Some((first, last)) = Self::span_of((from, to), zone) else {
            return Ok((Vec::new(), false));
        };
        // A day wider on either side than what is asked for, which is in `zone`: a card due
        // at a time is indexed by its day in UTC.
        let min_date = add_days(from, -1).unwrap_or_else(|| from.to_owned());
        let max_date = add_days(to, 1).unwrap_or_else(|| to.to_owned());
        let window = CalendarFeedWindow {
            min_date: &min_date,
            max_date: &max_date,
            today_date: &today,
            min_millis: first,
            max_millis: last,
            now_millis: now,
            // One more than is told of tells whether there are more.
            limit: ROWS_PER_KIND + 1,
        };
        let feed = self
            .store()
            .workspace_agenda_items(workspace_id, user_id, &window)
            .await?;
        let full = usize::try_from(ROWS_PER_KIND).unwrap_or(usize::MAX);
        let mut more = [
            feed.cards.len(),
            feed.meetings.len(),
            feed.exams.len(),
            feed.reviews.len(),
        ]
        .into_iter()
        .any(|rows| rows > full);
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
                .await;
            let schedule = match schedule {
                // Gone since the courses were listed.
                Err(error) if error.is_not_found() => continue,
                schedule => schedule?,
            };
            for unit in schedule.units {
                if let (false, Some(date)) = (unit.completed, unit.effective_date) {
                    items.push(DatedItem {
                        kind: "unit",
                        id: unit.unit_id,
                        unit_id: None,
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
            unit_id: None,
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
        unit_id: None,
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
        id: review.review_id,
        unit_id: Some(review.unit_id),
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

/// A card over the days, or from and to the times, it is due for. One due over whole days
/// that end at a set moment (in UTC or `AoE`) begins at none.
fn item_of_card(card: CalendarFeedCard, zone: &TimeZone) -> DatedItem {
    let (starts_at, ends_at) = match (card.due_span_millis, &card.due_first_date) {
        (Some((start, end)), _) => (Some(start), Some(end)),
        (None, Some(_)) => (None, card.due_at_millis),
        (None, None) => (card.due_at_millis, None),
    };
    let last = ends_at
        .or(starts_at)
        .and_then(|millis| day_of(millis, zone))
        .unwrap_or(card.due_date);
    let first = card
        .due_first_date
        .or_else(|| starts_at.and_then(|millis| day_of(millis, zone)))
        .unwrap_or_else(|| last.clone());
    DatedItem {
        kind: "card",
        id: card.card_id,
        unit_id: None,
        title: card.title,
        container_id: card.board_id,
        container_title: card.board_title,
        end_date: (first < last).then_some(last),
        date: first,
        starts_at,
        ends_at,
    }
}

#[cfg(test)]
mod tests {
    use fvoci_model::scheduling::deadline::DeadlineTzMode;

    use super::*;

    fn dated(date: &str, end_date: Option<&str>) -> DatedItem {
        DatedItem {
            kind: "card",
            id: String::new(),
            unit_id: None,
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
    }

    #[test]
    fn the_days_of_a_window_begin_and_end_in_the_zone_of_its_reader() {
        const HOUR: i64 = 60 * 60 * 1_000;
        let span = |zone: &str| {
            let zone: TimeZone = zone.parse().expect("a zone");
            App::span_of(("1970-01-02", "1970-01-03"), &zone)
        };
        assert_eq!(span("UTC"), Some((24 * HOUR, 72 * HOUR - 1)));
        assert_eq!(span("Asia/Seoul"), Some((15 * HOUR, 63 * HOUR - 1)));
        assert_eq!(
            App::span_of(("soon", "1970-01-03"), &TimeZone::default()),
            None
        );
    }

    #[test]
    fn a_card_due_over_whole_days_begins_on_the_first_wherever_the_last_ends() {
        let card = |first: Option<&str>, due_at_millis| CalendarFeedCard {
            card_id: String::new(),
            card_number: None,
            title: String::new(),
            board_id: String::new(),
            board_title: String::new(),
            due_date: "1970-01-04".to_owned(),
            due_at_millis,
            due_span_millis: None,
            due_first_date: first.map(str::to_owned),
            recurrence: None,
            deadline_tz_mode: DeadlineTzMode::default(),
            updated_at: 0,
        };
        // The end of the third of January anywhere on Earth, which is the fourth in UTC.
        let ends = Some(302_399_000);
        for (card, date, end_date, times) in [
            (
                card(Some("1970-01-01"), None),
                "1970-01-01",
                true,
                (None, None),
            ),
            (
                card(Some("1970-01-01"), ends),
                "1970-01-01",
                true,
                (None, ends),
            ),
            (card(None, ends), "1970-01-04", false, (ends, None)),
        ] {
            let item = item_of_card(card, &TimeZone::default());
            assert_eq!(item.date, date);
            assert_eq!(item.end_date.as_deref(), end_date.then_some("1970-01-04"));
            assert_eq!((item.starts_at, item.ends_at), times);
        }
        // One due from an hour to another is on the days these are for its reader: in Seoul
        // the days after those of UTC.
        let (start, end) = (57_600_000, 316_800_000);
        let by_the_hour = CalendarFeedCard {
            due_span_millis: Some((start, end)),
            ..card(None, Some(end))
        };
        let seoul = "Asia/Seoul".parse().expect("a zone");
        let item = item_of_card(by_the_hour, &seoul);
        assert_eq!(item.date, "1970-01-02");
        assert_eq!(item.end_date.as_deref(), Some("1970-01-05"));
        assert_eq!((item.starts_at, item.ends_at), (Some(start), Some(end)));
    }
}
