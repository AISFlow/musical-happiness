//! MCP tools for where the caller's time went and what runs now: `get_time_summary` and
//! `get_active_timer`.
//!
//! Time is its owner's alone, as in [`super::time`]: both read the caller's own entries in
//! the workspace and nobody else's.

use std::collections::BTreeMap;

use fvoci_model::{
    ApiTokenScope, ContainerKinds, MAX_TIME_MILLIS, TimeEntry, TimeEntryKind, TimeEntryList,
    TimeEntrySummary, TimeTargetKind, TimeZone, day_at,
};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::arguments::WorkspaceArguments;
use super::reads::to_json;
use super::tools::{McpPayload, ToolError, enter};
use crate::api::workspace::InWorkspace;
use crate::app::{App, Caller, Device, ListPage, MAX_PER_PAGE, TimeEntryQuery};
use crate::auth::now_millis;
use crate::error::AppError;

const MINUTE_MILLIS: i64 = 60_000;
const DAY_MILLIS: i64 = 24 * 60 * MINUTE_MILLIS;
/// The longest window `get_time_summary` sums up, in days: a quarter.
const WINDOW_DAYS_MAX: i64 = 92;
/// The most pages of [`MAX_PER_PAGE`] entries it breaks down.
const ENTRY_PAGES_MAX: u32 = 5;
/// The most boards and courses, and the most cards and units, it names.
const TARGETS_GIVEN_MAX: usize = 50;

/// Arguments for `get_time_summary`.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct GetTimeSummaryArguments {
    /// The workspace, as `list_workspaces` names it.
    workspace_id: String,
    /// Where the window begins, in milliseconds since the Unix epoch.
    from: i64,
    /// Where it ends, in milliseconds since the Unix epoch: at most 92 days later.
    to: i64,
    /// Only the time logged on this board or course.
    #[serde(default)]
    container_id: Option<String>,
    /// Only the time of this kind.
    #[serde(default)]
    #[schema(inline)]
    kind: Option<TimeEntryKind>,
}

/// The caller's time in a window, of each entry only the part in it.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct TimeSummary {
    /// Whose time it is: the caller.
    user_id: String,
    from: i64,
    to: i64,
    total_minutes: i64,
    /// Of every entry of the window, in milliseconds, whatever `truncated` says.
    summary: TimeEntrySummary,
    by_container: Vec<TargetMinutes>,
    by_item: Vec<TargetMinutes>,
    /// By the day the part in the window began, in the caller's time zone.
    by_day: Vec<DayMinutes>,
    /// Whether the breakdowns leave something out: the oldest of more entries than are
    /// read, or the boards, cards and units with the least time.
    truncated: bool,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
struct TargetMinutes {
    /// `null` for the time logged on none.
    id: Option<String>,
    kind: Option<TimeTargetKind>,
    title: Option<String>,
    minutes: i64,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
struct DayMinutes {
    date: String,
    minutes: i64,
}

/// The timer that runs, as `get_active_timer` answers with it.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ActiveTimer {
    entry: Option<TimeEntry>,
    elapsed_minutes: Option<i64>,
}

/// Sums up the caller's time in a window.
pub(super) async fn get_time_summary(
    app: &App,
    caller: &Caller,
    arguments: GetTimeSummaryArguments,
) -> Result<McpPayload, ToolError> {
    let (from, to) = (arguments.from, arguments.to);
    if !(0..=MAX_TIME_MILLIS).contains(&from) || !(from..=MAX_TIME_MILLIS).contains(&to) {
        return Err(ToolError::arguments(
            "from and to are times in milliseconds, from the earlier",
        ));
    }
    if to - from > WINDOW_DAYS_MAX * DAY_MILLIS {
        return Err(ToolError::arguments("the window is at most 92 days"));
    }
    let ws = enter(
        app,
        caller,
        &arguments.workspace_id,
        ApiTokenScope::Read,
        ContainerKinds::SHARED,
    )
    .await?;
    let query = TimeEntryQuery {
        from: Some(from),
        to: Some(to),
        kind: arguments.kind,
        block_id: None,
        container_id: arguments.container_id.as_deref(),
    };
    let user_id = ws.caller.user_id.as_str();
    let zone = ws.app.user_time_zone(user_id, &Device::default()).await?;
    let mut spent = Spent::default();
    let mut read = entries_page(&ws, &query, 0).await?;
    let summary = read.summary;
    for page in 1..=ENTRY_PAGES_MAX {
        let full = u32::try_from(read.entries.len()).is_ok_and(|n| n >= MAX_PER_PAGE.get());
        for entry in &read.entries {
            spent.add(entry, (from, to), &zone);
        }
        if !full {
            break;
        }
        spent.truncated = page == ENTRY_PAGES_MAX;
        if !spent.truncated {
            read = entries_page(&ws, &query, page).await?;
        }
    }
    let mut titles = BTreeMap::new();
    for container in ws
        .app
        .readable_workspace_containers(user_id, &ws.workspace_id, ws.role)
        .await?
    {
        titles.insert(container.id, container.title);
    }
    let mut truncated = spent.truncated;
    let mut by_container = most_first(spent.by_container, &mut truncated);
    for target in &mut by_container {
        target.title = target.id.as_ref().and_then(|id| titles.remove(id));
    }
    Ok(to_json(&TimeSummary {
        user_id: user_id.to_owned(),
        from,
        to,
        total_minutes: summary.total_ms / MINUTE_MILLIS,
        summary,
        by_container,
        by_item: most_first(spent.by_item, &mut truncated),
        by_day: spent
            .by_day
            .into_iter()
            .map(|(date, millis)| DayMinutes {
                date,
                minutes: millis / MINUTE_MILLIS,
            })
            .collect(),
        truncated,
    })?)
}

async fn entries_page(
    ws: &InWorkspace,
    query: &TimeEntryQuery<'_>,
    page: u32,
) -> Result<TimeEntryList, AppError> {
    let page = ListPage {
        page,
        per_page: MAX_PER_PAGE,
    };
    ws.app
        .list_workspace_time_entries(&ws.caller.user_id, &ws.workspace_id, query, page)
        .await
}

/// The milliseconds spent on what, by its identifier, and on which day.
#[derive(Debug, Default)]
struct Spent {
    by_container: BTreeMap<Option<String>, Target>,
    by_item: BTreeMap<Option<String>, Target>,
    by_day: BTreeMap<String, i64>,
    truncated: bool,
}

#[derive(Debug, Default)]
struct Target {
    kind: Option<TimeTargetKind>,
    title: Option<String>,
    millis: i64,
}

impl Spent {
    /// Adds the part of `entry` in the window, cut as the store sums it up: `to` is its
    /// last millisecond, and a running timer counts nothing until it is stopped.
    fn add(&mut self, entry: &TimeEntry, (from, to): (i64, i64), zone: &TimeZone) {
        let start = entry.started_at.max(from);
        let Some(millis) = entry
            .ended_at
            .map(|end| end.min(to.saturating_add(1)) - start)
            .filter(|millis| *millis > 0)
        else {
            return;
        };
        let container = self
            .by_container
            .entry(entry.container_id.clone())
            .or_default();
        container.millis = container.millis.saturating_add(millis);
        if entry.block_id.is_some() {
            let item = self.by_item.entry(entry.block_id.clone()).or_default();
            item.millis = item.millis.saturating_add(millis);
            item.kind = entry.target_kind;
            item.title.clone_from(&entry.target_title);
        }
        let day = day_at(start, zone).or_else(|| day_at(start, &TimeZone::default()));
        if let Some(day) = day {
            let spent = self.by_day.entry(day).or_default();
            *spent = spent.saturating_add(millis);
        }
    }
}

/// The [`TARGETS_GIVEN_MAX`] with the most time, the most first; `truncated` is set where
/// there are more.
fn most_first(spent: BTreeMap<Option<String>, Target>, truncated: &mut bool) -> Vec<TargetMinutes> {
    let mut targets: Vec<(Option<String>, Target)> = spent.into_iter().collect();
    targets.sort_by_key(|(_, target)| std::cmp::Reverse(target.millis));
    *truncated |= targets.len() > TARGETS_GIVEN_MAX;
    targets
        .into_iter()
        .take(TARGETS_GIVEN_MAX)
        .map(|(id, target)| TargetMinutes {
            id,
            kind: target.kind,
            title: target.title,
            minutes: target.millis / MINUTE_MILLIS,
        })
        .collect()
}

/// Reads the caller's running timer, if it runs in the workspace.
pub(super) async fn get_active_timer(
    app: &App,
    caller: &Caller,
    arguments: WorkspaceArguments,
) -> Result<McpPayload, ToolError> {
    let ws = enter(
        app,
        caller,
        &arguments.workspace_id,
        ApiTokenScope::Read,
        ContainerKinds::SHARED,
    )
    .await?;
    let now = now_millis();
    // What meets the last millisecond, the latest begun first: the timer that runs, of
    // which there is one at most, and what was logged to a time to come.
    let query = TimeEntryQuery {
        from: Some(now.saturating_sub(1)),
        to: None,
        kind: None,
        block_id: None,
        container_id: None,
    };
    let page = ListPage {
        page: 0,
        per_page: MAX_PER_PAGE,
    };
    let list = ws
        .app
        .list_workspace_time_entries(&ws.caller.user_id, &ws.workspace_id, &query, page)
        .await?;
    let entry = list
        .entries
        .into_iter()
        .find(|entry| entry.ended_at.is_none());
    let elapsed_minutes = entry
        .as_ref()
        .map(|entry| (now - entry.started_at).max(0) / MINUTE_MILLIS);
    Ok(to_json(&ActiveTimer {
        entry,
        elapsed_minutes,
    })?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(block: Option<&str>, started_at: i64, ended_at: Option<i64>) -> TimeEntry {
        TimeEntry {
            id: String::new(),
            workspace_id: None,
            container_id: block.map(|_| "board".to_owned()),
            block_id: block.map(str::to_owned),
            target_kind: None,
            target_title: block.map(str::to_owned),
            kind: TimeEntryKind::Work,
            started_at,
            ended_at,
            note: String::new(),
            created_at: 0,
            updated_at: 0,
        }
    }

    #[test]
    fn only_the_part_of_an_entry_in_the_window_is_counted_on_the_day_it_began() {
        let window = (DAY_MILLIS, 2 * DAY_MILLIS - 1);
        let mut spent = Spent::default();
        for entry in [
            // Over midnight into the window, and out of it.
            entry(
                Some("early"),
                DAY_MILLIS - 5 * MINUTE_MILLIS,
                Some(DAY_MILLIS + 10 * MINUTE_MILLIS),
            ),
            entry(
                Some("late"),
                2 * DAY_MILLIS - 20 * MINUTE_MILLIS,
                Some(3 * DAY_MILLIS),
            ),
            entry(None, DAY_MILLIS, Some(DAY_MILLIS + MINUTE_MILLIS)),
            entry(Some("running"), DAY_MILLIS, None),
            entry(Some("before"), 0, Some(MINUTE_MILLIS)),
        ] {
            spent.add(&entry, window, &TimeZone::default());
        }
        let minutes = |targets: Vec<TargetMinutes>| -> Vec<(Option<String>, i64)> {
            targets
                .into_iter()
                .map(|target| (target.id, target.minutes))
                .collect()
        };
        let mut truncated = false;
        assert_eq!(
            minutes(most_first(spent.by_item, &mut truncated)),
            [
                (Some("late".to_owned()), 20),
                (Some("early".to_owned()), 10)
            ]
        );
        assert_eq!(
            minutes(most_first(spent.by_container, &mut truncated)),
            [(Some("board".to_owned()), 30), (None, 1)]
        );
        assert!(!truncated);
        assert_eq!(
            spent.by_day.into_iter().collect::<Vec<_>>(),
            [("1970-01-02".to_owned(), 31 * MINUTE_MILLIS)]
        );
    }
}
