//! What an agent is told of what is dated and what people outside fill in: the events of
//! a workspace, the booking links of the person with what was booked, and the intake forms
//! of a board; and the one thing it changes there, a booking cancelled.

use serde_json::{Value, json};

use super::boards::{day, due};
use super::expansion::rpc_code;
use super::records::{each, here, in_workspace};
use crate::api_tokens::agent_writing;
use crate::booking_pages::{claim, every_day};
use crate::calendar_feed::{create_card, due_board, seed_course_with_events};
use crate::common::{Client, Setup, TEST_WORKSPACE_ID, TEST_WS, TestServer, UNKNOWN_ID};
use crate::mcp::{agent_of, called, refused};
use crate::own_space::own_workspace;

/// A booking link of the first user, and a time booked through it by somebody outside.
struct Booked {
    link: String,
    token: String,
    start: i64,
}

async fn booked(ts: &TestServer) -> Booked {
    let board = due_board(&ts.client, TEST_WS, "private", "Office").await;
    let page: Value = ts
        .client
        .post(
            &format!("{TEST_WS}/boards/{board}/booking-pages"),
            &every_day(),
        )
        .await
        .created_json();
    let text = |member: &str| page[member].as_str().expect("a text").to_owned();
    let (link, token) = (text("id"), text("token"));
    let anonymous = ts.anonymous();
    let public: Value = anonymous.get(&format!("/book/{token}")).await.ok_json();
    let start = &public["slots"][3]["start"];
    anonymous
        .post(&format!("/book/{token}/slots"), &claim("ada", start))
        .await
        .check_ok();
    Booked {
        link,
        token,
        start: start.as_i64().expect("a time"),
    }
}

async fn made(client: &Client, path: &str, body: &Value) -> String {
    let made: Value = client
        .post(&format!("{TEST_WS}/{path}"), body)
        .await
        .created_json();
    made["id"].as_str().expect("an id").to_owned()
}

#[tokio::test]
async fn everything_dated_in_the_window_is_in_one_list_by_its_day() {
    let ts = Setup::local_mode().start().await.init_basic().await;
    let owner = &ts.client;
    let me = owner.me().await.id;
    let board = due_board(owner, TEST_WS, "private", "Release").await;
    for (title, date, status) in [
        ("due", due(5), "todo"),
        ("done", due(5), "done"),
        ("past the window", due(40), "todo"),
    ] {
        create_card(owner, TEST_WS, &board, title, &me, date, status).await;
    }
    seed_course_with_events(owner, TEST_WS, &day(0)).await;
    let course = json!({"title": "Planned", "visibility": "private"});
    let course = made(owner, "courses", &course).await;
    let unit = json!({"title": "Chapter 1", "kind": "unit"});
    let unit = made(owner, &format!("courses/{course}/units"), &unit).await;
    owner
        .put(
            &format!("{TEST_WS}/courses/{course}/units/{unit}/schedule"),
            &json!({"plannedDate": day(6)}),
        )
        .await
        .check_ok();
    for (title, from, to) in [("Seoul", -2, 1), ("Next year", 50, 52)] {
        let trip = json!({"title": title, "visibility": "private",
                          "startDate": day(from), "endDate": day(to)});
        made(owner, "trips", &trip).await;
    }
    booked(&ts).await;

    let agent = agent_of(&ts, owner, "read", &[TEST_WORKSPACE_ID]).await;
    let window = json!({"from": day(-1), "to": day(20)});
    let told = called(&agent, "list_calendar_events", &here(&window)).await;
    assert_eq!(told["truncated"], false, "{told}");
    let mut found: Vec<(&str, &str)> = told["events"]
        .as_array()
        .expect("events")
        .iter()
        .map(|event| {
            let text = |member: &str| event[member].as_str().expect("a text");
            (text("kind"), text("title"))
        })
        .collect();
    found.sort_unstable();
    assert_eq!(
        found,
        [
            ("booking", "ada"),
            ("card", "due"),
            ("exam", "Final Exam"),
            ("meeting", "Weekly Study"),
            ("review", "Dynamic Programming"),
            ("trip", "Seoul"),
            ("unit", "Chapter 1"),
        ],
        "{told}"
    );
    let days = each(&told, "events", "date");
    assert!(days.is_sorted_by_key(|day| day.as_str()), "{told}");
    let trip = &told["events"][0];
    assert_eq!(
        (&trip["date"], &trip["endDate"]),
        (&json!(day(-2)), &json!(day(1)))
    );
    let booking = &told["events"][1];
    assert_eq!(
        (&booking["title"], &booking["containerTitle"]),
        (&json!("ada"), &json!("Office")),
        "once, though the host has a card of it: {told}"
    );
    assert!(!told.to_string().contains("example.com"), "{told}");
    let one = json!({"from": day(-1), "to": day(20), "limit": 1});
    let one = called(&agent, "list_calendar_events", &here(&one)).await;
    assert_eq!(each(&one, "events", "title"), ["Seoul"]);
    assert_eq!(one["truncated"], true);

    // All of it is private to the person; another member finds none of it.
    let other = agent_of(&ts, &ts.client2, "read", &[TEST_WORKSPACE_ID]).await;
    let told = called(&other, "list_calendar_events", &here(&window)).await;
    assert_eq!(told["events"], json!([]), "{told}");
    for wrong in [
        json!({"from": day(0), "to": day(92)}),
        json!({"from": day(0), "to": day(-1)}),
        json!({"from": "2026-02-30", "to": day(0)}),
        json!({"from": day(0), "to": day(1), "limit": 201}),
        json!({"from": day(0)}),
    ] {
        let code = rpc_code(&agent, "list_calendar_events", &here(&wrong)).await;
        assert_eq!(code, -32602, "{wrong}");
    }
    let own = own_workspace(owner).await.id;
    let of_own = refused(&agent, "list_calendar_events", &in_workspace(&own, &window)).await;
    assert_eq!(of_own["status"], 404, "{of_own}");
    ts.teardown().await;
}

#[tokio::test]
async fn a_booking_is_listed_to_its_host_without_the_email_and_cancelled_once_told_to() {
    let ts = Setup::local_mode().start().await.init_basic().await;
    let slot = booked(&ts).await;
    let reader = agent_of(&ts, &ts.client, "read", &[TEST_WORKSPACE_ID]).await;
    let writer = agent_writing(&ts, &ts.client).await;

    let links = called(&reader, "list_booking_links", &here(&json!({}))).await;
    assert_eq!(each(&links, "bookingLinks", "id"), [&slot.link]);
    let link = &links["bookingLinks"][0];
    assert_eq!(
        (&link["title"], &link["slotMinutes"], &link["enabled"]),
        (&json!("Office hours"), &json!(20), &json!(true))
    );
    assert!(!links.to_string().contains(&slot.token), "{links}");

    let list = async |more: Value| {
        let told = called(&reader, "list_bookings", &here(&more)).await;
        assert!(!told.to_string().contains("@example.com"), "{told}");
        assert!(!told.to_string().contains(&slot.token), "{told}");
        told
    };
    let all = list(json!({})).await;
    let booking = &all["bookings"][0];
    assert_eq!(
        (
            &booking["guestName"],
            &booking["note"],
            &booking["startsAt"]
        ),
        (
            &json!("ada"),
            &json!("About the midterm"),
            &json!(slot.start)
        ),
        "{all}"
    );
    assert_eq!(booking["bookingLinkId"], slot.link);
    for (more, found) in [
        (json!({"bookingLinkId": slot.link, "status": "booked"}), 1),
        (json!({"status": "cancelled"}), 0),
        (json!({"from": slot.start, "to": slot.start}), 1),
        (json!({"to": slot.start - 1}), 0),
        (json!({"from": slot.start + 3_600_000}), 0),
    ] {
        let told = list(more.clone()).await;
        assert_eq!(each(&told, "bookings", "id").len(), found, "{more}: {told}");
    }
    for wrong in [
        json!({"limit": 201}),
        json!({"from": 2, "to": 1}),
        json!({"status": "confirmed"}),
    ] {
        let code = rpc_code(&reader, "list_bookings", &here(&wrong)).await;
        assert_eq!(code, -32602, "{wrong}");
    }

    let cancel = json!({"bookingLinkId": slot.link, "bookingId": booking["id"],
                        "status": "cancelled"});
    let denied = refused(&reader, "set_booking_status", &here(&cancel)).await;
    assert_eq!(denied["reason"], "token_scope_insufficient");
    // Another member hosts neither the link nor what was booked through it.
    let other = agent_writing(&ts, &ts.client2).await;
    let denied = refused(&other, "set_booking_status", &here(&cancel)).await;
    assert_eq!(denied["status"], 404, "{denied}");
    let of_link = here(&json!({"bookingLinkId": slot.link}));
    let denied = refused(&other, "list_bookings", &of_link).await;
    assert_eq!(denied["status"], 404, "{denied}");
    let told = called(&other, "list_bookings", &here(&json!({}))).await;
    assert_eq!(told["bookings"], json!([]));
    let mut again = cancel.clone();
    again["status"] = json!("booked");
    let code = rpc_code(&writer, "set_booking_status", &here(&again)).await;
    assert_eq!(code, -32602, "a booking is not made here");

    let done = called(&writer, "set_booking_status", &here(&cancel)).await;
    assert_eq!(done["booking"]["status"], "cancelled", "{done}");
    assert!(!done.to_string().contains("@example.com"), "{done}");
    let told = list(json!({"status": "booked"})).await;
    assert_eq!(told["bookings"], json!([]));
    let unknown = json!({"bookingLinkId": slot.link, "bookingId": UNKNOWN_ID,
                         "status": "cancelled"});
    let denied = refused(&writer, "set_booking_status", &here(&unknown)).await;
    assert_eq!(denied["status"], 404, "{denied}");
    ts.teardown().await;
}

#[tokio::test]
async fn the_forms_of_a_board_are_listed_to_its_admin_without_their_address() {
    let f = crate::board_forms::fixture().await;
    let of_board = here(&json!({"boardId": f.board.id}));
    let agent = agent_of(&f.ts, &f.ts.client, "read", &[TEST_WORKSPACE_ID]).await;
    let told = called(&agent, "list_board_forms", &of_board).await;
    let form = &told["forms"][0];
    assert_eq!(
        (&form["id"], &form["title"], &form["enabled"]),
        (&f.form["id"], &json!("Report a problem"), &json!(true))
    );
    let asked = f.form["fields"].as_array().map(Vec::len);
    assert_eq!(form["fields"].as_array().map(Vec::len), asked, "{told}");
    assert!(!told.to_string().contains(&f.token()), "{told}");
    // The board is open to every member, and its forms to its admins.
    let other = agent_of(&f.ts, &f.ts.client2, "read", &[TEST_WORKSPACE_ID]).await;
    let denied = refused(&other, "list_board_forms", &of_board).await;
    assert_eq!(denied["status"], 403, "{denied}");
    f.ts.teardown().await;
}
