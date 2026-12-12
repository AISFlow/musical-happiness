//! Offline geographic and calendar exports of a trip, made of the places its notes name
//! ([`fvoci_model::extract_trip_note_places`]):
//! - GPX 1.1 (`.gpx`): a `<wpt>` for each place and a `<trk>` for each day's route
//! - RFC 7946 `GeoJSON` (`.geojson`): a `Point` for each place, a `LineString` for each day
//! - RFC 5545 iCalendar (`.ics`): an all-day event for each dated day and a timed event
//!   for each place of it whose line starts with a time
//!
//! What the notes' editors typed is written to the notes first; no export makes an
//! outbound request.

use std::collections::HashMap;
use std::fmt::Write as _;

use fvoci_model::{
    CleanFilename, TripNote, TripNotePlace, TripPlan, TripSectionKind, extract_trip_note_places,
};
use serde_json::{Value, json};

use super::App;
use crate::auth::now_millis;
use crate::error::AppError;
use crate::permissions::ContainerPermission;

/// Denial text when exporting a trip without read access.
const EXPORT_READ_DENIED: &str = "access denied to export trip";

/// What an export is made of: the trip's title, its notes and their places.
pub(crate) struct ExportSource {
    pub(crate) title: String,
    pub(crate) notes: Vec<TripNote>,
    pub(crate) plan: TripPlan,
}

/// Which export of a trip.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TripExport {
    /// GPX 1.1.
    Gpx,
    /// RFC 7946 `GeoJSON`.
    GeoJson,
    /// RFC 5545 iCalendar.
    Ics,
}

impl App {
    /// Exports a trip as `kind` says, for a reader of it. Returns `(filename, body)`.
    ///
    /// # Errors
    ///
    /// Returns 403/404 if `user_id` cannot view the trip, or store errors.
    pub async fn export_trip(
        &self,
        container_id: &str,
        user_id: &str,
        kind: TripExport,
    ) -> Result<(String, String), AppError> {
        let source = self.export_source(container_id, user_id).await?;
        let stem = file_stem_of(&source.title, "trip");
        Ok(match kind {
            TripExport::Gpx => (format!("{stem}.gpx"), render_gpx(&source)),
            TripExport::GeoJson => (format!("{stem}.geojson"), render_geojson(&source)?),
            TripExport::Ics => {
                let stamp = format_utc_stamp(now_millis());
                (format!("{stem}.ics"), render_ics(&source, &stamp))
            }
        })
    }

    /// The trip read for an export, for a reader of it, with what its notes' editors
    /// typed written first.
    pub(crate) async fn export_source(
        &self,
        container_id: &str,
        user_id: &str,
    ) -> Result<ExportSource, AppError> {
        let on = self.reach(user_id, container_id).await?;
        let title = on
            .require(ContainerPermission::View, EXPORT_READ_DENIED)?
            .title
            .clone();
        self.write_container_bodies(container_id).await?;
        let read = self.store().read_trip(container_id).await?;
        let (notes, plan) = places_off_thread(read.notes).await?;
        Ok(ExportSource { title, notes, plan })
    }
}

/// The places of `notes` and their days ([`extract_trip_note_places`]), read on a
/// blocking thread: the notes' bodies are text their writers chose, up to 8 MiB each,
/// and are not read on a thread that serves requests. Gives the notes back with them.
///
/// # Errors
///
/// Returns an internal error if the thread that reads them panicked.
pub(crate) async fn places_off_thread(
    notes: Vec<TripNote>,
) -> Result<(Vec<TripNote>, TripPlan), AppError> {
    tokio::task::spawn_blocking(move || {
        let plan = extract_trip_note_places(&notes);
        (notes, plan)
    })
    .await
    .map_err(|error| AppError::internal(format_args!("reading a trip's places panicked: {error}")))
}

/// The name a place is shown by: its label, or its number in its note.
fn place_name(place: &TripNotePlace) -> String {
    if place.place.label.is_empty() {
        format!("#{}", place.place.ordinal)
    } else {
        place.place.label.clone()
    }
}

/// The name the note titled `title` of the section `section` (and the day `day`) goes
/// by in a file, which has no reader's language to name an untitled day in as the trip's
/// screen does: its title; else, for a day, its trip's title and its day
/// (`Jeju · 2026-07-10`), or its `place` among the trip's days where it has none
/// (`Jeju · #2`), either alone for a trip without a title; else its trip's title, or its
/// section (`overview`) for a trip without one. Never empty.
pub(crate) fn file_label(
    trip_title: &str,
    title: &str,
    section: TripSectionKind,
    day: Option<&str>,
    place: u32,
) -> String {
    if !title.trim().is_empty() {
        return title.to_owned();
    }
    let trip = trip_title.trim();
    let own = match section {
        TripSectionKind::Day => day.map_or_else(|| format!("#{place}"), str::to_owned),
        _ if !trip.is_empty() => return trip.to_owned(),
        section => section.as_str().to_owned(),
    };
    if trip.is_empty() {
        own
    } else {
        format!("{trip} · {own}")
    }
}

/// The name each note of `source` goes by in a file ([`file_label`]), by its id: each
/// resolved once, a day's place counted in the notes' order.
fn note_labels(source: &ExportSource) -> HashMap<&str, String> {
    let mut days = 0_u32;
    source
        .notes
        .iter()
        .map(|note| {
            if note.section_kind == TripSectionKind::Day {
                days += 1;
            }
            let day = note.day_date.as_deref();
            let label = file_label(&source.title, &note.title, note.section_kind, day, days);
            (note.id.as_str(), label)
        })
        .collect()
}

/// The label of the note `note_id` among `labels` ([`note_labels`]).
fn label_of<'l>(labels: &'l HashMap<&str, String>, note_id: &str) -> &'l str {
    labels.get(note_id).map_or("", String::as_str)
}

/// The places of each day's note, in the notes' order, with the note.
fn day_routes(source: &ExportSource) -> Vec<(&TripNote, Vec<&TripNotePlace>)> {
    source
        .notes
        .iter()
        .filter(|note| note.section_kind == TripSectionKind::Day)
        .map(|note| {
            let places = source
                .plan
                .places
                .iter()
                .filter(|place| place.note_id == note.id)
                .collect();
            (note, places)
        })
        .collect()
}

/// Renders GPX 1.1: a waypoint for every place and a track for each day of two or more.
#[must_use]
pub(crate) fn render_gpx(source: &ExportSource) -> String {
    let mut xml = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <gpx version=\"1.1\" creator=\"fvoci\" \
         xmlns=\"http://www.topografix.com/GPX/1/1\">\n  <metadata>\n    <name>",
    );
    push_xml_escaped(&mut xml, &source.title);
    xml.push_str("</name>\n  </metadata>\n");
    let labels = note_labels(source);
    for place in &source.plan.places {
        let (lat, lng) = (place.place.lat, place.place.lng);
        let _ = writeln!(xml, "  <wpt lat=\"{lat:.6}\" lon=\"{lng:.6}\">");
        xml.push_str("    <name>");
        push_xml_escaped(&mut xml, &place_name(place));
        xml.push_str("</name>\n    <desc>");
        let mut desc = label_of(&labels, &place.note_id).to_owned();
        if let Some(time) = &place.place.time {
            let _ = write!(desc, " {time}");
        }
        push_xml_escaped(&mut xml, desc.trim());
        xml.push_str("</desc>\n  </wpt>\n");
    }
    for (note, places) in day_routes(source) {
        if places.len() < 2 {
            continue;
        }
        xml.push_str("  <trk>\n    <name>");
        push_xml_escaped(
            &mut xml,
            note.day_date
                .as_deref()
                .unwrap_or_else(|| label_of(&labels, &note.id)),
        );
        xml.push_str("</name>\n    <trkseg>\n");
        for place in places {
            let (lat, lng) = (place.place.lat, place.place.lng);
            let _ = writeln!(xml, "      <trkpt lat=\"{lat:.6}\" lon=\"{lng:.6}\"/>");
        }
        xml.push_str("    </trkseg>\n  </trk>\n");
    }
    xml.push_str("</gpx>\n");
    xml
}

/// Renders an RFC 7946 `FeatureCollection`: `[lng, lat]` points and each day's route.
fn render_geojson(source: &ExportSource) -> Result<String, AppError> {
    let labels = note_labels(source);
    let mut features: Vec<Value> = source
        .plan
        .places
        .iter()
        .map(|place| {
            json!({
                "type": "Feature",
                "geometry": { "type": "Point", "coordinates": [place.place.lng, place.place.lat] },
                "properties": {
                    "noteId": place.note_id,
                    "noteTitle": label_of(&labels, &place.note_id),
                    "sectionKind": place.section_kind.as_str(),
                    "dayDate": place.day_date,
                    "ordinal": place.place.ordinal,
                    "name": place_name(place),
                    "time": place.place.time,
                    "url": place.place.url,
                },
            })
        })
        .collect();
    for (note, places) in day_routes(source) {
        if places.len() < 2 {
            continue;
        }
        let line: Vec<[f64; 2]> = places
            .iter()
            .map(|place| [place.place.lng, place.place.lat])
            .collect();
        features.push(json!({
            "type": "Feature",
            "geometry": { "type": "LineString", "coordinates": line },
            "properties": {
                "noteId": note.id,
                "noteTitle": label_of(&labels, &note.id),
                "dayDate": note.day_date,
            },
        }));
    }
    let collection = json!({
        "type": "FeatureCollection",
        "name": source.title,
        "features": features,
    });
    serde_json::to_string_pretty(&collection).map_err(AppError::internal)
}

/// Renders RFC 5545: an all-day event for each dated day's note, and a floating timed
/// event for each place of it whose line starts with a time.
pub(crate) fn render_ics(source: &ExportSource, dtstamp: &str) -> String {
    let mut out = String::new();
    for line in [
        "BEGIN:VCALENDAR",
        "VERSION:2.0",
        "PRODID:-//fvoci//trip//EN",
    ] {
        push_ics_line(&mut out, line);
    }
    push_ics_line(
        &mut out,
        &format!("X-WR-CALNAME:{}", escape_ics(&source.title)),
    );
    let labels = note_labels(source);
    for (note, places) in day_routes(source) {
        let Some(day) = note.day_date.as_deref().map(compact_date) else {
            continue;
        };
        push_ics_line(&mut out, "BEGIN:VEVENT");
        push_ics_line(&mut out, &format!("UID:trip-note-{}@fvoci", note.id));
        push_ics_line(&mut out, &format!("DTSTAMP:{dtstamp}"));
        push_ics_line(&mut out, &format!("DTSTART;VALUE=DATE:{day}"));
        let summary = escape_ics(label_of(&labels, &note.id));
        push_ics_line(&mut out, &format!("SUMMARY:{summary}"));
        push_ics_line(&mut out, "END:VEVENT");
        for place in places {
            let Some(time) = place.place.time.as_deref() else {
                continue;
            };
            let at = time.replace(':', "");
            push_ics_line(&mut out, "BEGIN:VEVENT");
            let uid = format!("UID:trip-place-{}-{}@fvoci", note.id, place.place.ordinal);
            push_ics_line(&mut out, &uid);
            push_ics_line(&mut out, &format!("DTSTAMP:{dtstamp}"));
            push_ics_line(&mut out, &format!("DTSTART:{day}T{at}00"));
            push_ics_line(
                &mut out,
                &format!("SUMMARY:{}", escape_ics(&place_name(place))),
            );
            let (lat, lng) = (place.place.lat, place.place.lng);
            push_ics_line(&mut out, &format!("GEO:{lat:.6};{lng:.6}"));
            push_ics_line(
                &mut out,
                &format!("LOCATION:{}", escape_ics(&place_name(place))),
            );
            push_ics_line(&mut out, "END:VEVENT");
        }
    }
    push_ics_line(&mut out, "END:VCALENDAR");
    out
}

/// `YYYY-MM-DD` as iCalendar writes a date.
fn compact_date(day: &str) -> String {
    day.replace('-', "")
}

fn push_xml_escaped(out: &mut String, text: &str) {
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c if c.is_control() && !matches!(c, '\t' | '\n' | '\r') => {}
            c => out.push(c),
        }
    }
}

fn escape_ics(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            ';' => out.push_str("\\;"),
            ',' => out.push_str("\\,"),
            '\n' => out.push_str("\\n"),
            '\r' => {}
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

/// Appends one RFC 5545 content line folded to <= 75 UTF-8 octets with CRLF endings.
fn push_ics_line(out: &mut String, line: &str) {
    const MAX_OCTETS: usize = 75;
    let mut rest = line;
    let mut first = true;
    while !rest.is_empty() {
        let limit = if first { MAX_OCTETS } else { MAX_OCTETS - 1 };
        if !first {
            out.push(' ');
        }
        if rest.len() <= limit {
            out.push_str(rest);
            out.push_str("\r\n");
            break;
        }
        let mut split = rest.floor_char_boundary(limit);
        if split == 0 {
            split = rest.chars().next().map_or(0, char::len_utf8);
        }
        out.push_str(&rest[..split]);
        out.push_str("\r\n");
        rest = &rest[split..];
        first = false;
    }
}

fn format_utc_stamp(millis: i64) -> String {
    let ts = jiff::Timestamp::from_millisecond(millis).unwrap_or(jiff::Timestamp::UNIX_EPOCH);
    let dt = jiff::tz::TimeZone::UTC.to_datetime(ts);
    format!(
        "{:04}{:02}{:02}T{:02}{:02}{:02}Z",
        dt.year(),
        dt.month(),
        dt.day(),
        dt.hour(),
        dt.minute(),
        dt.second()
    )
}

/// What the file of an export of a trip is named before its extension: the trip's title as
/// the name of a file ([`CleanFilename::from_title`]), `fallback` where nothing of it is left.
pub(super) fn file_stem_of(title: &str, fallback: &str) -> String {
    CleanFilename::from_title(title).map_or_else(|| fallback.to_owned(), CleanFilename::into_string)
}

#[cfg(test)]
mod tests;
