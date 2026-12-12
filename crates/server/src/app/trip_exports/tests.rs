use fvoci_model::{Block, BlockType, Body, TripNote, TripSectionKind, note_field_map};
use serde_json::{Value, json};

use super::*;

fn note(id: &str, section: TripSectionKind, day: Option<&str>, lines: &[&str]) -> TripNote {
    let content: Vec<Value> = lines
        .iter()
        .map(|line| json!({ "type": "paragraph", "content": [{ "type": "text", "text": line }] }))
        .collect();
    TripNote::from(Block {
        id: id.to_owned(),
        container_id: "trip".to_owned(),
        block_type: BlockType::Page,
        title: format!("Note {id}"),
        fields: note_field_map(section, day),
        body: Some(Body::from_stored(
            json!({ "type": "doc", "content": content }),
        )),
        ..Block::default()
    })
}

fn source() -> ExportSource {
    let notes = vec![
        note(
            "d1",
            TripSectionKind::Day,
            Some("2026-07-10"),
            &[
                "09:00 Grand Canyon & Rim 36.0617, -112.1079",
                "Lodge, AZ 36.0571, -112.1419",
            ],
        ),
        note(
            "p1",
            TripSectionKind::PlanB,
            None,
            &["Backup 36.1000, -112.2000"],
        ),
    ];
    let plan = extract_trip_note_places(&notes);
    ExportSource {
        title: "Southwest <Trip>".to_owned(),
        notes,
        plan,
    }
}

#[test]
fn gpx_geojson_and_ics_are_made_of_the_notes_places() {
    let source = source();
    let gpx = render_gpx(&source);
    assert!(gpx.contains("Southwest &lt;Trip&gt;"), "XML escaped: {gpx}");
    assert!(gpx.contains("Grand Canyon &amp; Rim"), "label escaped");
    assert!(gpx.contains("lat=\"36.061700\" lon=\"-112.107900\""), "wpt");
    assert_eq!(gpx.matches("<wpt ").count(), 3, "every place");
    assert_eq!(gpx.matches("<trk>").count(), 1, "a track for the day only");

    let geojson: Value =
        serde_json::from_str(&render_geojson(&source).expect("geojson")).expect("valid JSON");
    assert_eq!(geojson["type"], "FeatureCollection");
    let first = &geojson["features"][0];
    assert_eq!(first["geometry"]["coordinates"][0], -112.1079, "lng first");
    assert_eq!(first["properties"]["time"], "09:00");
    assert_eq!(first["properties"]["ordinal"], 1);
    assert_eq!(geojson["features"][3]["geometry"]["type"], "LineString");

    let ics = render_ics(&source, "20260701T000000Z");
    assert!(ics.contains("DTSTART;VALUE=DATE:20260710\r\n"), "{ics}");
    assert!(ics.contains("DTSTART:20260710T090000\r\n"), "a timed place");
    assert!(ics.contains("GEO:36.061700;-112.107900\r\n"));
    assert!(ics.contains("UID:trip-place-d1-1@fvoci\r\n"));
    assert!(
        !ics.contains("trip-place-d1-2"),
        "a place without a time is no event"
    );
    assert!(!ics.contains("trip-note-p1"), "Plan B is no day");
}

#[test]
fn a_label_cannot_add_a_calendar_property() {
    let notes = vec![note(
        "d1",
        TripSectionKind::Day,
        Some("2026-07-10"),
        &["10:00 Cafe;X-EVIL:1,\r\nBEGIN:VEVENT 36.0617, -112.1079"],
    )];
    let plan = extract_trip_note_places(&notes);
    let ics = render_ics(
        &ExportSource {
            title: "T".to_owned(),
            notes,
            plan,
        },
        "20260701T000000Z",
    );
    assert!(
        ics.contains("SUMMARY:Cafe\\;X-EVIL:1\\, BEGIN:VEVENT\r\n"),
        "{ics}"
    );
    assert!(!ics.contains("\r\nX-EVIL"), "no injected property");
    assert_eq!(ics.matches("\r\nBEGIN:VEVENT\r\n").count(), 2, "{ics}");
}

/// A trip titled `title` of two untitled days, a dated one and one without a day, each
/// with a route, and an untitled overview with a place.
fn untitled_days(title: &str) -> ExportSource {
    let mut day = note(
        "d1",
        TripSectionKind::Day,
        Some("2026-07-10"),
        &["09:00 Rim 36.0617, -112.1079", "Lodge 36.0571, -112.1419"],
    );
    day.title.clear();
    let mut undated = day.clone();
    undated.id = "d2".to_owned();
    undated.day_date = None;
    let mut overview = note(
        "o1",
        TripSectionKind::Overview,
        None,
        &["Inn 36.1000, -112.2000"],
    );
    overview.title.clear();
    let notes = vec![overview, day, undated];
    let plan = extract_trip_note_places(&notes);
    ExportSource {
        title: title.to_owned(),
        notes,
        plan,
    }
}

/// What each export names the notes of `source` by: the dated day's event, the
/// waypoints' descriptions, the undated day's track, and the `GeoJSON`'s note titles.
fn names_in(source: &ExportSource) -> (Vec<String>, Vec<String>, Vec<String>, Vec<String>) {
    let ics = render_ics(source, "20260701T000000Z");
    let summaries = ics
        .split("\r\n")
        .filter_map(|line| line.strip_prefix("SUMMARY:"))
        .filter(|name| !["Rim", "Lodge"].contains(name))
        .map(str::to_owned)
        .collect();
    let gpx = render_gpx(source);
    let between = |text: &str, open: &str, close: &str| -> Vec<String> {
        text.split(open)
            .skip(1)
            .filter_map(|rest| rest.split(close).next())
            .map(str::to_owned)
            .collect()
    };
    let descriptions = between(&gpx, "<desc>", "</desc>");
    let tracks = between(&gpx, "<trk>\n    <name>", "</name>");
    let geojson: Value =
        serde_json::from_str(&render_geojson(source).expect("geojson")).expect("valid JSON");
    let titles = geojson["features"]
        .as_array()
        .expect("features")
        .iter()
        .map(|feature| {
            feature["properties"]["noteTitle"]
                .as_str()
                .unwrap_or("?")
                .to_owned()
        })
        .collect();
    (summaries, descriptions, tracks, titles)
}

#[test]
fn a_day_without_a_title_is_named_in_a_file_by_its_trip_and_its_day() {
    let (summaries, descriptions, tracks, titles) = names_in(&untitled_days("Jeju"));
    assert_eq!(summaries, ["Jeju · 2026-07-10"]);
    assert_eq!(
        descriptions,
        [
            "Jeju",
            "Jeju · 2026-07-10 09:00",
            "Jeju · 2026-07-10",
            "Jeju · #2 09:00",
            "Jeju · #2"
        ]
    );
    assert_eq!(tracks, ["2026-07-10", "Jeju · #2"]);
    assert_eq!(
        titles,
        [
            "Jeju",
            "Jeju · 2026-07-10",
            "Jeju · 2026-07-10",
            "Jeju · #2",
            "Jeju · #2",
            "Jeju · 2026-07-10",
            "Jeju · #2"
        ]
    );
}

#[test]
fn a_day_of_an_untitled_trip_is_named_in_a_file_by_its_day_alone() {
    let (summaries, descriptions, tracks, titles) = names_in(&untitled_days(" "));
    assert_eq!(summaries, ["2026-07-10"]);
    assert_eq!(
        descriptions,
        [
            "overview",
            "2026-07-10 09:00",
            "2026-07-10",
            "#2 09:00",
            "#2"
        ]
    );
    assert_eq!(tracks, ["2026-07-10", "#2"]);
    assert_eq!(
        titles,
        [
            "overview",
            "2026-07-10",
            "2026-07-10",
            "#2",
            "#2",
            "2026-07-10",
            "#2"
        ]
    );
}

#[test]
fn an_export_is_named_by_its_trips_title() {
    assert_eq!(
        file_stem_of("제주 / 여행: 3일?", "trip"),
        "제주 _ 여행: 3일?"
    );
    assert_eq!(file_stem_of(" \u{200B} ", "trip"), "trip");
    assert_eq!(file_stem_of("..", "trip"), "trip");
}
