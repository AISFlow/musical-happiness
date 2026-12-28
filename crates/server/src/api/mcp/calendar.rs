//! The MCP tool `list_calendar_events`: what is dated in a workspace within a window of
//! days, of every kind the caller reads there, in one list.
//!
//! The cards, meetings, exams, reviews and units are the caller's calendar feed and study
//! plan (`App::agenda_between`); the trips come through the door that is theirs alone, one
//! request with the rest ([`enter_with_trips`]), and the bookings are those of the caller's
//! own links. A diary is none of these, and a person's own space has no such calendar.

use fvoci_model::scheduling::booking::{BookedSlot, BookingStatus};
use fvoci_model::{ApiTokenScope, ContainerKinds, TimeZone, day_at, days_between};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::bookings::{BookingsAsked, bookings_of};
use super::reads::to_json;
use super::tools::{McpPayload, ToolError, enter_with_trips};
use crate::api::booking_pages::host_of;
use crate::api::workspace::InWorkspace;
use crate::app::{App, Caller, Device};
use crate::error::AppError;

/// The longest window, in days: a quarter.
const WINDOW_DAYS_MAX: i64 = 92;
/// How many events are given unless told, and at most.
const EVENTS_GIVEN: usize = 100;
const EVENTS_GIVEN_MAX: usize = 200;
/// How many trips are read at once, and the most times.
const TRIPS_READ: u32 = 50;
const TRIP_READS_MAX: u64 = 4;
/// How many bookings are read, the latest first.
const BOOKINGS_READ: usize = 500;

/// Arguments for `list_calendar_events`.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct ListCalendarEventsArguments {
    /// The workspace, as `list_workspaces` names it.
    workspace_id: String,
    /// The first day (`YYYY-MM-DD`), in the caller's time zone.
    from: String,
    /// The last day (`YYYY-MM-DD`): the window is at most 92 days.
    to: String,
    /// How many events to give (1 to 200; 100 if left out).
    #[serde(default)]
    #[schema(minimum = 1, maximum = 200)]
    limit: Option<usize>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct CalendarEvents {
    from: String,
    to: String,
    /// The earliest first.
    events: Vec<CalendarEvent>,
    /// Whether some were left out: ask for a shorter window.
    truncated: bool,
}

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "camelCase")]
struct CalendarEvent {
    /// The day it is on, or begins.
    date: String,
    /// When it begins, where it has a time.
    starts_at: Option<i64>,
    /// `card`, `meeting`, `exam`, `review`, `unit`, `trip` or `booking`.
    kind: &'static str,
    id: String,
    title: String,
    /// The last day of one that is on several.
    end_date: Option<String>,
    ends_at: Option<i64>,
    /// The board, course or trip; `null` for a booking whose card is not there with it.
    container_id: Option<String>,
    container_title: Option<String>,
    /// The unit a review is of.
    #[serde(skip_serializing_if = "Option::is_none")]
    unit_id: Option<String>,
}

/// Lists what is dated in a workspace within a window of days.
pub(super) async fn list_calendar_events(
    app: &App,
    caller: &Caller,
    arguments: ListCalendarEventsArguments,
) -> Result<McpPayload, ToolError> {
    let ListCalendarEventsArguments {
        workspace_id,
        from,
        to,
        limit,
    } = arguments;
    let limit = limit.unwrap_or(EVENTS_GIVEN);
    if !(1..=EVENTS_GIVEN_MAX).contains(&limit) {
        return Err(ToolError::arguments("limit must be between 1 and 200"));
    }
    let days = days_between(&from, &to)
        .ok_or_else(|| ToolError::arguments("from and to are days, as YYYY-MM-DD"))?;
    if !(0..WINDOW_DAYS_MAX).contains(&days) {
        return Err(ToolError::arguments(
            "to is from's day or a later one, and the window at most 92 days",
        ));
    }
    let (ws, trips) = enter_with_trips(
        app,
        caller,
        &workspace_id,
        ApiTokenScope::Read,
        ContainerKinds::LINKED,
    )
    .await?;
    let ws = host_of(ws)?;
    let user_id = ws.caller.user_id.as_str();
    let zone = ws.app.user_time_zone(user_id, &Device::default()).await?;
    let window = (from.as_str(), to.as_str());
    let (items, mut truncated) = ws
        .app
        .agenda_between((&ws.workspace_id, user_id), window, &zone)
        .await?;
    let mut events: Vec<CalendarEvent> = items
        .into_iter()
        .map(|item| CalendarEvent {
            date: item.date,
            starts_at: item.starts_at,
            kind: item.kind,
            id: item.id,
            title: item.title,
            end_date: item.end_date,
            ends_at: item.ends_at,
            container_id: Some(item.container_id),
            container_title: Some(item.container_title),
            unit_id: item.unit_id,
        })
        .collect();
    let (first, last) = App::span_of(window, &zone).unzip();
    let asked = BookingsAsked {
        link: None,
        window: (first, last),
        status: Some(BookingStatus::Booked),
    };
    let (slots, more) = bookings_of(&ws, asked, BOOKINGS_READ).await?;
    truncated |= more;
    for slot in slots {
        add_booking(slot, &zone, window, &mut events);
    }
    truncated |= add_trips(&trips, window, &mut events).await?;
    events.sort_unstable();
    truncated |= events.len() > limit;
    events.truncate(limit);
    Ok(to_json(&CalendarEvents {
        from,
        to,
        events,
        truncated,
    })?)
}

/// Whether a day of `event` is one of `from` to `to`.
fn in_window(event: &CalendarEvent, (from, to): (&str, &str)) -> bool {
    event.date.as_str() <= to && event.end_date.as_deref().unwrap_or(&event.date) >= from
}

/// Adds `slot`, if it has a day in `window`. The card it became is given to its host for
/// the same time: one appointment, told of once, as the booking on that card's board.
fn add_booking(
    slot: BookedSlot,
    zone: &TimeZone,
    window: (&str, &str),
    events: &mut Vec<CalendarEvent>,
) {
    let day = |millis| day_at(millis, zone).or_else(|| day_at(millis, &TimeZone::default()));
    let Some(date) = day(slot.slot_start) else {
        return;
    };
    let mut event = CalendarEvent {
        end_date: day(slot.slot_end).filter(|end| *end != date),
        date,
        starts_at: Some(slot.slot_start),
        kind: "booking",
        id: slot.id,
        title: slot.guest_name,
        ends_at: Some(slot.slot_end),
        container_id: None,
        container_title: None,
        unit_id: None,
    };
    if !in_window(&event, window) {
        return;
    }
    let card = events.iter().position(|other| {
        other.kind == "card" && other.id == slot.card_id && other.starts_at == event.starts_at
    });
    if let Some(card) = card.map(|card| events.swap_remove(card)) {
        event.container_id = card.container_id;
        event.container_title = card.container_title;
    }
    events.push(event);
}

/// Adds the trips the caller reads that have a day in `window`, of the newest; whether
/// there are more than were read. `trips` is the workspace as `enter_trips` enters it.
async fn add_trips(
    trips: &InWorkspace,
    window: (&str, &str),
    events: &mut Vec<CalendarEvent>,
) -> Result<bool, AppError> {
    let reader = (trips.caller.user_id.as_str(), trips.role);
    for read in 0..TRIP_READS_MAX {
        let page = (read * u64::from(TRIPS_READ), TRIPS_READ);
        let (found, more) = trips
            .app
            .trips_in_short(reader, &trips.workspace_id, page)
            .await?;
        for trip in found {
            let Some(date) = trip.start_date.clone().or_else(|| trip.end_date.clone()) else {
                continue;
            };
            let event = CalendarEvent {
                end_date: trip.end_date.filter(|end| *end != date),
                date,
                starts_at: None,
                kind: "trip",
                id: trip.container.id.clone(),
                title: trip.container.title.clone(),
                ends_at: None,
                container_id: Some(trip.container.id),
                container_title: Some(trip.container.title),
                unit_id: None,
            };
            if in_window(&event, window) {
                events.push(event);
            }
        }
        if !more {
            return Ok(false);
        }
    }
    Ok(true)
}
