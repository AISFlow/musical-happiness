//! Office hours: a member makes a booking page of a board; whoever holds its address
//! reads the times it offers and nothing else, and books one, which becomes a card made
//! by nobody; a slot is booked once (409 `slot_taken` for the other), and an address
//! given a new token, or a body too big, is refused as the routes of a form refuse it.

use std::time::Duration;

use fvoci_model::{Card, Container, IssuedCalendarFeed};
use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::common::{ROOT_WORKSPACE_ID, ROOT_WS, Setup, TEST_WORKSPACE_ID, TEST_WS, TestServer};
use crate::fake_smtp::FakeSmtp;
use crate::guests::guest_of_the_workspace;

/// An hour, in milliseconds.
const HOUR: i64 = 3_600_000;

/// A board of the first user with a due date property and a person property, and a
/// page of it that offers every 20 minutes of every day, a week ahead, in Seoul.
struct Fixture {
    ts: TestServer,
    board: Container,
    page: Value,
}

impl Fixture {
    fn address(&self) -> String {
        format!("/book/{}", self.page["token"].as_str().expect("a token"))
    }

    fn page_path(&self) -> String {
        let id = self.page["id"].as_str().expect("an id");
        format!("{TEST_WS}/booking-pages/{id}")
    }
}

pub(crate) fn every_day() -> Value {
    let windows: Vec<Value> = (1..=7)
        .map(|weekday| json!({"weekday": weekday, "start": "00:00", "end": "23:40"}))
        .collect();
    json!({
        "title": "Office hours",
        "description": "Ask me anything.",
        "timeZone": "Asia/Seoul",
        "windows": windows,
        "slotMinutes": 20,
        "daysAhead": 7,
        "enabled": true,
    })
}

async fn fixture() -> Fixture {
    let ts = Setup::local_mode().start().await.init_basic().await;
    let board: Container = ts
        .client
        .post(
            &format!("{TEST_WS}/boards"),
            &json!({
                "workspaceId": TEST_WORKSPACE_ID,
                "visibility": "open",
                "title": "Secret board title",
                "cardProperties": [
                    {"id": "due", "name": "Due", "type": "date", "options": []},
                    {"id": "who", "name": "Host", "type": "person", "options": []},
                ],
            }),
        )
        .await
        .created_json();
    let page: Value = ts
        .client
        .post(
            &format!("{TEST_WS}/boards/{}/booking-pages", board.id),
            &every_day(),
        )
        .await
        .created_json();
    Fixture { ts, board, page }
}

pub(crate) fn claim(name: &str, start: &Value) -> Value {
    json!({
        "slotStart": start,
        "name": name,
        "email": format!("{name}@example.com"),
        "note": "About the midterm",
    })
}

#[tokio::test]
async fn a_guest_without_an_account_books_a_slot_that_becomes_a_card() {
    let f = fixture().await;
    assert!(f.page["token"].as_str().expect("a token").len() >= 32);
    let anonymous = f.ts.anonymous();
    let public: Value = anonymous.get(&f.address()).await.ok_json();
    let mut keys: Vec<&String> = public.as_object().expect("an object").keys().collect();
    keys.sort_unstable();
    assert_eq!(
        keys,
        ["description", "slotMinutes", "slots", "timeZone", "title"],
        "the page tells nothing of the board or its host"
    );
    assert!(!public.to_string().contains("Secret board title"));
    // The second slot, twenty minutes ahead at least: the first may start meanwhile.
    let first = public["slots"][1]["start"].clone();
    assert!(first.is_i64(), "{public}");

    let booked = anonymous
        .post(&format!("{}/slots", f.address()), &claim("ada", &first))
        .await;
    booked.check_ok();
    assert_eq!(booked.value()["slotStart"], first);
    assert_eq!(booked.value()["timeZone"], json!("Asia/Seoul"));

    let again = anonymous
        .post(&format!("{}/slots", f.address()), &claim("bea", &first))
        .await;
    assert_eq!(again.status, StatusCode::CONFLICT, "{:?}", again.value());
    assert_eq!(again.value()["reason"], json!("slot_taken"));

    let off_step = first.as_i64().expect("millis") + 60_000;
    let refused = anonymous
        .post(
            &format!("{}/slots", f.address()),
            &claim("cy", &json!(off_step)),
        )
        .await;
    assert_eq!(refused.status, StatusCode::BAD_REQUEST);
    assert_eq!(refused.value()["reason"], json!("slot_not_offered"));

    let cards: Vec<Card> =
        f.ts.client
            .get(&format!("{TEST_WS}/boards/{}/cards", f.board.id))
            .await
            .ok_json();
    let [card] = &cards[..] else {
        panic!("one card: {cards:?}");
    };
    assert_eq!(card.created_by, "", "made by nobody");
    assert_eq!(card.title, "Office hours · ada");
    // Due at the slot's start, a point: a range is due at its end, and the host's feed
    // reads the slot's end from the booking.
    assert_eq!(
        card.properties["due"],
        json!({"from": first}),
        "due at the slot"
    );
    let host = f.ts.client.me().await.id;
    assert_eq!(
        card.properties["who"],
        json!(host),
        "given to the host, whose calendar shows it"
    );

    let after: Value = anonymous.get(&f.address()).await.ok_json();
    let offered = after["slots"].as_array().expect("slots");
    assert!(
        offered.iter().all(|slot| slot["start"] != first),
        "the slot is no longer offered"
    );

    let slots: Vec<Value> =
        f.ts.client
            .get(&format!("{}/slots", f.page_path()))
            .await
            .ok_json();
    assert_eq!(slots.len(), 1);
    assert_eq!(slots[0]["guestEmail"], json!("ada@example.com"));
    let slot_id = slots[0]["id"].as_str().expect("an id");
    let cancelled: Value =
        f.ts.client
            .post_empty(&format!("{}/slots/{slot_id}/cancel", f.page_path()))
            .await
            .ok_json();
    assert_eq!(cancelled["status"], json!("cancelled"));
    anonymous
        .post(&format!("{}/slots", f.address()), &claim("bea", &first))
        .await
        .check_ok();
    f.ts.teardown().await;
}

#[tokio::test]
async fn an_address_given_a_new_token_or_turned_off_opens_nothing() {
    let f = fixture().await;
    let anonymous = f.ts.anonymous();
    let old = f.address();
    let rotated: Value =
        f.ts.client
            .post_empty(&format!("{}/rotate-token", f.page_path()))
            .await
            .ok_json();
    assert_ne!(rotated["token"], f.page["token"]);
    let nothing = anonymous.get(&old).await;
    nothing.check_not_found();
    let unknown = anonymous.get("/book/not-a-token-of-anything").await;
    assert_eq!(
        (nothing.status, nothing.value()["detail"].clone()),
        (unknown.status, unknown.value()["detail"].clone()),
        "one answer, whatever is wrong"
    );
    let new_address = format!("/book/{}", rotated["token"].as_str().expect("a token"));
    anonymous.get(&new_address).await.check_ok();
    f.ts.client
        .patch(&f.page_path(), &json!({"enabled": false}))
        .await
        .check_ok();
    anonymous.get(&new_address).await.check_not_found();
    f.ts.client.delete(&f.page_path()).await.check_no_content();
    f.ts.teardown().await;
}

#[tokio::test]
async fn a_claim_bigger_than_64_kib_is_refused_before_it_is_read() {
    let f = fixture().await;
    let huge = json!({
        "slotStart": 0, "name": "ada", "email": "ada@example.com",
        "note": "x".repeat(70 * 1024),
    });
    f.ts.anonymous()
        .post(&format!("{}/slots", f.address()), &huge)
        .await
        .check_request_entity_too_large();
    f.ts.teardown().await;
}

#[tokio::test]
async fn a_guest_of_the_workspace_hosts_no_page() {
    let f = fixture().await;
    guest_of_the_workspace(&f.ts).await;
    f.ts.client2
        .get(&format!("{TEST_WS}/booking-pages"))
        .await
        .check_not_found();
    f.ts.client2
        .post(
            &format!("{TEST_WS}/boards/{}/booking-pages", f.board.id),
            &every_day(),
        )
        .await
        .check_not_found();
    f.ts.client2
        .get(&format!("{}/slots", f.page_path()))
        .await
        .check_not_found();
    let mine: Vec<Value> =
        f.ts.client
            .get(&format!("{TEST_WS}/booking-pages"))
            .await
            .ok_json();
    assert_eq!(mine.len(), 1, "the host reads their own page");
    f.ts.teardown().await;
}

#[tokio::test]
async fn booked_slot_appears_in_host_ics_calendar_at_slot_start_to_slot_end() {
    let f = fixture().await;
    let anonymous = f.ts.anonymous();
    let public: Value = anonymous.get(&f.address()).await.ok_json();
    let start = public["slots"][1]["start"].as_i64().expect("start");
    let end = public["slots"][1]["end"].as_i64().expect("end");
    anonymous
        .post(
            &format!("{}/slots", f.address()),
            &claim("ada", &json!(start)),
        )
        .await
        .check_ok();
    let issued: IssuedCalendarFeed =
        f.ts.client
            .post("/users/me/calendar-feed", &json!({}))
            .await
            .created_json();
    let feed_path = issued
        .https_url
        .split_once("/api/v1")
        .map(|(_, rest)| rest.to_owned())
        .expect("feed path");
    let ics = anonymous.get(&feed_path).await;
    ics.check_ok();
    let body = ics.text();
    let fmt_ics = |millis: i64| {
        jiff::Timestamp::from_millisecond(millis)
            .expect("ts")
            .strftime("%Y%m%dT%H%M%SZ")
            .to_string()
    };
    assert!(
        body.contains(&format!("DTSTART:{}", fmt_ics(start))),
        "DTSTART must equal slot.start: {body}"
    );
    assert!(
        body.contains(&format!("DTEND:{}", fmt_ics(end))),
        "DTEND must equal slot.end: {body}"
    );
    f.ts.teardown().await;
}

#[tokio::test]
async fn only_a_board_admin_hosts_a_page_and_a_demoted_hosts_page_opens_nothing() {
    let ts = Setup::local_mode().start().await.init_basic().await;
    let host_id = ts.client2.me().await.id;
    let board: Container = ts
        .client
        .post(
            &format!("{TEST_WS}/boards"),
            &json!({
                "workspaceId": TEST_WORKSPACE_ID,
                "visibility": "private",
                "title": "Private office hours",
                "cardProperties": [
                    {"id": "due", "name": "Due", "type": "date", "options": []},
                ],
            }),
        )
        .await
        .created_json();
    let members = format!("{TEST_WS}/containers/{}/members", board.id);
    let pages = format!("{TEST_WS}/boards/{}/booking-pages", board.id);
    // An editor makes cards but shares nothing: an enabled page is a public link of the
    // board, which its admins alone give, as they do its forms.
    ts.client
        .post(&members, &json!({"userId": host_id, "role": "editor"}))
        .await
        .check_ok();
    let refused = ts.client2.post(&pages, &every_day()).await;
    assert_eq!(
        refused.status,
        StatusCode::FORBIDDEN,
        "an editor hosts no page"
    );
    let mine: Vec<Value> = ts
        .client2
        .get(&format!("{TEST_WS}/booking-pages"))
        .await
        .ok_json();
    assert!(mine.is_empty(), "the refused page was not made: {mine:?}");

    let member = format!("{members}/{host_id}");
    ts.client
        .put(&member, &json!({"role": "admin"}))
        .await
        .check_ok();
    let page: Value = ts.client2.post(&pages, &every_day()).await.created_json();
    let page_id = page["id"].as_str().expect("page id");
    let page_path = format!("{TEST_WS}/booking-pages/{page_id}");
    let public_path = format!("/book/{}", page["token"].as_str().expect("token"));
    let public: Value = ts.anonymous().get(&public_path).await.ok_json();
    let start = public["slots"][1]["start"].clone();
    assert!(start.is_i64(), "{public}");

    // The host made an editor again: the page is theirs no more to change, and its
    // address neither reads nor books.
    ts.client
        .put(&member, &json!({"role": "editor"}))
        .await
        .check_ok();
    let patch_res = ts
        .client2
        .patch(
            &page_path,
            &json!({"title": "Still editing", "enabled": true}),
        )
        .await;
    assert_eq!(patch_res.status, StatusCode::FORBIDDEN);
    let rotate_res = ts
        .client2
        .post_empty(&format!("{page_path}/rotate-token"))
        .await;
    assert_eq!(rotate_res.status, StatusCode::FORBIDDEN);
    ts.anonymous().get(&public_path).await.check_not_found();
    ts.anonymous()
        .post(&format!("{public_path}/slots"), &claim("ada", &start))
        .await
        .check_not_found();

    // Removed from the private board: PATCH and rotate-token return 404.
    ts.client.delete(&member).await.check_no_content();
    ts.client2
        .patch(&page_path, &json!({"title": "Gone"}))
        .await
        .check_not_found();
    ts.client2
        .post_empty(&format!("{page_path}/rotate-token"))
        .await
        .check_not_found();
    ts.teardown().await;
}

#[tokio::test]
async fn booking_confirmation_mail_omits_root_link_and_carries_fvoci_sender() {
    // Not ASCII: a header would carry it encoded, where only a decoded look finds it.
    const BOARD_TITLE: &str = "비공개 채용 Secret board";
    let smtp = FakeSmtp::start_on(0).await;
    let ts = Setup::local_mode()
        .smtp(smtp.settings())
        .start()
        .await
        .init_basic()
        .await;
    let board: Container = ts
        .client
        .post(
            &format!("{ROOT_WS}/boards"),
            &json!({
                "workspaceId": ROOT_WORKSPACE_ID,
                "visibility": "open",
                "title": BOARD_TITLE,
                "cardProperties": [
                    {"id": "due", "name": "Due", "type": "date", "options": []},
                    {"id": "who", "name": "Host", "type": "person", "options": []},
                ],
            }),
        )
        .await
        .created_json();
    let page: Value = ts
        .client
        .post(
            &format!("{ROOT_WS}/boards/{}/booking-pages", board.id),
            &every_day(),
        )
        .await
        .created_json();
    let address = format!("/book/{}", page["token"].as_str().expect("token"));
    let anonymous = ts.anonymous();
    let public: Value = anonymous.get(&address).await.ok_json();
    let start = public["slots"][1]["start"].clone();
    anonymous
        .post(&format!("{address}/slots"), &claim("ada", &start))
        .await
        .check_ok();
    let messages = smtp.received(1).await;
    assert!(ts.app.finish_background(Duration::from_secs(10)).await);
    assert_eq!(messages[0].recipient, "ada@example.com");
    assert!(
        messages[0].message.lines().any(|line| {
            line.starts_with("From:")
                && line.contains("FVOCI")
                && line.contains("sender@example.test")
        }),
        "From header must carry FVOCI display name: {}",
        messages[0].message
    );
    assert!(
        !messages[0].decoded.contains("http://")
            && !messages[0].decoded.contains("https://")
            && !messages[0].decoded.contains("<a "),
        "guest booking confirmation must carry no links: {}",
        messages[0].decoded
    );
    assert!(
        messages[0].decoded.contains("Office hours"),
        "{}",
        messages[0].decoded
    );
    // Nothing of the board the booking became a card on, in the subject or either body.
    let parsed = mail_parser::MessageParser::default()
        .parse(messages[0].message.as_bytes())
        .expect("valid MIME");
    let subject = parsed.subject().expect("a subject");
    assert_eq!(subject, "Your booking is confirmed: Office hours");
    for text in [subject, &messages[0].decoded, &messages[0].message] {
        for part in ["비공개", "채용", "Secret board"] {
            assert!(!text.contains(part), "{part}: {text}");
        }
    }
    // The text part and the HTML part each say UTC once, in the row of its time.
    assert_eq!(
        messages[0].decoded.matches("UTC").count(),
        2,
        "{}",
        messages[0].decoded
    );
    ts.teardown().await;
    smtp.stop().await;
}

#[tokio::test]
async fn a_page_keeps_minutes_free_around_a_booking_and_a_day_to_its_most() {
    let f = fixture().await;
    let anonymous = f.ts.anonymous();
    let windows = |room: &Value| {
        let mut windows = every_day()["windows"].clone();
        for window in windows.as_array_mut().expect("a list") {
            for (member, value) in room.as_object().expect("an object") {
                window[member] = value.clone();
            }
        }
        json!({"windows": windows})
    };
    let refused =
        f.ts.client
            .patch(
                &f.page_path(),
                &windows(&json!({"bufferAfterMinutes": 121, "maxBookingsPerDay": 0})),
            )
            .await;
    refused.check_bad_request();
    assert_eq!(
        refused.refused_places()[..2],
        [
            "/windows/0/bufferAfterMinutes",
            "/windows/0/maxBookingsPerDay"
        ]
    );
    let room = json!({"bufferBeforeMinutes": 5, "bufferAfterMinutes": 10, "maxBookingsPerDay": 2});
    let changed: Value =
        f.ts.client
            .patch(&f.page_path(), &windows(&room))
            .await
            .ok_json();
    assert_eq!(changed["windows"][0]["bufferAfterMinutes"], json!(10));

    // A day that is whole and still ahead: the day after tomorrow, in Seoul.
    let day = |slot: &Value| (slot["start"].as_i64().expect("millis") + 9 * HOUR) / (24 * HOUR);
    let slots_then = async || -> Vec<Value> {
        let read: Value = anonymous.get(&f.address()).await.ok_json();
        assert!(!read.to_string().contains("buffer"), "not told: {read}");
        read["slots"].as_array().expect("a list").clone()
    };
    let before = slots_then().await;
    let whole = day(&before[0]) + 2;
    let of_the_day = |slots: &[Value]| -> Vec<Value> {
        let slots = slots.iter().filter(|slot| day(slot) == whole);
        slots.map(|slot| slot["start"].clone()).collect()
    };
    let offered = of_the_day(&before);
    let booked = anonymous
        .post(
            &format!("{}/slots", f.address()),
            &claim("ada", &offered[10]),
        )
        .await;
    booked.check_ok();
    let id = booked.value()["id"].clone();
    let hosted: Value =
        f.ts.client
            .get(&format!("{}/slots", f.page_path()))
            .await
            .ok_json();
    assert_eq!(hosted[0]["id"], id, "the booking as its host has it");

    let left = of_the_day(&slots_then().await);
    let gone: Vec<&Value> = offered
        .iter()
        .filter(|start| !left.contains(start))
        .collect();
    assert_eq!(gone, [&offered[9], &offered[10], &offered[11]]);
    let beside = anonymous
        .post(
            &format!("{}/slots", f.address()),
            &claim("bea", &offered[11]),
        )
        .await;
    assert_eq!(beside.status, StatusCode::CONFLICT, "{:?}", beside.value());
    assert_eq!(beside.value()["reason"], json!("slot_taken"));

    anonymous
        .post(
            &format!("{}/slots", f.address()),
            &claim("cyd", &offered[20]),
        )
        .await
        .check_ok();
    let full = anonymous
        .post(
            &format!("{}/slots", f.address()),
            &claim("dee", &offered[30]),
        )
        .await;
    assert_eq!(full.status, StatusCode::CONFLICT, "{:?}", full.value());
    assert_eq!(full.value()["reason"], json!("slot_taken"));
    let after = slots_then().await;
    assert_eq!(of_the_day(&after), Vec::<Value>::new());
    assert!(!after.is_empty(), "the other days have room");
    f.ts.teardown().await;
}
