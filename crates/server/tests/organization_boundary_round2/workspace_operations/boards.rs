//! Positive parity for what a board computes (formulas and rollups) and for the office
//! hours booked onto a board.

use serde_json::{Value, json};

use super::Case;

/// A board with an estimate and a formula of it: its computed values read, and another
/// formula tried on it.
pub(super) async fn computed(case: &mut Case) {
    let made = case
        .run(
            "createBoard",
            &[],
            json!({
                "title": format!("{} plan", case.label),
                "visibility": "private",
                "cardProperties": [
                    {"id": "est", "name": "Estimate", "type": "number", "options": []},
                    {"id": "double", "name": "Double", "type": "formula", "options": [],
                     "formula": "prop(\"Estimate\") * 2"},
                ],
            }),
        )
        .await
        .value();
    let board = case.remember(&made, "id");
    let at = &[("boardId", board.as_str())];
    let card = case
        .run(
            "createCard",
            at,
            json!({"title": format!("{} estimate", case.label), "properties": {"est": "3"}}),
        )
        .await
        .value();
    let card = case.remember(&card, "id");
    case.present("getBoardComputed", at, &card).await;
    case.run(
        "previewBoardFormula",
        at,
        json!({"formula": "prop(\"Estimate\") + 1"}),
    )
    .await;
}

/// A booking page of a board of the founder's: made, listed and changed by its host,
/// read and booked by its address, which names nothing of the board or the host; the
/// slot booked listed and cancelled; the page given a new address and deleted. It offers
/// every day for 60 days, more slots than an address reads at once, so that both
/// founders read as many whenever they ask.
pub(super) async fn booking(case: &mut Case) {
    let made = case
        .run(
            "createBoard",
            &[],
            json!({"title": format!("{} office hours", case.label), "visibility": "private"}),
        )
        .await
        .value();
    let board = case.remember(&made, "id");
    let windows: Vec<Value> = (1..=7)
        .map(|weekday| json!({"weekday": weekday, "start": "00:00", "end": "23:40"}))
        .collect();
    let made = case
        .run(
            "createBookingPage",
            &[("boardId", board.as_str())],
            json!({"title": "Office hours", "timeZone": "Asia/Seoul", "windows": windows,
                "slotMinutes": 20, "daysAhead": 60, "enabled": true}),
        )
        .await
        .value();
    let page = case.remember(&made, "id");
    let token = made["token"].as_str().expect("the page's token").to_owned();
    case.present("listBookingPages", &[], &page).await;
    let of_page = &[("bookingPageId", page.as_str())];
    case.run(
        "updateBookingPage",
        of_page,
        json!({"description": "Ask anything"}),
    )
    .await;
    let address = &[("token", token.as_str())];
    let read = case.run("getPublicBookingPage", address, json!({})).await;
    for named in [&case.workspace, &case.user, &board] {
        assert!(
            !read.text().contains(named.as_str()),
            "a booking page's address names nothing of its board or its host"
        );
    }
    let start = read.value()["slots"][1]["start"].clone();
    case.run(
        "claimBookingSlot",
        address,
        json!({"slotStart": start, "name": "guest",
            "email": format!("{}-guest@example.test", case.label)}),
    )
    .await;
    let slots = case.run("listBookedSlots", of_page, json!({})).await;
    let slot = slots.value()[0]["id"]
        .as_str()
        .expect("the slot booked")
        .to_owned();
    let of_slot = &[("bookingPageId", page.as_str()), ("slotId", slot.as_str())];
    case.run("cancelBookedSlot", of_slot, json!({})).await;
    case.run("rotateBookingPageToken", of_page, json!({})).await;
    case.run("deleteBookingPage", of_page, json!({})).await;
}
