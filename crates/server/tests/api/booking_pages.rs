//! Office hours: a member makes a booking page of a board; whoever holds its address
//! reads the times it offers and nothing else, and books one, which becomes a card made
//! by nobody; a slot is booked once (409 `slot_taken` for the other), and an address
//! given a new token, or a body too big, is refused as the routes of a form refuse it.

use std::time::Duration;

use fvoci_model::{Card, Container, IssuedCalendarFeed};
use serde_json::{Value, json};

use crate::common::{ApiResponse, ROOT_WORKSPACE_ID, Setup, TestServer};
use crate::fake_smtp::FakeSmtp;
use crate::guests::guest_of_the_workspace;
use crate::steps::Steps;

/// An hour, in milliseconds.
const HOUR: i64 = 3_600_000;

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

/// The steps of a server, in which `{due}` and `{who}` are the properties of a board
/// for a due date and a host, and `{every day}` a page that offers every 20 minutes of
/// every day, a week ahead, in Seoul.
fn steps_of(ts: &TestServer) -> Steps {
    let mut steps = Steps::of(ts);
    for (id, name, kind) in [("due", "Due", "date"), ("who", "Host", "person")] {
        let property = json!({"id": id, "name": name, "type": kind, "options": []});
        steps.name(id, property.to_string());
    }
    steps.name("every day", every_day().to_string());
    steps.name("rootid", ROOT_WORKSPACE_ID);
    steps
}

/// A board of the first user, `{board}`, with a due date property and a person
/// property, and a page of it that offers every 20 minutes of every day: `{page}` is
/// where its host changes it, `{book}` its address, and `{token}` what the address ends in.
async fn fixture() -> (TestServer, Steps) {
    let ts = Setup::local_mode().start().await.init_basic().await;
    let mut steps = steps_of(&ts);
    let board = r#"POST {ws}/boards {"workspaceId": "{workspace}", "visibility": "open",
    "title": "Secret board title", "cardProperties": [{due}, {who}]} => 201 | board=/id"#;
    steps.run(board).await.json::<Container>();
    let page = "POST {ws}/boards/{board}/booking-pages {every day} => 201";
    let page = steps.run(page).await.value();
    name_text(&mut steps, "id", &page["id"]);
    name_text(&mut steps, "token", &page["token"]);
    steps.name("page", steps.filled("{ws}/booking-pages/{id}"));
    steps.name("book", steps.filled("/book/{token}"));
    (ts, steps)
}

pub(crate) fn claim(name: &str, start: &Value) -> Value {
    json!({
        "slotStart": start,
        "name": name,
        "email": format!("{name}@example.com"),
        "note": "About the midterm",
    })
}

/// Names in the steps an identifier or a token as it was answered, which is text: a
/// check that names what is at a pointer would name a number as well.
#[track_caller]
fn name_text(steps: &mut Steps, name: &str, answered: &Value) {
    steps.name(name, answered.as_str().expect("a text"));
}

/// Names in the steps what each of the guests books its slot with, by the guest's name.
fn name_claims(steps: &mut Steps, claims: &[(&str, &Value)]) {
    for (name, start) in claims {
        steps.name(name, claim(name, start).to_string());
    }
}

/// The slots the page offers whoever holds its address, who is told of no buffer.
async fn offered(steps: &mut Steps) -> Vec<Value> {
    let read = "nobody: GET {book} => 200 | without buffer";
    let read = steps.run(read).await.value();
    read["slots"].as_array().expect("a list").clone()
}

#[tokio::test]
async fn a_guest_without_an_account_books_a_slot_that_becomes_a_card() {
    let (ts, mut steps) = fixture().await;
    assert!(steps.named("token").len() >= 32);
    // The second slot, twenty minutes ahead at least: the first may start meanwhile.
    let public = "nobody: GET {book} => 200 | without Secret board title
    | /slots/1/start number | first=/slots/1/start";
    let public = steps.run(public).await.value();
    let mut keys: Vec<&String> = public.as_object().expect("an object").keys().collect();
    keys.sort_unstable();
    // The page tells nothing of the board or its host.
    let told = ["description", "slotMinutes", "slots", "timeZone", "title"];
    assert_eq!(keys, told, "nothing of the board");
    let first = &public["slots"][1]["start"];
    let off_step = json!(first.as_i64().expect("millis") + 60_000);
    let guests = [("ada", first), ("bea", first), ("cy", &off_step)];
    name_claims(&mut steps, &guests);

    let asked = r#"
nobody: POST {book}/slots {ada} => 200 | /slotStart is {first} | /timeZone is "Asia/Seoul"
nobody: POST {book}/slots {bea} => 409 | because slot_taken
nobody: POST {book}/slots {cy} => 400 | because slot_not_offered
GET {ws}/boards/{board}/cards => 200"#;
    let cards: Vec<Card> = steps.run(asked).await.json();
    let [card] = &cards[..] else {
        panic!("one card: {cards:?}");
    };
    assert_eq!(card.created_by, "", "made by nobody");
    assert_eq!(card.title, "Office hours · ada");
    // Due at the slot's start, a point: a range is due at its end, and the host's feed
    // reads the slot's end from the booking.
    let due = json!({"from": first});
    assert_eq!(card.properties["due"], due, "due at the slot");
    let host = ts.client.me().await.id;
    // Given to the host, whose calendar shows it.
    assert_eq!(card.properties["who"], json!(host), "given to the host");

    let asked = r#"
# The slot is no longer offered.
nobody: GET {book} => 200 | /slots no {"start": {first}}
GET {page}/slots => 200 | len 1 | /0/guestEmail is "ada@example.com""#;
    let slots = steps.run(asked).await.value();
    name_text(&mut steps, "slot", &slots[0]["id"]);
    let asked = r#"
POST {page}/slots/{slot}/cancel => 200 | /status is "cancelled"
nobody: POST {book}/slots {bea} => 200"#;
    steps.run(asked).await;
    ts.teardown().await;
}

#[tokio::test]
async fn an_address_given_a_new_token_or_turned_off_opens_nothing() {
    let (ts, mut steps) = fixture().await;
    let rotated = steps.run("POST {page}/rotate-token => 200").await.value();
    let new = rotated["token"].as_str().expect("a token");
    assert_ne!(new, steps.named("token"), "another token");
    steps.name("new", new);
    let nothing = steps.run("nobody: GET {book} => 404").await;
    let unknown = "nobody: GET /book/not-a-token-of-anything";
    let unknown = steps.ask(unknown).await;
    let told = |answer: &ApiResponse| (answer.status, answer.value()["detail"].clone());
    // One answer, whatever is wrong.
    assert_eq!(told(&nothing), told(&unknown), "one answer");
    let asked = r#"
nobody: GET /book/{new} => 200
PATCH {page} {"enabled": false} => 200
nobody: GET /book/{new} => 404
DELETE {page} => 204"#;
    steps.run(asked).await;
    ts.teardown().await;
}

#[tokio::test]
async fn a_claim_bigger_than_64_kib_is_refused_before_it_is_read() {
    let (ts, mut steps) = fixture().await;
    steps.name("note", "x".repeat(70 * 1024));
    let huge = r#"nobody: POST {book}/slots
    {"slotStart": 0, "name": "ada", "email": "ada@example.com", "note": "{note}"} => 413"#;
    steps.run(huge).await;
    ts.teardown().await;
}

#[tokio::test]
async fn a_guest_of_the_workspace_hosts_no_page() {
    let (ts, mut steps) = fixture().await;
    guest_of_the_workspace(&ts).await;
    let asked = "
member: GET {ws}/booking-pages => 404
member: POST {ws}/boards/{board}/booking-pages {every day} => 404
member: GET {page}/slots => 404
# The host reads their own page.
GET {ws}/booking-pages => 200 | len 1";
    steps.run(asked).await;
    ts.teardown().await;
}

#[tokio::test]
async fn booked_slot_appears_in_host_ics_calendar_at_slot_start_to_slot_end() {
    let (ts, mut steps) = fixture().await;
    let public = steps.run("nobody: GET {book} => 200").await.value();
    let start = public["slots"][1]["start"].as_i64().expect("start");
    let end = public["slots"][1]["end"].as_i64().expect("end");
    name_claims(&mut steps, &[("ada", &json!(start))]);
    let asked = "
nobody: POST {book}/slots {ada} => 200
POST /users/me/calendar-feed {} => 201";
    let issued: IssuedCalendarFeed = steps.run(asked).await.json();
    let feed = issued.https_url.split_once("/api/v1");
    steps.name_redacted("feed", feed.expect("feed path").1);
    let body = steps.run("nobody: GET {feed} => 200").await.text();
    let fmt_ics = |millis: i64| {
        let at = jiff::Timestamp::from_millisecond(millis).expect("ts");
        at.strftime("%Y%m%dT%H%M%SZ").to_string()
    };
    let starts = format!("DTSTART:{}", fmt_ics(start));
    assert!(
        body.contains(&starts),
        "DTSTART is the slot's start: {body}"
    );
    let ends = format!("DTEND:{}", fmt_ics(end));
    assert!(body.contains(&ends), "DTEND must equal slot.end: {body}");
    ts.teardown().await;
}

#[tokio::test]
async fn only_a_board_admin_hosts_a_page_and_a_demoted_hosts_page_opens_nothing() {
    let ts = Setup::local_mode().start().await.init_basic().await;
    let mut steps = steps_of(&ts);
    steps.name("host", ts.client2.me().await.id);
    let board = r#"POST {ws}/boards {"workspaceId": "{workspace}", "visibility": "private",
    "title": "Private office hours", "cardProperties": [{due}]} => 201 | board=/id"#;
    steps.run(board).await.json::<Container>();
    steps.name("members", steps.filled("{ws}/containers/{board}/members"));
    steps.name("pages", steps.filled("{ws}/boards/{board}/booking-pages"));
    let asked = r#"
# An editor makes cards but shares nothing: an enabled page is a public link of the
# board, which its admins alone give, as they do its forms.
POST {members} {"userId": "{host}", "role": "editor"} => 200
# An editor hosts no page, and the refused page was not made.
member: POST {pages} {every day} => 403
member: GET {ws}/booking-pages => 200 | is []
PUT {members}/{host} {"role": "admin"} => 200
member: POST {pages} {every day} => 201"#;
    let page = steps.run(asked).await.value();
    name_text(&mut steps, "page", &page["id"]);
    name_text(&mut steps, "token", &page["token"]);
    let asked = r#"
nobody: GET /book/{token} => 200 | /slots/1/start number | start=/slots/1/start
# The host made an editor again: the page is theirs no more to change, and its
# address neither reads nor books.
PUT {members}/{host} {"role": "editor"} => 200
member: PATCH {ws}/booking-pages/{page} {"title": "Still editing", "enabled": true} => 403
member: POST {ws}/booking-pages/{page}/rotate-token => 403
nobody: GET /book/{token} => 404
nobody: POST /book/{token}/slots {"slotStart": {start}, "name": "ada",
    "email": "ada@example.com", "note": "About the midterm"} => 404
# Removed from the private board: PATCH and rotate-token return 404.
DELETE {members}/{host} => 204
member: PATCH {ws}/booking-pages/{page} {"title": "Gone"} => 404
member: POST {ws}/booking-pages/{page}/rotate-token => 404"#;
    steps.run(asked).await;
    ts.teardown().await;
}

#[tokio::test]
async fn booking_confirmation_mail_omits_root_link_and_carries_fvoci_sender() {
    // Not ASCII: a header would carry it encoded, where only a decoded look finds it.
    const BOARD_TITLE: &str = "비공개 채용 Secret board";
    let smtp = FakeSmtp::start_on(0).await;
    let setup = Setup::local_mode().smtp(smtp.settings());
    let ts = setup.start().await.init_basic().await;
    let mut steps = steps_of(&ts);
    steps.name("title", BOARD_TITLE);
    let board = r#"POST {root}/boards {"workspaceId": "{rootid}", "visibility": "open",
    "title": "{title}", "cardProperties": [{due}, {who}]} => 201 | board=/id"#;
    steps.run(board).await.json::<Container>();
    let page = "POST {root}/boards/{board}/booking-pages {every day} => 201";
    let page = steps.run(page).await.value();
    name_text(&mut steps, "token", &page["token"]);
    let asked = r#"
nobody: GET /book/{token} => 200 | start=/slots/1/start
nobody: POST /book/{token}/slots {"slotStart": {start}, "name": "ada",
    "email": "ada@example.com", "note": "About the midterm"} => 200"#;
    steps.run(asked).await;
    let messages = smtp.received(1).await;
    assert!(ts.app.finish_background(Duration::from_secs(10)).await);
    let mail = &messages[0];
    assert_eq!(mail.recipient, "ada@example.com");
    // The From header must carry the FVOCI display name.
    let from = |line: &str| {
        let ours = line.contains("FVOCI") && line.contains("sender@example.test");
        line.starts_with("From:") && ours
    };
    assert!(mail.message.lines().any(from), "From: {}", mail.message);
    // A guest's booking confirmation must carry no links.
    let links = ["http://", "https://", "<a "];
    let linked = links.iter().any(|link| mail.decoded.contains(link));
    assert!(!linked, "no links: {}", mail.decoded);
    assert!(mail.decoded.contains("Office hours"), "{}", mail.decoded);
    // Nothing of the board the booking became a card on, in the subject or either body.
    let parser = mail_parser::MessageParser::default();
    let parsed = parser.parse(mail.message.as_bytes()).expect("valid MIME");
    let subject = parsed.subject().expect("a subject");
    assert_eq!(subject, "Your booking is confirmed: Office hours");
    for text in [subject, &mail.decoded, &mail.message] {
        for part in ["비공개", "채용", "Secret board"] {
            assert!(!text.contains(part), "{part}: {text}");
        }
    }
    // The text part and the HTML part each say UTC once, in the row of its time.
    let utc = mail.decoded.matches("UTC").count();
    assert_eq!(utc, 2, "{}", mail.decoded);
    ts.teardown().await;
    smtp.stop().await;
}

#[tokio::test]
async fn a_page_keeps_minutes_free_around_a_booking_and_a_day_to_its_most() {
    let (ts, mut steps) = fixture().await;
    let windows = |room: &Value| {
        let mut windows = every_day()["windows"].clone();
        for window in windows.as_array_mut().expect("a list") {
            for (member, value) in room.as_object().expect("an object") {
                window[member] = value.clone();
            }
        }
        json!({"windows": windows}).to_string()
    };
    let over = json!({"bufferAfterMinutes": 121, "maxBookingsPerDay": 0});
    steps.name("over", windows(&over));
    let refused = steps.run("PATCH {page} {over} => 400").await;
    let places = [
        "/windows/0/bufferAfterMinutes",
        "/windows/0/maxBookingsPerDay",
    ];
    assert_eq!(refused.refused_places()[..2], places);
    let room = json!({"bufferBeforeMinutes": 5, "bufferAfterMinutes": 10, "maxBookingsPerDay": 2});
    steps.name("room", windows(&room));
    let changed = "PATCH {page} {room} => 200 | /windows/0/bufferAfterMinutes is 10";
    steps.run(changed).await;

    // A day that is whole and still ahead: the day after tomorrow, in Seoul.
    let day = |slot: &Value| (slot["start"].as_i64().expect("millis") + 9 * HOUR) / (24 * HOUR);
    let before = offered(&mut steps).await;
    let whole = day(&before[0]) + 2;
    let of_the_day = |slots: &[Value]| -> Vec<Value> {
        let slots = slots.iter().filter(|slot| day(slot) == whole);
        slots.map(|slot| slot["start"].clone()).collect()
    };
    let starts = of_the_day(&before);
    let guests = [("ada", 10), ("bea", 11), ("cyd", 20), ("dee", 30)];
    name_claims(&mut steps, &guests.map(|(name, at)| (name, &starts[at])));
    let booked = "nobody: POST {book}/slots {ada} => 200";
    let booked = steps.run(booked).await.value();
    let hosted = steps.run("GET {page}/slots => 200").await.value();
    assert!(booked["id"].is_string(), "a booking's identifier is text");
    assert_eq!(
        hosted[0]["id"], booked["id"],
        "the booking as its host has it"
    );

    let left = of_the_day(&offered(&mut steps).await);
    let gone = starts.iter().filter(|start| !left.contains(start));
    let gone: Vec<&Value> = gone.collect();
    assert_eq!(gone, [&starts[9], &starts[10], &starts[11]]);
    let asked = "
nobody: POST {book}/slots {bea} => 409 | because slot_taken
nobody: POST {book}/slots {cyd} => 200
nobody: POST {book}/slots {dee} => 409 | because slot_taken";
    steps.run(asked).await;
    let after = offered(&mut steps).await;
    assert_eq!(of_the_day(&after), Vec::<Value>::new());
    assert!(!after.is_empty(), "the other days have room");
    ts.teardown().await;
}
