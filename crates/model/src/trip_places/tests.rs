use std::fmt::Write as _;

use serde_json::{Value, json};

use super::*;
use crate::{Block, BlockType, Body, BodyDocument, JsonMap, note_field_map};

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
        let found = extract_note_places(&BodyDocument(case["body"].clone()));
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

fn note(id: &str, fields: JsonMap, body: BodyDocument) -> TripNote {
    TripNote::from(Block {
        id: id.to_owned(),
        container_id: "trip".to_owned(),
        block_type: BlockType::Page,
        fields,
        body: Some(Body::from_stored(body)),
        ..Block::default()
    })
}

fn paragraphs(lines: &[&str]) -> BodyDocument {
    let content: Vec<Value> = lines
        .iter()
        .map(|line| json!({ "type": "paragraph", "content": [{ "type": "text", "text": line }] }))
        .collect();
    BodyDocument(json!({ "type": "doc", "content": content }))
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

#[test]
fn a_line_of_a_hundred_thousand_pairs_is_read_up_to_its_share_and_no_further() {
    let line = (0..100_000).fold(String::new(), |mut line, index| {
        let _ = write!(line, "{}.{:04}, 139.1234 ", 10 + index % 60, index % 10_000);
        line
    });
    let started = std::time::Instant::now();
    let places = extract_note_places(&paragraphs(&[&line]));
    let took = started.elapsed();
    assert_eq!(places.len(), TRIP_MAX_PLACES_PER_NOTE);
    let ordinals: Vec<u32> = places.iter().map(|place| place.ordinal).collect();
    let first_200: Vec<u32> = (1..=200).collect();
    assert_eq!(ordinals, first_200);
    // The first pairs of the line, in its order.
    assert!((places[0].lat - 10.0).abs() < 1e-9, "{:?}", places[0]);
    assert!((places[199].lat - (10.0 + 199.0 % 60.0 + 0.0199)).abs() < 1e-9);
    // Read to the end, a line of n pairs took n² looks at the pairs taken before.
    assert!(
        took < std::time::Duration::from_secs(10),
        "{took:?} for {} bytes",
        line.len()
    );
}

/// Lines where every kind of place overlaps another: a URL holding coordinates, DMS
/// written right after decimals, decimals chained with commas, a link among them.
fn crowded_lines() -> Vec<Vec<Segment>> {
    let plain = |text: &str| Segment {
        text: text.to_owned(),
        href: None,
    };
    let repeated = "09:00 35.6812, 139.7671°12'N 45°30'E https://www.google.com/maps/@35.1234,139.5678,15z \
                    1.234, 2.345, 3.456, 4.567 http://example.com/12.345,67.891 48°51'24\"N, 2°21'08\"E ";
    vec![
        vec![plain(&repeated.repeat(7))],
        vec![
            plain(&repeated.repeat(3)),
            Segment {
                text: "Tower".to_owned(),
                href: Some("https://maps.google.com/?q=35.6586,139.7454".to_owned()),
            },
            plain(&repeated.repeat(3)),
        ],
    ]
}

#[test]
fn a_line_read_up_to_a_number_of_places_gives_the_first_of_those_read_whole() {
    let key = |place: &NotePlace| {
        (
            place.lat.to_bits(),
            place.lng.to_bits(),
            place.source,
            place.url.clone(),
        )
    };
    for line in crowded_lines() {
        let whole = scan::places_of_line(&line, usize::MAX);
        assert!(whole.len() > 20, "{whole:?}");
        for source in [
            TripLocationSource::GoogleMapsUrl,
            TripLocationSource::DmsCoords,
            TripLocationSource::DecimalCoords,
        ] {
            assert!(
                whole.iter().any(|place| place.source == source),
                "{source:?}: {whole:?}"
            );
        }
        for limit in 0..=whole.len() + 1 {
            let read: Vec<_> = scan::places_of_line(&line, limit).iter().map(key).collect();
            let first: Vec<_> = whole.iter().take(limit).map(key).collect();
            assert_eq!(read, first, "limit {limit}");
        }
    }
}

#[test]
fn a_span_is_one_place_of_the_kind_that_comes_first() {
    let line = [Segment {
        text: "https://www.google.com/maps/@35.1234,139.5678,15z 1.2345, 48.857°N 2.351°E \
               1.234, 2.345, 3.456"
            .to_owned(),
        href: None,
    }];
    let found: Vec<(TripLocationSource, f64)> = scan::places_of_line(&line, usize::MAX)
        .iter()
        .map(|place| (place.source, place.lat))
        .collect();
    // The URL's numbers are the URL's; the DMS pair takes `48.857`, which leaves
    // `1.2345, 48.857` no pair; of the chained decimals the first two pair.
    assert_eq!(
        found,
        [
            (TripLocationSource::GoogleMapsUrl, 35.1234),
            (TripLocationSource::DmsCoords, 48.857),
            (TripLocationSource::DecimalCoords, 1.234),
        ]
    );
}

/// The line that crosses the cap is read up to it: a place it leaves unread is words of
/// the label of those it gives. `apps/web/tests/logic/trip-places.test.ts` holds the web
/// app to the same label.
#[test]
fn the_line_that_crosses_the_cap_keeps_its_unread_places_in_its_label() {
    let first = (0..199).fold(String::new(), |mut line, index| {
        let _ = write!(line, "{}.{:04}, 1.0001 ", 10 + index % 60, index);
        line
    });
    let places = extract_note_places(&paragraphs(&[
        &first,
        "12:30 Lunch 37.5665, 126.9780 then 37.5512, 126.9882",
    ]));
    assert_eq!(places.len(), TRIP_MAX_PLACES_PER_NOTE);
    let last = &places[199];
    assert_eq!(last.line, 1);
    assert!(
        (last.lat - 37.5665).abs() < 1e-9 && (last.lng - 126.978).abs() < 1e-9,
        "{last:?}"
    );
    assert_eq!(last.label, "Lunch then 37.5512, 126.9882");
    assert_eq!(last.time.as_deref(), Some("12:30"));
}
