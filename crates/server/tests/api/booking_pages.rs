//! Office hours: a member makes a booking page of a board; whoever holds its address
//! reads the times it offers and nothing else, and books one, which becomes a card made
//! by nobody; a slot is booked once (409 `slot_taken` for the other), and an address
//! given a new token, or a body too big, is refused as the routes of a form refuse it.

use fvoci_model::{Card, Container};
use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::common::{Setup, TEST_WORKSPACE_ID, TEST_WS, TestServer};
use crate::guests::guest_of_the_workspace;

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

fn every_day() -> Value {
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

fn claim(name: &str, start: &Value) -> Value {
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
    assert_eq!(card.properties["due"]["from"], first, "due at the slot");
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
