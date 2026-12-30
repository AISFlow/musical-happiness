//! The days of a diary: which are written, the runs of them, and the entries of a month and day in
//! every year.

use axum::extract::Path;
use fvoci_model::{DAYS_PER_LIST, DiaryDate, DiaryDay, DiaryEntry, DiaryRun, MonthDay};
use serde::Deserialize;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::super::contract::params::{DaysFrom, DaysTo, DiaryId, MonthDayOfYear, OwnWorkspaceId};
use super::super::contract::tag;
use super::super::query::QueryParams;
use super::super::workspace::InDiary;
use super::super::{ApiResult, json_response};
use super::READ_DENIED;
use crate::App;
use crate::error::AppError;
use crate::permissions::ContainerPermission;

pub(super) fn routes() -> OpenApiRouter<App> {
    OpenApiRouter::new()
        .routes(routes!(handle_get_diary_days))
        .routes(routes!(handle_get_diary_runs))
        .routes(routes!(handle_get_diary_entries_on))
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
struct DiaryDaysQuery {
    from: String,
    to: String,
}

/// The day a query names, which it must.
fn day_param(raw: &str, name: &str) -> Result<DiaryDate, AppError> {
    match raw {
        "" => Err(AppError::bad_request(format_args!(
            "the days of a diary are listed from a day to a day: `{name}` is left out"
        ))
        .with_parameter(name)),
        day => day
            .parse()
            .map_err(|error| AppError::bad_request(error).with_parameter(name)),
    }
}

/// The days of a diary that are written
///
/// Each day of the diary that has an entry, from `from` to `to` (each included), the
/// earliest first: its `date`, its entry (`entryId`) and the entry's `mood`, and nothing
/// else of the entry. For a calendar: a month, or as much as a year (366 days) at once.
/// 400 at the parameter for a range that is wider or has no `from` or `to`; one that
/// ends before it begins lists nothing. Entries in the trash have no day.
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/diaries/{diaryId}/days",
    operation_id = "getDiaryDays",
    tag = tag::DIARIES,
    params(OwnWorkspaceId, DiaryId, DaysFrom, DaysTo),
    responses((status = 200, description = "The days that are written.", body = Vec<DiaryDay>)),
)]
async fn handle_get_diary_days(
    InDiary(ws): InDiary,
    Path((_, diary_id)): Path<(String, String)>,
    QueryParams(query): QueryParams<DiaryDaysQuery>,
) -> ApiResult {
    let on = ws.app.reach(&ws.caller.user_id, &diary_id).await?;
    on.require(
        ContainerPermission::View,
        "access denied to fetch the days of the diary",
    )?;
    let (from, to) = (day_param(&query.from, "from")?, day_param(&query.to, "to")?);
    if !from.lists_to(to) {
        return Err(AppError::bad_request(format_args!(
            "at most {DAYS_PER_LIST} days of a diary are listed at once"
        ))
        .with_parameter("to")
        .with_limit(u64::from(DAYS_PER_LIST)));
    }
    let days = ws.app.diary_days(&diary_id, from, to).await?;
    Ok(json_response(&days))
}

/// The runs of a diary's written days
///
/// Every run of days of the diary written one after the other, the earliest first: its
/// first day (`from`), its last (`to`) and how many days it has (`days`), and nothing
/// of the entries. What a client counts the days written in a row by, the longest and
/// the one that reaches its today, which the server does not say. A diary without
/// entries has no runs; entries in the trash have no day. There are no more runs than
/// the diary has entries.
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/diaries/{diaryId}/runs",
    operation_id = "getDiaryRuns",
    tag = tag::DIARIES,
    params(OwnWorkspaceId, DiaryId),
    responses((status = 200, description = "The runs of written days.", body = Vec<DiaryRun>)),
)]
async fn handle_get_diary_runs(
    InDiary(ws): InDiary,
    Path((_, diary_id)): Path<(String, String)>,
) -> ApiResult {
    let on = ws.app.reach(&ws.caller.user_id, &diary_id).await?;
    on.require(
        ContainerPermission::View,
        "access denied to fetch the days of the diary",
    )?;
    let runs = ws.app.diary_runs(&diary_id).await?;
    Ok(json_response(&runs))
}

/// The entries of a month and day in every year
///
/// The entries of the diary whose day is `monthDay` in any year, each with its body,
/// the latest year first: what a diary shows on one page, today's entry above those of
/// the same day in the years before. `02-29` lists the entries of leap years alone. A
/// day nothing was written on lists nothing.
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/diaries/{diaryId}/days/{monthDay}",
    operation_id = "getDiaryEntriesOn",
    tag = tag::DIARIES,
    params(OwnWorkspaceId, DiaryId, MonthDayOfYear),
    responses((status = 200, description = "The entries of the day in every year.", body = Vec<DiaryEntry>)),
)]
async fn handle_get_diary_entries_on(
    InDiary(ws): InDiary,
    Path((_, diary_id, month_day)): Path<(String, String, String)>,
) -> ApiResult {
    let on = ws.app.reach(&ws.caller.user_id, &diary_id).await?;
    on.require(ContainerPermission::View, READ_DENIED)?;
    let at: MonthDay = month_day
        .parse()
        .map_err(|error| AppError::bad_request(error).with_parameter("monthDay"))?;
    Ok(json_response(
        &ws.app.diary_entries_on(&diary_id, at).await?,
    ))
}
