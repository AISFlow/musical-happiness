//! What the trip tools of the MCP server leave out and refuse: the pages of the trips
//! and of the expenses, the text and the places past what an answer holds, a note, a
//! traveler and a currency that are not the trip's or not known, and the writes of a
//! viewer.

use fvoci_model::Container;
use serde_json::{Value, json};

use super::expansion::{join_another_org, rpc_code};
use super::records::seed;
use super::trips::{Trip, a_trip, day_note};
use crate::api_tokens::agent_writing;
use crate::common::{Client, Setup, TEST_WORKSPACE_ID, TEST_WS, TestServer, UNKNOWN_ID};
use crate::mcp::{agent_of, called, refused};

/// The text one answer holds.
const TEXT_BYTES: usize = 32 * 1024;

/// How much of it is kept for the places of a trip.
const PLACES_BYTES: usize = 8 * 1024;

async fn trip_titled(client: &Client, workspace: &str, title: &str) -> String {
    let made: Container = client
        .post(
            &format!("{workspace}/trips"),
            &json!({"visibility": "private", "title": title}),
        )
        .await
        .created_json();
    made.id
}

async fn traveler_of(client: &Client, trip: &str) -> String {
    let row: Value = client
        .post(
            &format!("{trip}/travelers"),
            &json!({"name": "Elsewhere", "sortOrder": 1}),
        )
        .await
        .created_json();
    row["id"].as_str().expect("a traveler").to_owned()
}

/// Writes `markdown` as the body of the note of the day `date`; what the tool answers.
async fn write_day(agent: &Client, trip: &Trip, date: &str, markdown: &str) -> Value {
    let read = called(agent, "get_trip", &trip.with(&json!({"compact": true}))).await;
    let note = day_note(&read, date);
    let whole = json!({"noteId": note["id"], "bodyMarkdown": markdown,
                       "readAt": note["updatedAt"]});
    called(agent, "save_trip_note", &trip.with(&whole)).await
}

/// The bytes of every text of the places of `trip`.
fn text_of_places(trip: &Value) -> usize {
    ["noteId", "dayDate", "label", "time", "url"]
        .into_iter()
        .map(|member| text_of(trip, "places", member))
        .sum()
}

/// The bytes of the member `member` of each of the list `list` of `trip`.
fn text_of(trip: &Value, list: &str, member: &str) -> usize {
    trip[list]
        .as_array()
        .expect("a list")
        .iter()
        .filter_map(|item| item[member].as_str())
        .map(str::len)
        .sum()
}

#[tokio::test]
async fn trips_are_listed_as_many_as_asked_for_and_told_of_more() {
    let ts = Setup::native().start().await.init_basic().await;
    let first = a_trip(&ts).await;
    let mut made = vec![first.id.clone()];
    for title in ["Busan", "Jeju"] {
        made.push(trip_titled(&ts.client, TEST_WS, title).await);
    }
    let agent = agent_of(&ts, &ts.client, "read", &[TEST_WORKSPACE_ID]).await;
    let page = async |more: Value| {
        let mut arguments = json!({"workspaceId": TEST_WORKSPACE_ID});
        arguments
            .as_object_mut()
            .expect("an object")
            .extend(more.as_object().expect("an object").clone());
        called(&agent, "list_trips", &arguments).await
    };
    let mut listed = Vec::new();
    for (number, trips, more) in [(1, 2, true), (2, 1, false), (3, 0, false)] {
        let answer = page(json!({"limit": 2, "page": number})).await;
        let ids = answer["trips"].as_array().expect("trips");
        assert_eq!(ids.len(), trips, "page {number}: {answer}");
        assert_eq!(
            (&answer["hasMore"], &answer["page"]),
            (&json!(more), &json!(number)),
            "{answer}"
        );
        listed.extend(
            ids.iter()
                .map(|trip| trip["id"].as_str().map(str::to_owned)),
        );
    }
    listed.sort();
    made.sort();
    assert_eq!(
        listed,
        made.into_iter().map(Some).collect::<Vec<_>>(),
        "each trip once"
    );
    let full = page(json!({"limit": 3})).await;
    assert_eq!(full["hasMore"], false, "as many as there are: {full}");
    for wrong in [
        json!({"limit": 0}),
        json!({"limit": 51}),
        json!({"page": 0}),
    ] {
        let mut arguments = wrong.clone();
        arguments["workspaceId"] = json!(TEST_WORKSPACE_ID);
        let code = rpc_code(&agent, "list_trips", &arguments).await;
        assert_eq!(code, -32602, "{wrong}");
    }
    ts.teardown().await;
}

#[tokio::test]
async fn a_note_that_is_not_the_trips_is_not_found() {
    let ts = Setup::native().start().await.init_basic().await;
    let trip = a_trip(&ts).await;
    let other = a_trip(&ts).await;
    let agent = agent_of(&ts, &ts.client, "read", &[TEST_WORKSPACE_ID]).await;
    let theirs = called(&agent, "get_trip", &other.with(&json!({"compact": true}))).await;
    let elsewhere = day_note(&theirs, "2026-07-10")["id"].clone();
    for note in [json!(UNKNOWN_ID), json!("no-id"), elsewhere] {
        for compact in [false, true] {
            let asked = trip.with(&json!({"noteId": note, "compact": compact}));
            let problem = refused(&agent, "get_trip", &asked).await;
            assert_eq!(problem["status"], 404, "{asked}: {problem}");
        }
    }
    ts.teardown().await;
}

#[tokio::test]
async fn a_trip_says_which_text_did_not_fit() {
    let ts = Setup::native().start().await.init_basic().await;
    let trip = a_trip(&ts).await;
    let agent = agent_writing(&ts, &ts.client).await;
    // Three bytes a character: 24,000 of the 24,576 the bodies have.
    let long = "가".repeat(8000);
    for date in ["2026-07-10", "2026-07-11"] {
        let saved = write_day(&agent, &trip, date, &long).await;
        assert_eq!(saved["bodyTruncated"], false, "{date}");
    }
    for title in ["Dinner", "Lunch", "Tea"] {
        let paid = json!({"title": title, "date": "2026-07-10", "amount": 1,
                          "notes": "나".repeat(1000)});
        called(&agent, "save_trip_expense", &trip.with(&paid)).await;
    }

    let read = called(&agent, "get_trip", &trip.with(&json!({}))).await;
    let (first, second) = (day_note(&read, "2026-07-10"), day_note(&read, "2026-07-11"));
    assert_eq!(first["bodyTruncated"], false);
    assert_eq!(second["bodyTruncated"], true);
    let cut = second["bodyMarkdown"].as_str().expect("a body");
    assert!(!cut.is_empty() && long.starts_with(cut), "a part of it");
    // The bodies took theirs; the expenses have what the places, of which there are none,
    // left: 8,192 bytes for 9,000.
    assert_eq!(text_of(&read, "notes", "bodyMarkdown"), PLACES_BYTES * 3);
    let cut: Vec<_> = (0..3)
        .map(|at| &read["expenses"][at]["notesTruncated"])
        .collect();
    assert_eq!(cut, [&json!(false), &json!(false), &json!(true)]);
    let given = text_of(&read, "notes", "bodyMarkdown") + text_of(&read, "expenses", "notes");
    assert!(
        (TEXT_BYTES - 3..=TEXT_BYTES).contains(&given),
        "{given} bytes of text"
    );

    // Without the bodies there is room for the notes of the expenses, and one note alone
    // is read whole.
    let compact = called(&agent, "get_trip", &trip.with(&json!({"compact": true}))).await;
    assert!(
        day_note(&compact, "2026-07-11")
            .get("bodyTruncated")
            .is_none()
    );
    let expense = &compact["expenses"][0];
    assert_eq!(expense["notes"], "나".repeat(1000));
    assert_eq!(expense["notesTruncated"], false);
    let alone = trip.with(&json!({"noteId": second["id"]}));
    let alone = called(&agent, "get_trip", &alone).await;
    assert_eq!(alone["notes"][0]["bodyMarkdown"], long);
    assert_eq!(alone["notes"][0]["bodyTruncated"], false);

    let longer = write_day(&agent, &trip, "2026-07-12", &"다".repeat(11_000)).await;
    assert_eq!(longer["bodyTruncated"], true);
    assert_eq!(
        longer["bodyMarkdown"].as_str().map(str::len),
        Some(TEXT_BYTES / 3 * 3)
    );
    let alone = trip.with(&json!({"noteId": longer["id"]}));
    let alone = called(&agent, "get_trip", &alone).await;
    assert_eq!(
        alone["notes"][0]["bodyMarkdown"], longer["bodyMarkdown"],
        "a note alone has what its places leave"
    );
    ts.teardown().await;
}

#[tokio::test]
async fn the_places_of_a_trip_are_the_first_that_fit_beside_its_bodies() {
    let ts = Setup::native().start().await.init_basic().await;
    let trip = a_trip(&ts).await;
    let agent = agent_writing(&ts, &ts.client).await;
    // Bare addresses of about 430 bytes, which no label shortens.
    let address = |place: usize| {
        let name = format!("P{place}-{}", "x".repeat(360));
        format!("https://www.google.com/maps/place/{name}/@37.5512,126.9882,17z")
    };
    let addresses: Vec<_> = (0..100).map(address).collect();
    write_day(&agent, &trip, "2026-07-10", &addresses.join("\n\n")).await;
    write_day(&agent, &trip, "2026-07-11", "37.5512, 126.9882").await;
    let paid = json!({"title": "Dinner", "date": "2026-07-10", "amount": 1,
                      "notes": "나".repeat(1000)});
    called(&agent, "save_trip_expense", &trip.with(&paid)).await;

    for compact in [false, true] {
        let read = called(&agent, "get_trip", &trip.with(&json!({"compact": compact}))).await;
        assert_eq!(read["placesTruncated"], true, "compact {compact}");
        let places = read["places"].as_array().expect("places");
        assert!(places.len() > 10, "a long body leaves room for them");
        for (place, address) in places.iter().zip(&addresses) {
            assert_eq!(place["url"], *address, "whole, and none skipped");
        }
        let of_places = text_of_places(&read);
        assert!(of_places <= PLACES_BYTES, "{of_places} bytes of places");
        let all = of_places
            + text_of(&read, "notes", "bodyMarkdown")
            + text_of(&read, "expenses", "notes");
        assert!(all <= TEXT_BYTES, "{all} bytes of text, compact {compact}");
    }
    ts.teardown().await;
}

#[tokio::test]
async fn a_note_of_more_places_than_are_read_of_one_says_so() {
    let ts = Setup::native().start().await.init_basic().await;
    let trip = a_trip(&ts).await;
    let agent = agent_writing(&ts, &ts.client).await;
    let compact = trip.with(&json!({"compact": true}));
    let read = called(&agent, "get_trip", &compact).await;
    let overview = read["notes"]
        .as_array()
        .expect("notes")
        .iter()
        .find(|note| note["sectionKind"] == "overview")
        .expect("an overview")
        .clone();
    // Of coordinates alone, so that two hundred of them have room.
    for (named, given, truncated) in [(199, 199, false), (201, 200, true)] {
        let lines: Vec<_> = (0..named)
            .map(|place| format!("37.{}, 126.9866", 1000 + place))
            .collect();
        let alone = trip.with(&json!({"noteId": overview["id"], "compact": true}));
        let now = called(&agent, "get_trip", &alone).await;
        let whole = json!({"noteId": overview["id"], "bodyMarkdown": lines.join("\n\n"),
                           "readAt": now["notes"][0]["updatedAt"]});
        called(&agent, "save_trip_note", &trip.with(&whole)).await;
        let read = called(&agent, "get_trip", &alone).await;
        assert_eq!(read["places"].as_array().map(Vec::len), Some(given));
        assert!(
            text_of_places(&read) < PLACES_BYTES,
            "there is room for more"
        );
        assert_eq!(read["placesTruncated"], truncated, "{named} places");
    }
    ts.teardown().await;
}

#[tokio::test]
async fn the_expenses_of_a_trip_are_read_two_hundred_to_a_page() {
    let ts = Setup::native().start().await.init_basic().await;
    let trip = a_trip(&ts).await;
    seed(
        &ts,
        &format!(
            "INSERT INTO trip_expenses (id, org_id, container_id, expense_date, title, \
         amount_minor, currency, created_at, updated_at) \
         SELECT gen_random_uuid(), c.org_id, c.id, '2026-07-10', 'Coffee ' || n, 100, 'USD', \
         now() + n * interval '1 second', now() FROM containers c, generate_series(1, 201) n \
         WHERE c.id = '{}'",
            trip.id
        ),
    )
    .await;
    let agent = agent_of(&ts, &ts.client, "read", &[TEST_WORKSPACE_ID]).await;
    let mut titles = Vec::new();
    for (page, count) in [(1, 200), (2, 1), (3, 0)] {
        let asked = trip.with(&json!({"expensePage": page, "compact": true}));
        let read = called(&agent, "get_trip", &asked).await;
        let expenses = read["expenses"].as_array().expect("expenses");
        assert_eq!(expenses.len(), count, "page {page}");
        assert_eq!(
            (&read["expenseTotal"], &read["expensePage"]),
            (&json!(201), &json!(page))
        );
        assert_eq!(read["settlement"]["totalHomeMinor"], 201_000, "of them all");
        titles.extend(expenses.iter().map(|expense| expense["title"].clone()));
    }
    assert_eq!(
        (&titles[0], &titles[200]),
        (&json!("Coffee 201"), &json!("Coffee 1")),
        "the latest first"
    );
    let code = rpc_code(&agent, "get_trip", &trip.with(&json!({"expensePage": 0}))).await;
    assert_eq!(code, -32602);
    ts.teardown().await;
}

#[tokio::test]
async fn a_viewer_of_a_trip_reads_it_and_writes_nothing() {
    let ts = Setup::native().start().await.init_basic().await;
    let trip = a_trip(&ts).await;
    let owner = agent_writing(&ts, &ts.client).await;
    let dinner = json!({"title": "Dinner", "date": "2026-07-10", "amount": 1});
    let kept = called(&owner, "save_trip_expense", &trip.with(&dinner)).await;
    let user = ts.client2.me().await.id;
    ts.client
        .post(
            &format!("{TEST_WS}/containers/{}/members", trip.id),
            &json!({"containerId": trip.id, "userId": user, "role": "viewer"}),
        )
        .await
        .check_ok();

    let agent = agent_writing(&ts, &ts.client2).await;
    let read = called(&agent, "get_trip", &trip.with(&json!({}))).await;
    let note = day_note(&read, "2026-07-10");
    let (note_id, read_at) = (&note["id"], &note["updatedAt"]);
    for (tool, more) in [
        (
            "save_trip_note",
            json!({"noteId": note_id, "bodyMarkdown": "in", "readAt": read_at}),
        ),
        (
            "save_trip_note",
            json!({"noteId": note_id, "title": "in", "readAt": read_at}),
        ),
        (
            "save_trip_note",
            json!({"noteId": note_id, "appendMarkdown": "in"}),
        ),
        ("save_trip_expense", dinner.clone()),
        (
            "save_trip_expense",
            json!({"expenseId": kept["expense"]["id"], "title": "in"}),
        ),
        (
            "save_trip_expense",
            json!({"expenseId": kept["expense"]["id"], "amount": 2}),
        ),
    ] {
        let problem = refused(&agent, tool, &trip.with(&more)).await;
        assert_eq!(problem["status"], 403, "{tool} {more}: {problem}");
    }
    let after = called(&agent, "get_trip", &trip.with(&json!({}))).await;
    assert_eq!(after, read, "nothing changed");
    ts.teardown().await;
}

#[tokio::test]
async fn an_amount_is_taken_in_a_currency_by_its_decimals_and_in_no_unknown_one() {
    let ts = Setup::native().start().await.init_basic().await;
    let trip = a_trip(&ts).await;
    let agent = agent_writing(&ts, &ts.client).await;
    let bill = |more: Value| {
        let mut arguments = trip.with(&json!({"title": "Bill", "date": "2026-07-10"}));
        arguments
            .as_object_mut()
            .expect("an object")
            .extend(more.as_object().expect("an object").clone());
        arguments
    };
    for code in ["FOOBAR", "XYZ", "XAU", "CLF", "US", ""] {
        for amount in [json!({"amount": 5}), json!({"amountMinor": 500})] {
            let mut arguments = bill(amount);
            arguments["currency"] = json!(code);
            let problem = refused(&agent, "save_trip_expense", &arguments).await;
            assert_eq!(problem["status"], 400, "{code}: {problem}");
            assert_eq!(problem["errors"][0]["pointer"], "/currency", "{problem}");
        }
    }
    for (code, amount, written, minor) in [
        ("KRW", 15_000.0, "15000", 15_000),
        ("USD", 12.5, "12.50", 1250),
        ("usd", 12.5, "12.50", 1250),
        ("KWD", 1.234, "1.234", 1234),
        ("IQD", 1.5, "1.500", 1500),
        ("XOF", 12_000.0, "12000", 12_000),
        ("HUF", 1234.5, "1234.50", 123_450),
    ] {
        let arguments = bill(json!({"currency": code, "amount": amount}));
        let saved = called(&agent, "save_trip_expense", &arguments).await;
        assert_eq!(
            (
                &saved["expense"]["amount"],
                &saved["expense"]["amountMinor"]
            ),
            (&json!(written), &json!(minor)),
            "{code}: {saved}"
        );
    }
    check_an_unknown_currency_is_read(&ts, &trip, &agent).await;
    ts.teardown().await;
}

/// What people recorded in a code that names no currency is read with its minor units
/// alone, and its amount is not changed by an agent, while its title is.
async fn check_an_unknown_currency_is_read(ts: &TestServer, trip: &Trip, agent: &Client) {
    let made: Value = ts
        .client
        .post(
            &format!("{}/expenses", trip.base),
            &json!({"title": "Market", "expenseDate": "2026-07-12", "amountMinor": 7000,
                    "currency": "POINTS"}),
        )
        .await
        .created_json();
    let id = &made["id"];
    let read = called(agent, "get_trip", &trip.with(&json!({"compact": true}))).await;
    let market = &read["expenses"][0];
    assert_eq!(&market["id"], id, "{read}");
    assert_eq!(
        (&market["amount"], &market["amountMinor"]),
        (&Value::Null, &json!(7000)),
        "{market}"
    );
    let raise = trip.with(&json!({"expenseId": id, "amount": 71}));
    let problem = refused(agent, "save_trip_expense", &raise).await;
    assert_eq!(problem["errors"][0]["pointer"], "/currency", "{problem}");
    let rename = trip.with(&json!({"expenseId": id, "title": "Fish market"}));
    let renamed = called(agent, "save_trip_expense", &rename).await;
    assert_eq!(
        (
            &renamed["expense"]["title"],
            &renamed["expense"]["amountMinor"]
        ),
        (&json!("Fish market"), &json!(7000)),
        "{renamed}"
    );
}

/// An amount that says no currency is in the one the expense has when it is written.
#[tokio::test]
async fn an_amount_without_a_currency_is_in_the_one_the_expense_has_now() {
    let ts = Setup::native().start().await.init_basic().await;
    let trip = a_trip(&ts).await;
    let agent = agent_writing(&ts, &ts.client).await;
    let dinner = json!({"title": "Dinner", "date": "2026-07-10", "amount": 12.5});
    let saved = called(&agent, "save_trip_expense", &trip.with(&dinner)).await;
    let id = saved["expense"]["id"].as_str().expect("an expense");
    ts.client
        .patch(
            &format!("{}/expenses/{id}", trip.base),
            &json!({"currency": "JPY", "amountMinor": 1900}),
        )
        .await
        .check_ok();
    let fine = trip.with(&json!({"expenseId": id, "amount": 12.5}));
    let problem = refused(&agent, "save_trip_expense", &fine).await;
    assert_eq!(problem["status"], 400, "no yen has decimals: {problem}");
    let raise = trip.with(&json!({"expenseId": id, "amount": 2000}));
    let saved = called(&agent, "save_trip_expense", &raise).await;
    assert_eq!(
        (
            &saved["expense"]["currency"],
            &saved["expense"]["amountMinor"]
        ),
        (&json!("JPY"), &json!(2000)),
        "{saved}"
    );
    ts.teardown().await;
}

#[tokio::test]
async fn nobody_of_another_trip_or_organization_pays_or_shares() {
    let ts = Setup::native().start().await.init_basic().await;
    let trip = a_trip(&ts).await;
    let neighbor = a_trip(&ts).await.ann;
    let workspace = format!("/w/{}", join_another_org(&ts).await);
    let away = trip_titled(&ts.client, &workspace, "Away").await;
    let foreigner = traveler_of(&ts.client, &format!("{workspace}/trips/{away}")).await;
    let agent = agent_writing(&ts, &ts.client).await;
    let dinner = json!({"title": "Dinner", "date": "2026-07-10", "amount": 1});
    let kept = called(&agent, "save_trip_expense", &trip.with(&dinner)).await;
    for id in [neighbor.as_str(), &foreigner, UNKNOWN_ID, "no-id"] {
        let shared = json!([{"travelerId": trip.ann}, {"travelerId": id}]);
        for mut wrong in [
            json!({"paidByTravelerId": id}),
            json!({"splitMode": "equal_selected", "participants": shared}),
        ] {
            wrong["expenseId"] = kept["expense"]["id"].clone();
            let problem = refused(&agent, "save_trip_expense", &trip.with(&wrong)).await;
            assert_eq!(problem["status"], 404, "{wrong}: {problem}");
            // Of a new expense too.
            wrong
                .as_object_mut()
                .expect("an object")
                .remove("expenseId");
            wrong
                .as_object_mut()
                .expect("an object")
                .extend(dinner.as_object().expect("an object").clone());
            let problem = refused(&agent, "save_trip_expense", &trip.with(&wrong)).await;
            assert_eq!(problem["status"], 404, "{wrong}: {problem}");
        }
    }
    // More than an expense has are refused for that, and nobody is looked for.
    let crowd: Vec<Value> = (0..201)
        .map(|_| json!({"travelerId": fvoci_model::new_id()}))
        .collect();
    let crowded = trip.with(&json!({"expenseId": kept["expense"]["id"],
                                    "splitMode": "equal_selected", "participants": crowd}));
    let problem = refused(&agent, "save_trip_expense", &crowded).await;
    assert_eq!(problem["status"], 400, "{problem}");
    assert_eq!(
        problem["errors"][0]["pointer"], "/participants",
        "{problem}"
    );
    let read = called(&agent, "get_trip", &trip.with(&json!({}))).await;
    assert_eq!(read["expenses"], json!([kept["expense"]]), "{read}");
    ts.teardown().await;
}
