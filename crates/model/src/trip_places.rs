//! The places a trip's notes name, read from their bodies as they are written: a map
//! link (Google Maps, Apple Maps), a link or a bare URL of one, decimal coordinates
//! (`35.6572, 139.7027`) and degrees, minutes and seconds (`35°39'26"N 139°42'10"E`),
//! in the order a reader reads the note, each with the time its line starts with
//! (`10:30 …`) and a label. A day's places are its route: consecutive places make the
//! legs of the day, estimated offline ([`crate::estimate_route_haversine`]).
//!
//! The web app reads the same places from a note it is editing
//! (`apps/web/src/lib/logic/trip-places.ts`); both are held to
//! `contracts/trip-place-vectors.json`.

mod scan;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::BodyDocumentRef;
use crate::geo::{GeoPoint, TripLocationSource};
use crate::trip::{TripNote, TripSectionKind, TripTransitMode};
use crate::trip_geo::estimate_route_haversine;

/// The most characters a place's label keeps.
pub const TRIP_PLACE_LABEL_MAX_CHARS: usize = 120;

/// The most places one note gives: what is past them is not read.
pub const TRIP_MAX_PLACES_PER_NOTE: usize = 200;

/// The types of the blocks of text a body's lines are, in the order the editor counts
/// them; a code block is counted and never read for places.
pub const TRIP_NOTE_LINE_TYPES: [&str; 4] = ["paragraph", "heading", "codeBlock", "detailsSummary"];

/// A place a note's body names, without the note.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct NotePlace {
    /// The place's number in its note, from 1, in reading order (①, ②, …).
    pub ordinal: u32,
    /// The line of the note it is on: the index, from 0, of its block of text among
    /// the body's blocks of text ([`TRIP_NOTE_LINE_TYPES`]) in document order.
    pub line: u32,
    /// What the place is called: the text of its link, the rest of its line, or the
    /// name a map link carries; empty if none says.
    pub label: String,
    /// The time its line starts with (`HH:MM`), if it does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time: Option<String>,
    /// Latitude in WGS84 degrees.
    pub lat: f64,
    /// Longitude in WGS84 degrees.
    pub lng: f64,
    /// What the place was read from.
    pub source: TripLocationSource,
    /// The map link it was read from, if it was one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

/// A place a note of a trip names, with the note.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TripNotePlace {
    /// The note it is named in.
    pub note_id: String,
    /// The section the note is.
    pub section_kind: TripSectionKind,
    /// The day of the note, if it is a day's with one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub day_date: Option<String>,
    /// The place as the note names it.
    #[serde(flatten)]
    pub place: NotePlace,
}

/// The offline estimate of the way from one place of a day to the next.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TripLeg {
    /// The place it starts at, by its number in the note.
    pub from_ordinal: u32,
    /// The place it ends at, by its number in the note.
    pub to_ordinal: u32,
    /// How the estimate takes it: on foot under 1.5 km, by air over 700 km, by road
    /// between.
    pub mode: TripTransitMode,
    /// Estimated distance in kilometers (one decimal).
    pub distance_km: f64,
    /// Estimated time in minutes.
    pub minutes: i32,
}

/// One day of a trip as its note's places make it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TripDaySummary {
    /// The note of the day.
    pub note_id: String,
    /// The day's date, if it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub day_date: Option<String>,
    /// The places the note names.
    pub place_count: u32,
    /// The legs between consecutive places, in order.
    pub legs: Vec<TripLeg>,
    /// The legs' distance together, in kilometers (one decimal).
    pub distance_km: f64,
    /// The legs' time together, in minutes.
    pub minutes: i32,
}

/// The places of a trip's notes and the days they make.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TripPlan {
    /// Every place of every note, note by note in the notes' order.
    pub places: Vec<TripNotePlace>,
    /// A summary of each day's note, in the notes' order.
    pub days: Vec<TripDaySummary>,
}

/// The places a note's body names, in reading order.
#[must_use]
pub fn extract_note_places(document: &impl BodyDocumentRef) -> Vec<NotePlace> {
    let mut lines = Vec::new();
    collect_lines(document.as_body_document(), &mut lines);
    let mut places = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        let Some(segments) = line else {
            continue;
        };
        let left = TRIP_MAX_PLACES_PER_NOTE - places.len();
        if left == 0 {
            break;
        }
        let line_index = u32::try_from(index).unwrap_or(u32::MAX);
        for found in scan::places_of_line(segments, left) {
            let ordinal = u32::try_from(places.len() + 1).unwrap_or(u32::MAX);
            places.push(NotePlace {
                ordinal,
                line: line_index,
                ..found
            });
        }
    }
    places
}

/// The places of `notes`, in their order, and a summary of each day's note.
#[must_use]
pub fn extract_trip_note_places(notes: &[TripNote]) -> TripPlan {
    let mut plan = TripPlan::default();
    for note in notes {
        let found = note
            .body
            .as_ref()
            .map_or_default(|body| extract_note_places(body.document()));
        if note.section_kind == TripSectionKind::Day {
            plan.days.push(day_summary(note, &found));
        }
        plan.places
            .extend(found.into_iter().map(|place| TripNotePlace {
                note_id: note.id.clone(),
                section_kind: note.section_kind,
                day_date: note.day_date.clone(),
                place,
            }));
    }
    plan
}

/// The way a leg of `straight_km` is estimated.
fn leg_mode(straight_km: f64) -> TripTransitMode {
    if straight_km < 1.5 {
        TripTransitMode::Walk
    } else if straight_km > 700.0 {
        TripTransitMode::Flight
    } else {
        TripTransitMode::Drive
    }
}

fn day_summary(note: &TripNote, places: &[NotePlace]) -> TripDaySummary {
    let legs: Vec<TripLeg> = places
        .windows(2)
        .map(|pair| {
            let from = GeoPoint {
                lat: pair[0].lat,
                lng: pair[0].lng,
            };
            let to = GeoPoint {
                lat: pair[1].lat,
                lng: pair[1].lng,
            };
            let mode = leg_mode(crate::trip_geo::haversine_km(from, to));
            let estimate = estimate_route_haversine(from, to, mode);
            TripLeg {
                from_ordinal: pair[0].ordinal,
                to_ordinal: pair[1].ordinal,
                mode,
                distance_km: estimate.distance_km,
                minutes: estimate.transit_minutes,
            }
        })
        .collect();
    let distance_km = (legs.iter().map(|leg| leg.distance_km).sum::<f64>() * 10.0).round() / 10.0;
    let minutes = legs
        .iter()
        .fold(0_i32, |total, leg| total.saturating_add(leg.minutes));
    TripDaySummary {
        note_id: note.id.clone(),
        day_date: note.day_date.clone(),
        place_count: u32::try_from(places.len()).unwrap_or(u32::MAX),
        legs,
        distance_km,
        minutes,
    }
}

/// One run of a line's text: its words, and the link they are of, if they are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Segment {
    pub(crate) text: String,
    pub(crate) href: Option<String>,
}

/// Pushes the lines below `node` in document order: the segments of each block of text,
/// and `None` for a code block, which counts as a line and names no place.
fn collect_lines(node: &Value, lines: &mut Vec<Option<Vec<Segment>>>) {
    let kind = node.get("type").and_then(Value::as_str).unwrap_or("");
    let children = node.get("content").and_then(Value::as_array);
    if kind == "codeBlock" {
        lines.push(None);
        return;
    }
    if TRIP_NOTE_LINE_TYPES.contains(&kind) {
        let mut segments = Vec::new();
        for child in children.into_iter().flatten() {
            push_inline(child, &mut segments);
        }
        lines.push(Some(segments));
        return;
    }
    for child in children.into_iter().flatten() {
        collect_lines(child, lines);
    }
}

/// The segment an inline node gives its line: its text with its link, and a break as a
/// space. A mention, a reference and a formula give nothing.
fn push_inline(node: &Value, segments: &mut Vec<Segment>) {
    match node.get("type").and_then(Value::as_str) {
        Some("text") => {
            let text = node.get("text").and_then(Value::as_str).unwrap_or("");
            let href = node
                .get("marks")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .find(|mark| mark.get("type").and_then(Value::as_str) == Some("link"))
                .and_then(|mark| mark.pointer("/attrs/href"))
                .and_then(Value::as_str)
                .map(str::to_owned);
            segments.push(Segment {
                text: text.to_owned(),
                href,
            });
        }
        Some("hardBreak") => segments.push(Segment {
            text: " ".to_owned(),
            href: None,
        }),
        _ => {}
    }
}

#[cfg(test)]
mod tests;
