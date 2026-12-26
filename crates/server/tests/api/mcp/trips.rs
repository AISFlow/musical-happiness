//! The trip tools of the MCP server: a trip read with its notes in Markdown, its places,
//! expenses and settlement, a note written as an agent writes one, an expense recorded
//! and changed, and the one door they come in by, which leads to no board, no diary and
//! nobody else's trip.

use fvoci_model::{Container, ContainerVisibility};
use reqwest::StatusCode;
use serde_json::{Value, json};

use super::expansion::{join_another_org, rpc_code};
use crate::api_tokens::agent_writing;
use crate::api_tokens_diaries::{Space, a_space_with_a_diary};
use crate::common::{
    Client, ROOT_WORKSPACE_ID, Setup, TEST_WORKSPACE_ID, TEST_WS, TestServer, UNKNOWN_ID,
};
use crate::diaries::last_of;
use crate::mcp::{agent_of, called, refused};
use crate::rooms::Peer;

/// A place a note names, read offline.
const PLACE: &str = "[Onion](https://www.google.com/maps/place/Onion/@37.5776,126.9866,17z)";

/// A private trip of the first user of three days, spent in USD and settled in KRW, with
/// two travelers.
pub(super) struct Trip {
    pub(super) id: String,
    pub(super) base: String,
    pub(super) ann: String,
    ben: String,
}

pub(super) async fn a_trip(ts: &TestServer) -> Trip {
    let made: Container = ts
        .client
        .post(
            &format!("{TEST_WS}/trips"),
            &json!({"visibility": "private", "title": "Seoul",
                    "startDate": "2026-07-10", "endDate": "2026-07-12"}),
        )
        .await
        .created_json();
    let base = format!("{TEST_WS}/trips/{}", made.id);
    ts.client
        .put(
            &format!("{base}/settings"),
            &json!({"startDate": "2026-07-10", "endDate": "2026-07-12", "homeCurrency": "KRW",
                    "defaultTripCurrency": "USD", "exchangeRates": {"USD": 1000.0}}),
        )
        .await
        .check_ok();
    let mut travelers = Vec::new();
    for (index, name) in ["Ann", "Ben"].into_iter().enumerate() {
        let row: Value = ts
            .client
            .post(
                &format!("{base}/travelers"),
                &json!({"name": name, "sortOrder": index + 1}),
            )
            .await
            .created_json();
        travelers.push(row["id"].as_str().expect("a traveler").to_owned());
    }
    let ben = travelers.pop().expect("Ben");
    let ann = travelers.pop().expect("Ann");
    Trip {
        id: made.id,
        base,
        ann,
        ben,
    }
}

impl Trip {
    /// The arguments of a call on the trip, with `more`.
    pub(super) fn with(&self, more: &Value) -> Value {
        let mut arguments = json!({"workspaceId": TEST_WORKSPACE_ID, "tripId": self.id});
        arguments
            .as_object_mut()
            .expect("an object")
            .extend(more.as_object().expect("an object").clone());
        arguments
    }
}

/// The note of the day `date` in what `get_trip` answered.
pub(super) fn day_note<'a>(trip: &'a Value, date: &str) -> &'a Value {
    trip["notes"]
        .as_array()
        .expect("notes")
        .iter()
        .find(|note| note["dayDate"] == date)
        .unwrap_or_else(|| panic!("a note of {date}: {trip}"))
}

/// What the traveler `id` is to get or give, in what a settlement says.
fn net_of(settlement: &Value, id: &str) -> i64 {
    settlement["travelerBalances"]
        .as_array()
        .expect("balances")
        .iter()
        .find(|balance| balance["travelerId"] == id)
        .and_then(|balance| balance["netHomeMinor"].as_i64())
        .unwrap_or_else(|| panic!("the balance of {id}: {settlement}"))
}

#[tokio::test]
async fn a_trip_is_listed_read_and_its_note_written_by_an_agent() {
    let ts = Setup::native().start().await.init_basic().await;
    let trip = a_trip(&ts).await;
    let agent = agent_writing(&ts, &ts.client).await;

    let listed = called(
        &agent,
        "list_trips",
        &json!({"workspaceId": TEST_WORKSPACE_ID}),
    )
    .await;
    let row = &listed["trips"][0];
    assert_eq!(
        (&listed["hasMore"], &listed["page"]),
        (&json!(false), &json!(1))
    );
    assert_eq!(
        (
            &row["id"],
            &row["title"],
            &row["startDate"],
            &row["endDate"]
        ),
        (
            &json!(trip.id),
            &json!("Seoul"),
            &json!("2026-07-10"),
            &json!("2026-07-12")
        ),
        "{listed}"
    );
    assert_eq!(row["homeCurrency"], "KRW", "{listed}");
    assert_eq!(row["expenseCount"], 0, "{listed}");

    let read = called(&agent, "get_trip", &trip.with(&json!({}))).await;
    assert_eq!(
        row["noteCount"].as_u64().map(usize::try_from),
        Some(Ok(read["notes"].as_array().expect("notes").len())),
        "{listed}"
    );
    let note = day_note(&read, "2026-07-10").clone();
    assert_eq!(note["sectionKind"], "day", "{note}");
    let on_note = |more: Value| {
        let mut arguments = trip.with(&json!({"noteId": note["id"]}));
        arguments
            .as_object_mut()
            .expect("an object")
            .extend(more.as_object().expect("an object").clone());
        arguments
    };

    let whole = json!({"title": "Arrival", "bodyMarkdown": "Land at **noon**",
                       "readAt": note["updatedAt"]});
    let saved = called(&agent, "save_trip_note", &on_note(whole.clone())).await;
    assert_eq!(
        (&saved["title"], &saved["bodyTruncated"]),
        (&json!("Arrival"), &json!(false)),
        "{saved}"
    );
    // Read before that change, a whole body is refused; one without what it was read
    // with is not sent at all.
    let stale = refused(&agent, "save_trip_note", &on_note(whole)).await;
    assert_eq!(stale["status"], 409, "{stale}");
    for unsent in [
        json!({"bodyMarkdown": "blind"}),
        json!({"appendMarkdown": "x", "readAt": 1}),
        json!({"appendMarkdown": "x", "bodyMarkdown": "y", "readAt": 1}),
        json!({}),
    ] {
        assert_eq!(
            rpc_code(&agent, "save_trip_note", &on_note(unsent)).await,
            -32602
        );
    }

    let added = called(
        &agent,
        "save_trip_note",
        &on_note(json!({"appendMarkdown": PLACE})),
    )
    .await;
    let body = added["bodyMarkdown"].as_str().expect("a body");
    assert!(
        body.contains("Land at **noon**") && body.contains("Onion"),
        "{body}"
    );

    let read = called(&agent, "get_trip", &on_note(json!({}))).await;
    assert_eq!(read["notes"].as_array().map(Vec::len), Some(1), "{read}");
    assert_eq!(read["places"][0]["noteId"], note["id"], "{read}");
    let compact = called(&agent, "get_trip", &trip.with(&json!({"compact": true}))).await;
    let first = day_note(&compact, "2026-07-10");
    assert!(first.get("bodyMarkdown").is_none(), "{first}");
    assert_eq!(first["title"], "Arrival", "{first}");

    ts.teardown().await;
}

#[tokio::test]
async fn a_note_people_type_in_is_added_to_and_not_written_over() {
    let ts = Setup::native().start().await.init_basic().await;
    let trip = a_trip(&ts).await;
    let agent = agent_writing(&ts, &ts.client).await;
    let read = called(&agent, "get_trip", &trip.with(&json!({}))).await;
    let note = day_note(&read, "2026-07-11");
    let note_id = note["id"].as_str().expect("a note");

    let mut peer = Peer::connect(&ts.client, 101).await;
    peer.joined(TEST_WORKSPACE_ID, note_id).await;
    peer.write_acked("typed by hand").await;
    // A token that reads is told what is typed, and keeps no version of its own.
    let reader = agent_of(&ts, &ts.client, "read", &[TEST_WORKSPACE_ID]).await;
    let seen = called(&reader, "get_trip", &trip.with(&json!({}))).await;
    let text = day_note(&seen, "2026-07-11")["bodyMarkdown"].to_string();
    assert!(text.contains("typed by hand"), "{text}");
    let versions = format!("{}/notes/{note_id}/body-versions", trip.base);
    let kept: Value = ts.client.get(&versions).await.ok_json();
    assert!(!kept.to_string().contains("\"agent\""), "{kept}");
    let whole = json!({"noteId": note_id, "bodyMarkdown": "whole", "readAt": note["updatedAt"]});
    let problem = refused(&agent, "save_trip_note", &trip.with(&whole)).await;
    assert_eq!(problem["status"], 409, "{problem}");
    assert_eq!(problem["reason"], "room_has_active_editors", "{problem}");

    let more = json!({"noteId": note_id, "appendMarkdown": "from the agent"});
    let added = called(&agent, "save_trip_note", &trip.with(&more)).await;
    let kept: Value = ts.client.get(&versions).await.ok_json();
    assert!(kept.to_string().contains("\"agent\""), "{kept}");
    let read = called(&agent, "get_trip", &trip.with(&json!({}))).await;
    for text in [
        &added["bodyMarkdown"],
        &day_note(&read, "2026-07-11")["bodyMarkdown"],
    ] {
        let text = text.as_str().expect("a body");
        assert!(
            text.contains("typed by hand") && text.contains("from the agent"),
            "{text}"
        );
    }
    ts.teardown().await;
}

#[tokio::test]
async fn an_expense_is_recorded_changed_and_settled() {
    let ts = Setup::native().start().await.init_basic().await;
    let trip = a_trip(&ts).await;
    let agent = agent_writing(&ts, &ts.client).await;

    let dinner = trip.with(
        &json!({"title": "Dinner", "date": "2026-07-10", "category": "food",
                                     "amount": 12.34, "paidByTravelerId": trip.ann}),
    );
    let saved = called(&agent, "save_trip_expense", &dinner).await;
    let expense = &saved["expense"];
    assert_eq!(
        (
            &expense["amount"],
            &expense["amountMinor"],
            &expense["currency"]
        ),
        (&json!("12.34"), &json!(1234), &json!("USD")),
        "{saved}"
    );
    assert_eq!(expense["splitMode"], "all_active_on_date", "{saved}");
    let settlement = &saved["settlement"];
    assert_eq!(
        (&settlement["homeCurrency"], &settlement["homeMinorDigits"]),
        (&json!("KRW"), &json!(0)),
        "{saved}"
    );
    assert_eq!(net_of(settlement, &trip.ann), 6170, "{settlement}");
    assert_eq!(net_of(settlement, &trip.ben), -6170, "{settlement}");
    let transfer = &settlement["transfers"][0];
    assert_eq!(
        (
            &transfer["fromTravelerId"],
            &transfer["toTravelerId"],
            &transfer["amountHomeMinor"]
        ),
        (&json!(trip.ben), &json!(trip.ann), &json!(6170)),
        "{settlement}"
    );

    let id = &expense["id"];
    let exact = trip.with(&json!({
        "expenseId": id, "amount": 20, "splitMode": "exact_amounts",
        "participants": [{"travelerId": trip.ann, "share": 5}, {"travelerId": trip.ben, "shareMinor": 1500}],
    }));
    let saved = called(&agent, "save_trip_expense", &exact).await;
    assert_eq!(saved["expense"]["title"], "Dinner", "{saved}");
    assert_eq!(saved["expense"]["amount"], "20.00", "{saved}");
    assert_eq!(net_of(&saved["settlement"], &trip.ann), 15_000, "{saved}");

    let read = called(&agent, "get_trip", &trip.with(&json!({}))).await;
    assert_eq!(read["expenseTotal"], 1, "{read}");
    assert_eq!(read["expenses"][0], saved["expense"], "{read}");
    assert_eq!(read["settlement"], saved["settlement"], "{read}");

    check_expenses_refused(&agent, &trip, id).await;
    ts.teardown().await;
}

/// Refuses expenses the tool can tell are wrong, and those the trip does not take, and
/// writes nothing of either.
async fn check_expenses_refused(agent: &Client, trip: &Trip, id: &Value) {
    for wrong in [
        json!({"title": "No day", "amount": 1}),
        json!({"title": "No amount", "date": "2026-07-10"}),
        json!({"title": "Twice", "date": "2026-07-10", "amount": 1, "amountMinor": 100}),
        json!({"expenseId": id}),
        json!({"expenseId": id, "currency": "KRW"}),
        json!({"expenseId": id, "participants": [{"travelerId": trip.ann}]}),
        json!({"expenseId": id, "splitMode": "equal_selected",
               "participants": [{"travelerId": trip.ann, "share": 1}]}),
    ] {
        let code = rpc_code(agent, "save_trip_expense", &trip.with(&wrong)).await;
        assert_eq!(code, -32602, "{wrong}");
    }
    for (status, refusal) in [
        (
            400,
            json!({"title": "Too fine", "date": "2026-07-10", "amount": 0.001}),
        ),
        (
            400,
            json!({"title": "No such day", "date": "2026-02-30", "amount": 1}),
        ),
        (404, json!({"expenseId": UNKNOWN_ID, "title": "Nowhere"})),
        (
            404,
            json!({"expenseId": "no-id", "amount": 1, "currency": "USD"}),
        ),
    ] {
        let problem = refused(agent, "save_trip_expense", &trip.with(&refusal)).await;
        assert_eq!(problem["status"], status, "{refusal}: {problem}");
    }
    // Nobody who is not on the trip pays or shares.
    for nobody in [
        json!({"expenseId": id, "paidByTravelerId": "no-id"}),
        json!({"expenseId": id, "paidByTravelerId": UNKNOWN_ID}),
        json!({"expenseId": id, "splitMode": "equal_selected",
               "participants": [{"travelerId": UNKNOWN_ID}]}),
        json!({"expenseId": id, "splitMode": "equal_selected",
               "participants": [{"travelerId": "no-id"}]}),
    ] {
        let problem = refused(agent, "save_trip_expense", &trip.with(&nobody)).await;
        assert_eq!(problem["status"], 404, "{nobody}: {problem}");
    }
    let read = called(agent, "get_trip", &trip.with(&json!({}))).await;
    assert_eq!(read["expenseTotal"], 1, "{read}");
}

/// The calls of each trip tool on what is named `trip_id` in `workspace_id`.
fn calls_on(workspace_id: &str, trip_id: &str) -> [(&'static str, Value); 4] {
    let ids = json!({"workspaceId": workspace_id, "tripId": trip_id});
    let with = |more: Value| {
        let mut arguments = ids.clone();
        arguments
            .as_object_mut()
            .expect("an object")
            .extend(more.as_object().expect("an object").clone());
        arguments
    };
    [
        ("get_trip", ids.clone()),
        (
            "save_trip_note",
            with(json!({"noteId": UNKNOWN_ID, "title": "in"})),
        ),
        (
            "save_trip_expense",
            with(json!({"title": "in", "date": "2026-07-10", "amountMinor": 1, "currency": "USD"})),
        ),
        (
            "save_trip_expense",
            with(json!({"expenseId": UNKNOWN_ID, "title": "in"})),
        ),
    ]
}

#[tokio::test]
async fn the_trip_tools_reach_no_trip_of_others_and_nothing_but_trips() {
    let ts = Setup::native().start().await.init_basic().await;
    let trip = a_trip(&ts).await;
    let board = ts
        .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Open)
        .await;
    let theirs = join_another_org(&ts).await;
    let agent = agent_writing(&ts, &ts.client).await;
    let other = agent_writing(&ts, &ts.client2).await;

    // A member who was not let into the private trip lists it no more than they read it.
    let listed = called(
        &other,
        "list_trips",
        &json!({"workspaceId": TEST_WORKSPACE_ID}),
    )
    .await;
    assert_eq!(
        (&listed["trips"], &listed["hasMore"]),
        (&json!([]), &json!(false))
    );
    for (tool, arguments) in calls_on(TEST_WORKSPACE_ID, &trip.id) {
        let problem = refused(&other, tool, &arguments).await;
        let status = problem["status"].as_u64();
        assert!(matches!(status, Some(403 | 404)), "{tool}: {problem}");
    }
    // Neither a board, nor a trip by another workspace, nor what is nowhere.
    for (workspace, id) in [
        (TEST_WORKSPACE_ID, board.id.as_str()),
        (TEST_WORKSPACE_ID, UNKNOWN_ID),
        (TEST_WORKSPACE_ID, "no-id"),
        (ROOT_WORKSPACE_ID, trip.id.as_str()),
        (theirs.as_str(), trip.id.as_str()),
    ] {
        for (tool, arguments) in calls_on(workspace, id) {
            let problem = refused(&agent, tool, &arguments).await;
            assert_eq!(problem["status"], 404, "{tool} {arguments}: {problem}");
        }
    }
    // The routes of a trip stay closed to the token that reads it here.
    ts.client.get(&trip.base).await.check_ok();
    let search = format!("{}/geo/places-search", trip.base);
    for answer in [
        agent.get(&trip.base).await,
        agent.post(&search, &json!({"query": "Onion"})).await,
    ] {
        answer.check_status(StatusCode::FORBIDDEN);
        assert_eq!(
            answer.error_reason(),
            "token_forbidden_endpoint",
            "{}",
            answer.text()
        );
    }
    ts.teardown().await;
}

/// The own space's trips are for a token given the space, and its diary for none.
#[tokio::test]
async fn an_own_spaces_trips_are_read_by_a_token_given_the_space_and_its_diary_is_not() {
    let Space {
        th,
        ws,
        own,
        diary_id,
        entry,
        agent,
        ..
    } = a_space_with_a_diary().await;
    let made: Container = th
        .client
        .post(
            &format!("{ws}/trips"),
            &json!({"visibility": "private", "title": "Alone"}),
        )
        .await
        .created_json();
    let listed = called(&agent, "list_trips", &json!({"workspaceId": own})).await;
    assert_eq!(
        listed["trips"].as_array().map(Vec::len),
        Some(1),
        "{listed}"
    );
    assert_eq!(listed["trips"][0]["id"], made.id.as_str(), "{listed}");
    let mine = json!({"workspaceId": own, "tripId": made.id});
    called(&agent, "get_trip", &mine).await;
    for (tool, arguments) in calls_on(&own, &diary_id) {
        let problem = refused(&agent, tool, &arguments).await;
        assert_eq!(problem["status"], 404, "{tool}: {problem}");
    }

    // An entry of the diary is no note of a trip the token does write.
    let entry_id = last_of(&entry);
    let asked = json!({"workspaceId": own, "tripId": made.id, "noteId": entry_id});
    let problem = refused(&agent, "get_trip", &asked).await;
    assert_eq!(problem["status"], 404, "{problem}");
    for more in [
        json!({"title": "in"}),
        json!({"appendMarkdown": "in"}),
        json!({"bodyMarkdown": "in", "readAt": 1}),
    ] {
        let mut arguments = json!({"workspaceId": own, "tripId": made.id, "noteId": entry_id});
        arguments
            .as_object_mut()
            .expect("an object")
            .extend(more.as_object().expect("an object").clone());
        let problem = refused(&agent, "save_trip_note", &arguments).await;
        assert_eq!(problem["status"], 404, "{arguments}: {problem}");
    }

    let shared_only = agent_of(&th, &th.client, "write", &[TEST_WORKSPACE_ID]).await;
    let problem = refused(&shared_only, "get_trip", &mine).await;
    assert_eq!(problem["status"], 404, "{problem}");
    let problem = refused(&shared_only, "list_trips", &json!({"workspaceId": own})).await;
    assert_eq!(problem["status"], 404, "{problem}");
    th.teardown().await;
}
