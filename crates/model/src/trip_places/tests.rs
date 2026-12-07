use serde_json::{Value, json};

use super::*;
use crate::{Block, BlockType, Body, JsonMap, note_field_map};

/// The cases of `contracts/trip-place-vectors.json`.
fn vectors() -> Vec<Value> {
    let file = include_str!("../../../../contracts/trip-place-vectors.json");
    let parsed: Value = serde_json::from_str(file).expect("the vectors are JSON");
    parsed["cases"].as_array().expect("cases").clone()
}

#[test]
fn every_vector_reads_as_the_web_app_reads_it() {
    for case in vectors() {
        let name = case["name"].as_str().unwrap_or("");
        let found = extract_note_places(&case["body"]);
        let expected = case["places"].as_array().expect("places");
        assert_eq!(found.len(), expected.len(), "{name}: {found:?}");
        for (place, want) in found.iter().zip(expected) {
            assert_eq!(
                u64::from(place.ordinal),
                want["ordinal"].as_u64().unwrap_or(0),
                "{name}"
            );
            assert_eq!(
                u64::from(place.line),
                want["line"].as_u64().unwrap_or(0),
                "{name}"
            );
            assert_eq!(place.label, want["label"].as_str().unwrap_or(""), "{name}");
            assert_eq!(place.time.as_deref(), want["time"].as_str(), "{name}");
            assert_eq!(place.url.as_deref(), want["url"].as_str(), "{name}");
            assert_eq!(
                serde_json::to_value(place.source).expect("a source"),
                want["source"],
                "{name}"
            );
            for (got, key) in [(place.lat, "lat"), (place.lng, "lng")] {
                let wanted = want[key].as_f64().unwrap_or(f64::NAN);
                assert!(
                    (got - wanted).abs() < 1e-6,
                    "{name}: {key} {got} != {wanted}"
                );
            }
        }
    }
}

fn note(id: &str, fields: JsonMap, body: Value) -> TripNote {
    TripNote::from(Block {
        id: id.to_owned(),
        container_id: "trip".to_owned(),
        block_type: BlockType::Page,
        fields,
        body: Some(Body::from_stored(body)),
        ..Block::default()
    })
}

fn paragraphs(lines: &[&str]) -> Value {
    let content: Vec<Value> = lines
        .iter()
        .map(|line| json!({ "type": "paragraph", "content": [{ "type": "text", "text": line }] }))
        .collect();
    json!({ "type": "doc", "content": content })
}

#[test]
fn a_day_s_places_make_its_legs_and_plan_b_makes_none() {
    let day = note(
        "d1",
        note_field_map(TripSectionKind::Day, Some("2026-05-01")),
        paragraphs(&[
            "숙소 35.6812, 139.7671",
            "1 km away 35.6890, 139.7700",
            "Osaka 34.6937, 135.5023",
        ]),
    );
    let plan_b = note(
        "b",
        note_field_map(TripSectionKind::PlanB, None),
        paragraphs(&["35.0000, 135.0000", "36.0000, 136.0000"]),
    );
    let plan = extract_trip_note_places(&[day, plan_b]);
    assert_eq!(plan.places.len(), 5);
    assert_eq!(plan.places[3].section_kind, TripSectionKind::PlanB);
    assert_eq!(plan.days.len(), 1, "a day's note alone is a day");
    let summary = &plan.days[0];
    assert_eq!(summary.place_count, 3);
    assert_eq!(summary.legs.len(), 2);
    assert_eq!(summary.legs[0].mode, TripTransitMode::Walk);
    assert_eq!(summary.legs[1].mode, TripTransitMode::Drive);
    assert!(summary.distance_km > 400.0, "{summary:?}");
    assert_eq!(
        summary.minutes,
        summary.legs[0].minutes + summary.legs[1].minutes
    );
}

#[test]
fn a_note_gives_at_most_its_share_of_places() {
    let lines: Vec<String> = (0..TRIP_MAX_PLACES_PER_NOTE + 5)
        .map(|index| format!("{}.1234, 139.1234", 10 + index % 60))
        .collect();
    let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
    assert_eq!(
        extract_note_places(&paragraphs(&lines)).len(),
        TRIP_MAX_PLACES_PER_NOTE
    );
}
