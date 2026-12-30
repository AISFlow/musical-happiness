//! The plan of a course: its units spread over the days of study, and what a learner is
//! shown of them today.

use std::collections::{BTreeMap, HashMap, HashSet};

use serde::{Deserialize, Deserializer, Serialize};

use super::{
    AmountUnit, CourseSchedule, STUDY_DAYS_REQUIRED, StudyDays, TARGET_REQUIRED, parse_date_field,
    parse_study_days, validate_schedule_window,
};
use crate::date_value::day_at;
use crate::diary::DiaryDate;
use crate::refusal::{RefusalReason, Refusals};
use crate::settings::TimeZone;
use crate::unit::{UnitKind, UnitNode};
use crate::unit_progress::UnitProgress;

/// Request body for manually redistributing a course's shared schedule or the caller's
/// personal schedule.
///
/// Omitted or `null` members fall back to defaults: `fromDate` defaults to today in the
/// caller's configured time zone (when `auto`, in the device's `X-Fvoci-Time-Zone`, else
/// UTC), and `targetDate` / `studyDays` fall back to the course's saved schedule.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize, utoipa::ToSchema)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct RedistributeScheduleRequest {
    /// Start date (`YYYY-MM-DD`) for redistribution; omitted or `null` uses caller's today.
    pub from_date: Option<String>,
    /// Target end date (`YYYY-MM-DD`); omitted or `null` uses the course's saved `targetDate`.
    pub target_date: Option<String>,
    /// Weekday bitmask (`1..=127`); omitted or `null` uses the course's saved `studyDays`.
    #[schema(value_type = Option<u8>, minimum = 1, maximum = 127)]
    pub study_days: Option<i32>,
}

/// Validated parameters for a manual redistribution pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RedistributePlan {
    /// First day eligible to receive redistributed units.
    pub from_date: DiaryDate,
    /// Last day eligible to receive redistributed units.
    pub target_date: DiaryDate,
    /// Selected study weekdays.
    pub study_days: StudyDays,
}

impl RedistributeScheduleRequest {
    /// Resolves and validates the redistribution parameters against `today` (in the
    /// caller's time zone) and the course's optional stored schedule.
    ///
    /// # Errors
    ///
    /// Returns [`Refusals`] naming missing or invalid fields (`/fromDate`, `/targetDate`,
    /// `/studyDays`).
    pub fn resolve(
        &self,
        today: DiaryDate,
        stored: Option<&CourseSchedule>,
    ) -> Result<RedistributePlan, Refusals> {
        let mut refused = Refusals::new();
        let from = match &self.from_date {
            Some(text) => parse_date_field(&mut refused, "fromDate", text),
            None => Some(today),
        };
        let target = match &self.target_date {
            Some(text) => parse_date_field(&mut refused, "targetDate", text),
            None => {
                if let Some(date) = stored.and_then(|s| s.target_date.parse::<DiaryDate>().ok()) {
                    Some(date)
                } else {
                    refused.refuse("targetDate", RefusalReason::Required, TARGET_REQUIRED);
                    None
                }
            }
        };
        let study_days = match self.study_days {
            Some(bits) => parse_study_days(&mut refused, bits),
            None => {
                if let Some(days) = stored.and_then(|s| StudyDays::try_new(s.study_days)) {
                    Some(days)
                } else {
                    refused.refuse("studyDays", RefusalReason::Required, STUDY_DAYS_REQUIRED);
                    None
                }
            }
        };
        validate_schedule_window(&mut refused, from, target, study_days);
        let (Some(from_date), Some(target_date), Some(study_days)) = (from, target, study_days)
        else {
            return Err(refused);
        };
        refused.into_result()?;
        Ok(RedistributePlan {
            from_date,
            target_date,
            study_days,
        })
    }
}

pub(super) fn deserialize_required_option<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<String>, D::Error> {
    Option::<String>::deserialize(deserializer)
}

/// One live unit of a course with its shared schedule, caller's personal override,
/// effective date, and completion/overdue status.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ScheduledUnit {
    /// Identifier of the unit block.
    pub unit_id: String,
    /// Identifier of the chapter this unit sits under; empty for a top-level unit.
    pub parent_id: String,
    /// Title of the unit.
    pub title: String,
    /// Optional study amount (`1..=100_000`); treated as weight `1` when `null`.
    #[schema(minimum = 1, maximum = 100_000)]
    pub amount: Option<u32>,
    /// Optional unit of study amount (`minutes`, `pages`, or `problems`).
    pub amount_unit: Option<AmountUnit>,
    /// Shared scheduled date (`YYYY-MM-DD`) stored on the unit block, if any.
    pub scheduled_date: Option<String>,
    /// Caller's own personal planned date (`YYYY-MM-DD`), if any. Never shows another
    /// user's planned date.
    pub my_planned_date: Option<String>,
    /// Effective date for the caller: `myPlannedDate` if set, otherwise `scheduledDate`.
    pub effective_date: Option<String>,
    /// Whether the caller has completed this unit.
    pub completed: bool,
    /// Whether this unit is overdue for the caller (`!completed && effectiveDate < today`).
    pub overdue: bool,
}

/// Full schedule view of a course for the calling user.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CourseScheduleView {
    /// The course's saved shared schedule, or `null` if none has been configured yet.
    pub schedule: Option<CourseSchedule>,
    /// Today's calendar date (`YYYY-MM-DD`) in the caller's configured time zone (when set
    /// to `auto`, in the device's `X-Fvoci-Time-Zone`, else UTC).
    pub today: String,
    /// Number of incomplete live units whose `effectiveDate` equals `today`.
    pub today_count: u32,
    /// Number of incomplete live units whose `effectiveDate` is strictly before `today`.
    pub overdue_count: u32,
    /// Live units of the course in outline tree order (chapters and trashed units excluded).
    pub units: Vec<ScheduledUnit>,
}

/// One incomplete unit scheduled for today or overdue across enrolled courses in a workspace.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct LearningTodayItem {
    /// Identifier of the course holding this unit.
    pub course_id: String,
    /// Title of the course holding this unit.
    pub course_title: String,
    /// Identifier of the unit block.
    pub unit_id: String,
    /// Identifier of the chapter holding this unit; empty for a top-level unit.
    pub parent_id: String,
    /// Title of the unit.
    pub title: String,
    /// Optional study amount (`1..=100_000`).
    #[schema(minimum = 1, maximum = 100_000)]
    pub amount: Option<u32>,
    /// Optional unit of study amount (`minutes`, `pages`, or `problems`).
    pub amount_unit: Option<AmountUnit>,
    /// Shared scheduled date (`YYYY-MM-DD`) on the unit, if any.
    pub scheduled_date: Option<String>,
    /// Caller's personal planned date (`YYYY-MM-DD`) on the unit, if any.
    pub my_planned_date: Option<String>,
    /// Effective date (`myPlannedDate` if set, otherwise `scheduledDate`).
    pub effective_date: String,
    /// Where the caller last stopped reading or watching the unit, at most 256 characters
    /// (`UnitProgress.lastPosition`); omitted when none is saved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_position: Option<String>,
}

/// Caller's today and overdue incomplete units across enrolled courses in a workspace.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceLearningToday {
    /// Today's calendar date (`YYYY-MM-DD`) in the caller's configured time zone (when set
    /// to `auto`, in the device's `X-Fvoci-Time-Zone`, else UTC).
    pub today: String,
    /// Incomplete units with `effectiveDate == today`, ordered by course creation order
    /// (`createdAt`, `courseId`) and then outline order within each course.
    pub today_units: Vec<LearningTodayItem>,
    /// Incomplete units with `effectiveDate < today`, ordered by `effectiveDate` ascending
    /// (oldest first), then course creation order, then outline order within each course.
    pub overdue_units: Vec<LearningTodayItem>,
}

/// Input item for [`distribute_units`]: a unit identifier and its optional study amount.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UnitWeight<'a> {
    /// Identifier of the unit block.
    pub unit_id: &'a str,
    /// Study amount (`1..=100_000`); `None` is treated as weight `1`.
    pub amount: Option<u32>,
}

/// Returns today's calendar date for `now_millis` in `time_zone` (UTC when `time_zone` is
/// `auto` or unknown).
#[must_use]
pub fn today_in_time_zone(now_millis: i64, time_zone: &TimeZone) -> DiaryDate {
    day_at(now_millis, time_zone)
        .and_then(|day| day.parse::<DiaryDate>().ok())
        .or_else(|| DiaryDate::of_utc_millis(now_millis))
        .unwrap_or(DiaryDate::UNIX_EPOCH)
}

/// Returns every calendar date in `start..=target` whose weekday is selected by
/// `study_days`, in ascending chronological order.
#[must_use]
pub fn study_dates_in_range(
    start: DiaryDate,
    target: DiaryDate,
    study_days: StudyDays,
) -> Vec<DiaryDate> {
    if target < start {
        return Vec::new();
    }
    let mut dates = Vec::new();
    let mut current = start;
    while current <= target {
        if study_days.includes_date(current) {
            dates.push(current);
        }
        let Some(next) = current.plus_days(1) else {
            break;
        };
        current = next;
    }
    dates
}

/// Returns the live [`UnitKind::Unit`] nodes of a course in true outline tree order
/// (chapters are traversed in sibling order and expanded to their child units, and
/// top-level units appear at their sibling position; chapters themselves are omitted).
#[must_use]
pub fn outline_units(nodes: &[UnitNode]) -> Vec<&UnitNode> {
    let mut top_level: Vec<&UnitNode> = nodes
        .iter()
        .filter(|node| node.parent_id.is_empty())
        .collect();
    top_level.sort_by(|a, b| (&a.order, &a.id).cmp(&(&b.order, &b.id)));

    let mut children_by_chapter: HashMap<&str, Vec<&UnitNode>> = HashMap::new();
    for node in nodes {
        if !node.parent_id.is_empty() && node.kind == UnitKind::Unit {
            children_by_chapter
                .entry(node.parent_id.as_str())
                .or_default()
                .push(node);
        }
    }
    for children in children_by_chapter.values_mut() {
        children.sort_by(|a, b| (&a.order, &a.id).cmp(&(&b.order, &b.id)));
    }

    let mut ordered = Vec::new();
    let mut seen = HashSet::new();
    for node in top_level {
        match node.kind {
            UnitKind::Unit => {
                if seen.insert(node.id.as_str()) {
                    ordered.push(node);
                }
            }
            UnitKind::Chapter => {
                if let Some(children) = children_by_chapter.get(node.id.as_str()) {
                    for child in children {
                        if seen.insert(child.id.as_str()) {
                            ordered.push(*child);
                        }
                    }
                }
            }
        }
    }

    // Defensive fallback for any live unit whose parent chapter is absent from `nodes`.
    let mut orphans: Vec<&UnitNode> = nodes
        .iter()
        .filter(|node| node.kind == UnitKind::Unit && !seen.contains(node.id.as_str()))
        .collect();
    orphans.sort_by(|a, b| (&a.order, &a.id).cmp(&(&b.order, &b.id)));
    ordered.extend(orphans);
    ordered
}

/// Distributes `units` (in outline order) across the study days in `start..=target`
/// proportionally to each unit's `amount` (default weight `1`), preserving unit order.
///
/// Uses exact `u128` integer arithmetic without floating-point rounding drift. Returns an
/// empty list if `units` is empty or no study day falls in `start..=target`.
#[must_use]
pub fn distribute_units(
    units: &[UnitWeight<'_>],
    start: DiaryDate,
    target: DiaryDate,
    study_days: StudyDays,
) -> Vec<(String, DiaryDate)> {
    if units.is_empty() {
        return Vec::new();
    }
    let days = study_dates_in_range(start, target, study_days);
    if days.is_empty() {
        return Vec::new();
    }
    let day_count = u128::try_from(days.len()).unwrap_or(1);
    let total_weight: u128 = units
        .iter()
        .map(|unit| u128::from(unit.amount.unwrap_or(1).max(1)))
        .sum();
    let denominator = 2 * total_weight;
    let mut assigned = Vec::with_capacity(units.len());
    let mut cumulative: u128 = 0;

    for unit in units {
        let weight = u128::from(unit.amount.unwrap_or(1).max(1));
        // Units smaller than a day's budget map by their midpoint; units larger than a
        // day's budget start on the first day where at least half the day belongs to them.
        let half_step = (weight * day_count).min(total_weight);
        let numerator = 2 * cumulative * day_count + half_step;
        let index =
            usize::try_from((numerator / denominator).min(day_count - 1)).unwrap_or(days.len() - 1);
        assigned.push((unit.unit_id.to_owned(), days[index]));
        cumulative += weight;
    }
    assigned
}

/// Builds a [`CourseScheduleView`] for the calling user from the course's stored schedule,
/// outline nodes, the caller's own progress rows, and `today` (in the caller's time zone).
///
/// Never mutates any stored date: overdue incomplete units remain on their existing dates
/// and are counted in `overdue_count`.
#[must_use]
pub fn build_course_schedule_view(
    schedule: Option<CourseSchedule>,
    nodes: &[UnitNode],
    progress: &[UnitProgress],
    today: DiaryDate,
) -> CourseScheduleView {
    let today_str = today.to_string();
    let progress_by_unit: HashMap<&str, &UnitProgress> = progress
        .iter()
        .map(|row| (row.unit_id.as_str(), row))
        .collect();

    let mut units = Vec::new();
    let mut today_count: u32 = 0;
    let mut overdue_count: u32 = 0;

    for node in outline_units(nodes) {
        let row = progress_by_unit.get(node.id.as_str()).copied();
        let my_planned_date = row.and_then(|p| p.planned_date.clone());
        let completed = row.is_some_and(|p| p.completed_at.is_some());
        let effective_date = my_planned_date
            .clone()
            .or_else(|| node.scheduled_date.clone());
        let overdue = !completed
            && effective_date
                .as_deref()
                .is_some_and(|date| date < today_str.as_str());
        if !completed && effective_date.as_deref() == Some(today_str.as_str()) {
            today_count = today_count.saturating_add(1);
        }
        if overdue {
            overdue_count = overdue_count.saturating_add(1);
        }
        units.push(ScheduledUnit {
            unit_id: node.id.clone(),
            parent_id: node.parent_id.clone(),
            title: node.title.clone(),
            amount: node.amount,
            amount_unit: node.amount_unit,
            scheduled_date: node.scheduled_date.clone(),
            my_planned_date,
            effective_date,
            completed,
            overdue,
        });
    }

    CourseScheduleView {
        schedule,
        today: today_str,
        today_count,
        overdue_count,
        units,
    }
}

/// Enrolled course metadata paired with its outline nodes for building a workspace
/// today/overdue feed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CourseOutlineNodes {
    /// Course container identifier.
    pub course_id: String,
    /// The title of the course, as its container has it.
    pub course_title: String,
    /// Outline units and chapters belonging to the course.
    pub nodes: Vec<UnitNode>,
}

/// Computes `today_units` and `overdue_units` for a list of enrolled courses (already in
/// course creation order) and their outline nodes plus the caller's progress map.
#[must_use]
pub fn build_workspace_learning_today(
    courses: &[CourseOutlineNodes],
    progress_by_unit: &BTreeMap<String, UnitProgress>,
    today: DiaryDate,
) -> WorkspaceLearningToday {
    let today_str = today.to_string();
    let mut today_units = Vec::new();
    let mut overdue_units = Vec::new();

    for course in courses {
        for node in outline_units(&course.nodes) {
            let row = progress_by_unit.get(&node.id);
            if row.is_some_and(|p| p.completed_at.is_some()) {
                continue;
            }
            let my_planned_date = row.and_then(|p| p.planned_date.clone());
            let Some(effective_date) = my_planned_date
                .clone()
                .or_else(|| node.scheduled_date.clone())
            else {
                continue;
            };
            let item = LearningTodayItem {
                course_id: course.course_id.clone(),
                course_title: course.course_title.clone(),
                unit_id: node.id.clone(),
                parent_id: node.parent_id.clone(),
                title: node.title.clone(),
                amount: node.amount,
                amount_unit: node.amount_unit,
                scheduled_date: node.scheduled_date.clone(),
                my_planned_date,
                effective_date,
                last_position: row.and_then(|p| p.last_position.clone()),
            };
            if item.effective_date == today_str {
                today_units.push(item);
            } else if item.effective_date < today_str {
                overdue_units.push(item);
            }
        }
    }

    // Stable sort preserves course creation order and outline order on equal dates.
    overdue_units.sort_by(|a, b| a.effective_date.cmp(&b.effective_date));

    WorkspaceLearningToday {
        today: today_str,
        today_units,
        overdue_units,
    }
}
