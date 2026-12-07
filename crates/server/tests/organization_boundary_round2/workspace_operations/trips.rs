//! Positive parity for all Trip container, organization geo settings, geo proxy,
//! offline export, `.xlsx` template, export, import and replace, and shared trip
//! public-link operations.

use reqwest::multipart::{Form, Part};
use serde_json::{Value, json};

use super::Case;

pub(super) async fn exercise(case: &mut Case) {
    case.run("getOrgGeoSettings", &[], json!({})).await;
    case.run("putOrgGeoSettings", &[], json!({"enabled": true}))
        .await;

    let title = format!("{} roadtrip", case.label);
    let made = case
        .run(
            "createTrip",
            &[],
            json!({"visibility": "private", "title": title}),
        )
        .await
        .value();
    let trip = case.remember(&made, "id");
    let at_trip = &[("tripId", trip.as_str())];
    case.present("listTrips", &[], &trip).await;
    case.run(
        "putTripSettings",
        at_trip,
        json!({
            "startDate": "2026-07-10",
            "endDate": "2026-07-12",
            "homeCurrency": "KRW",
            "defaultTripCurrency": "USD",
            "exchangeRates": {"USD": 1380.0},
            "budgetHomeMinor": 500_000,
            "allowExternalGeo": true
        }),
    )
    .await;

    let traveler = exercise_travelers(case, &trip).await;
    let note = exercise_notes(case, &trip).await;
    exercise_note_comments(case, &trip, &note).await;
    exercise_note_versions(case, &trip, &note).await;
    exercise_expenses(case, &trip, &traveler).await;
    exercise_geo_exports_and_shared(case, &trip).await;
    exercise_xlsx(case, &trip).await;

    case.run("deleteOrgGeoSettings", &[], json!({})).await;
}

async fn exercise_travelers(case: &mut Case, trip: &str) -> String {
    let at_trip = &[("tripId", trip)];
    let first = case
        .run(
            "createTripTraveler",
            at_trip,
            json!({"name": format!("{} Alice", case.label), "role": "driver"}),
        )
        .await
        .value();
    let keep_id = case.remember(&first, "id");
    let second = case
        .run(
            "createTripTraveler",
            at_trip,
            json!({"name": format!("{} Bob", case.label), "role": "guest"}),
        )
        .await
        .value();
    let drop_id = case.remember(&second, "id");
    case.present("listTripTravelers", at_trip, &keep_id).await;
    let at_drop = &[("tripId", trip), ("travelerId", drop_id.as_str())];
    case.run("patchTripTraveler", at_drop, json!({"role": "navigator"}))
        .await;
    case.run("deleteTripTraveler", at_drop, json!({})).await;
    keep_id
}

/// A day's note written with a place line, one more added and deleted; the day's note
/// is the one the comments and versions are on.
async fn exercise_notes(case: &mut Case, trip: &str) -> String {
    let at_trip = &[("tripId", trip)];
    let day = case
        .run(
            "createTripNote",
            at_trip,
            json!({"title": format!("{} canyon day", case.label), "dayDate": "2026-07-10"}),
        )
        .await
        .value();
    let note = case.remember(&day, "id");
    let of_note = &[("tripId", trip), ("noteId", note.as_str())];
    case.present("getTripNote", of_note, &note).await;
    case.run(
        "patchTripNote",
        of_note,
        json!({
            "readAt": day["updatedAt"],
            "body": lines(&format!("09:00 {} Mather Point 36.1069, -112.1129", case.label)),
        }),
    )
    .await;
    let extra = case
        .run(
            "createTripNote",
            at_trip,
            json!({"title": format!("{} rainy day", case.label), "sectionKind": "plan_b"}),
        )
        .await
        .value();
    let extra = case.remember(&extra, "id");
    case.run(
        "deleteTripNote",
        &[("tripId", trip), ("noteId", extra.as_str())],
        json!({}),
    )
    .await;
    note
}

/// A comment on the note: written, listed, changed, its versions read, deleted and
/// brought back.
async fn exercise_note_comments(case: &mut Case, trip: &str, note: &str) {
    let of_note = &[("tripId", trip), ("noteId", note)];
    let body = lines(&format!("secret {} comment", case.label));
    let made = case
        .run("createTripNoteComment", of_note, json!({ "body": body }))
        .await
        .value();
    let comment = case.remember(&made, "id");
    case.present("getTripNoteComments", of_note, &comment).await;
    let of_comment = &[
        ("tripId", trip),
        ("noteId", note),
        ("commentId", comment.as_str()),
    ];
    let change = json!({"body": lines("changed comment"), "readAt": made["updatedAt"]});
    case.run("patchTripNoteComment", of_comment, change).await;
    case.run("getTripNoteCommentVersions", of_comment, json!({}))
        .await;
    case.run("deleteTripNoteComment", of_comment, json!({}))
        .await;
    case.run("restoreTripNoteComment", of_comment, json!({}))
        .await;
}

/// The versions of the note's body: two more written, listed, the older read and gone
/// back to, which writes it to the note again.
async fn exercise_note_versions(case: &mut Case, trip: &str, note: &str) {
    let of_note = &[("tripId", trip), ("noteId", note)];
    let mut read_at = Value::Null;
    for said in ["first", "second"] {
        if read_at.is_null() {
            let trip_read = case
                .present("getTrip", &[("tripId", trip)], note)
                .await
                .value();
            read_at = trip_read["notes"]
                .as_array()
                .and_then(|notes| notes.iter().find(|n| n["id"] == note))
                .map(|n| n["updatedAt"].clone())
                .expect("the note in the trip");
        }
        let written = case
            .run(
                "patchTripNote",
                of_note,
                json!({"readAt": read_at, "body": lines(&format!("secret {} {said} body 36.1069, -112.1129", case.label))}),
            )
            .await
            .value();
        read_at = written["updatedAt"].clone();
    }
    let listed = case
        .run("getTripNoteBodyVersions", of_note, json!({}))
        .await
        .value();
    let version = listed[1]["version"]
        .as_i64()
        .expect("an older version")
        .to_string();
    let of_version = &[
        ("tripId", trip),
        ("noteId", note),
        ("version", version.as_str()),
    ];
    case.run("getTripNoteBodyVersion", of_version, json!({}))
        .await;
    case.run("restoreTripNoteBodyVersion", of_version, json!({}))
        .await;
    case.run("keepTripNoteBodyVersion", of_note, json!({}))
        .await;
}

/// A note body of one paragraph.
fn lines(text: &str) -> Value {
    json!({"type": "doc", "content": [{"type": "paragraph", "content": [
        {"type": "text", "text": text}]}]})
}

async fn exercise_expenses(case: &mut Case, trip: &str, traveler_id: &str) {
    let at_trip = &[("tripId", trip)];
    let e1 = case
        .run(
            "createTripExpense",
            at_trip,
            json!({
                "title": format!("{} Dinner", case.label),
                "expenseDate": "2026-07-10",
                "category": "food",
                "currency": "USD",
                "amountMinor": 4000,
                "paidByTravelerId": traveler_id,
                "splitMode": "all_active_on_date"
            }),
        )
        .await
        .value();
    let exp1 = case.remember(&e1, "id");
    let e2 = case
        .run(
            "createTripExpense",
            at_trip,
            json!({
                "expenseDate": "2026-07-10",
                "title": format!("{} Snacks", case.label),
                "currency": "USD",
                "amountMinor": 1000
            }),
        )
        .await
        .value();
    let exp2 = case.remember(&e2, "id");
    case.present("listTripExpenses", at_trip, &exp1).await;
    let at_expense = &[("tripId", trip), ("expenseId", exp2.as_str())];
    case.run("patchTripExpense", at_expense, json!({"amountMinor": 1200}))
        .await;
    case.run("getTripSettlement", at_trip, json!({})).await;
    case.run("deleteTripExpense", at_expense, json!({})).await;
}

async fn exercise_geo_exports_and_shared(case: &mut Case, trip: &str) {
    let at_trip = &[("tripId", trip)];
    case.present("getTrip", at_trip, trip).await;
    case.run(
        "parseTripLocation",
        at_trip,
        json!({"text": "36.1069, -112.1129"}),
    )
    .await;
    case.run(
        "searchTripPlaces",
        at_trip,
        json!({"query": "Mather Point"}),
    )
    .await;
    case.run(
        "computeTripRoute",
        at_trip,
        json!({
            "origin": {"lat": 36.1069, "lng": -112.1129},
            "destination": {"lat": 36.2, "lng": -112.2},
            "transitMode": "drive"
        }),
    )
    .await;
    case.run("getTripStaticMap", at_trip, json!({})).await;
    case.run("exportTripGpx", at_trip, json!({})).await;
    case.run("exportTripGeoJson", at_trip, json!({})).await;
    case.run("exportTripIcs", at_trip, json!({})).await;

    let at_container = &[("containerId", trip)];
    let sharing = case
        .run("setPublicLink", at_container, json!({"enabled": true}))
        .await
        .value();
    let token = sharing["token"].as_str().expect("trip read token");
    let request = super::with_query(
        case.request("getSharedTrip", at_container),
        "readToken",
        token,
    );
    let shared = case.send("getSharedTrip", request).await;
    assert!(
        shared.text().contains(trip),
        "getSharedTrip returns the shared trip"
    );
    assert!(
        !shared.text().contains(&case.user),
        "getSharedTrip hides user IDs"
    );
    assert!(
        !shared.text().contains(&case.workspace),
        "getSharedTrip hides workspace IDs"
    );
}

/// The template downloaded and read into a new trip; the trip exported and written
/// back over itself.
async fn exercise_xlsx(case: &mut Case, trip: &str) {
    let template = case.run("downloadTripTemplateXlsx", &[], json!({})).await;
    let form = Form::new()
        .part(
            "file",
            Part::bytes(template.body.to_vec()).file_name("template.xlsx"),
        )
        .text("title", format!("{} imported", case.label));
    let req = case.request("importTripXlsx", &[]).multipart(form);
    let imported = case.send("importTripXlsx", req).await.value();
    case.remember(&imported["container"], "id");

    let at_trip = &[("tripId", trip)];
    let exported = case.run("exportTripXlsx", at_trip, json!({})).await;
    let form = Form::new().part(
        "file",
        Part::bytes(exported.body.to_vec()).file_name("trip.xlsx"),
    );
    let req = case.request("replaceTripFromXlsx", at_trip).multipart(form);
    case.send("replaceTripFromXlsx", req).await;
}
