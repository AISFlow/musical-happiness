//! What an agent is told of the person's review cards as a whole and of their time, and
//! what it changes of a card: how well it was recalled, and what it says.

use serde_json::{Value, json};

use super::boards::due;
use super::expansion::rpc_code;
use super::records::{each, here};
use super::walls::asked_of_all;
use crate::api_tokens::agent_writing;
use crate::calendar_feed::{create_card, due_board};
use crate::common::{Setup, TEST_WORKSPACE_ID, TEST_WS, UNKNOWN_ID};
use crate::mcp::{agent_of, called, refused};
use crate::obsidian_vault::wiki_of;
use crate::plans::{on, set_plan};

const DAY: i64 = 86_400_000;
const MINUTE: i64 = 60_000;

#[tokio::test]
async fn review_cards_are_counted_rated_and_changed_by_their_owner_alone() {
    let ts = Setup::native().start().await.init_basic().await;
    let deck = wiki_of(&ts.client, TEST_WS, "Deck").await;
    let reader = agent_of(&ts, &ts.client, "read", &[TEST_WORKSPACE_ID]).await;
    let writer = agent_writing(&ts, &ts.client).await;
    let mut cards = Vec::new();
    for more in [json!({"deckContainerId": deck}), json!({})] {
        let mut card = here(&more);
        card["cardKind"] = json!("cloze");
        card["front"] = json!("{{c1::Seoul}} is on the {{c2::Han}}");
        let made = called(&writer, "create_review_card", &card).await;
        cards.push(made["card"]["id"].clone());
    }

    let rated = here(&json!({"cardId": cards[0], "rating": "good"}));
    let changed = here(&json!({"cardId": cards[1], "clozeIndex": 2, "tags": ["river"]}));
    let other = agent_writing(&ts, &ts.client2).await;
    for (tool, arguments) in [
        ("review_fsrs_card", &rated),
        ("update_review_card", &changed),
    ] {
        let denied = refused(&reader, tool, arguments).await;
        assert_eq!(denied["reason"], "token_scope_insufficient", "{tool}");
        let denied = refused(&other, tool, arguments).await;
        assert_eq!(denied["status"], 404, "{tool}: {denied}");
    }
    let reviewed = called(&writer, "review_fsrs_card", &rated).await;
    assert_eq!(reviewed["card"]["reps"], 1, "{reviewed}");
    let card = called(&writer, "update_review_card", &changed).await;
    assert_eq!(
        (&card["card"]["clozeIndex"], &card["card"]["tags"]),
        (&json!(2), &json!(["river"])),
        "{card}"
    );

    let all = called(&reader, "get_fsrs_stats", &here(&json!({}))).await;
    let numbers = json!([all["dueCount"], all["totalCount"], all["canUseFsrs"]]);
    assert_eq!(numbers, json!([1, 2, true]), "{all}");
    let counted = &all["counted"];
    assert_eq!(
        (&counted["total"], &counted["due"], &counted["new"]),
        (&json!(2), &json!(1), &json!(1)),
        "{all}"
    );
    let of_deck = here(&json!({"deckContainerId": deck}));
    let of_deck = called(&reader, "get_fsrs_stats", &of_deck).await;
    assert_eq!(
        (&of_deck["counted"]["total"], &of_deck["counted"]["new"]),
        (&json!(1), &json!(0)),
        "{of_deck}"
    );
    let theirs = called(&other, "get_fsrs_stats", &here(&json!({}))).await;
    assert_eq!(theirs["totalCount"], 0, "{theirs}");

    for (tool, wrong) in [
        ("review_fsrs_card", json!({"cardId": cards[0], "rating": 3})),
        ("update_review_card", json!({"cardId": cards[0]})),
        (
            "update_review_card",
            json!({"cardId": cards[0], "suspended": true}),
        ),
    ] {
        let code = rpc_code(&writer, tool, &here(&wrong)).await;
        assert_eq!(code, -32602, "{tool} {wrong}");
    }
    // What the card itself does not allow is refused as the route refuses it.
    for wrong in [json!({"clozeIndex": 3}), json!({"front": "no cloze"})] {
        let mut wrong = here(&wrong);
        wrong["cardId"] = cards[0].clone();
        let denied = refused(&writer, "update_review_card", &wrong).await;
        assert_eq!(denied["status"], 400, "{denied}");
    }
    ts.teardown().await;
}

#[tokio::test]
async fn without_the_plan_review_cards_are_counted_and_not_changed() {
    let ts = Setup::native()
        .configure(on)
        .start()
        .await
        .init_basic()
        .await;
    set_plan(&ts, "tier", "'edu'").await;
    let writer = agent_writing(&ts, &ts.client).await;
    let card = here(&json!({"cardKind": "qa", "front": "Q", "back": "A"}));
    let made = called(&writer, "create_review_card", &card).await;
    let id = &made["card"]["id"];
    set_plan(&ts, "tier", "'free'").await;
    for (tool, arguments) in [
        ("review_fsrs_card", json!({"cardId": id, "rating": "easy"})),
        ("update_review_card", json!({"cardId": id, "back": "B"})),
    ] {
        let denied = refused(&writer, tool, &here(&arguments)).await;
        assert_eq!(
            (&denied["status"], &denied["reason"]),
            (&json!(403), &json!("plan_limit")),
            "{tool}: {denied}"
        );
    }
    let told = called(&writer, "get_fsrs_stats", &here(&json!({}))).await;
    assert_eq!(
        (&told["totalCount"], &told["counted"]["new"]),
        (&json!(1), &json!(1)),
        "neither changed it: {told}"
    );
    // No other tool asks the plan, as no route of theirs does.
    for (tool, arguments) in asked_of_all(UNKNOWN_ID) {
        called(&writer, tool, &here(&arguments)).await;
    }
    ts.teardown().await;
}

#[tokio::test]
async fn time_is_summed_up_for_its_owner_within_the_window_and_the_running_timer_told() {
    let ts = Setup::native().start().await.init_basic().await;
    let owner = &ts.client;
    let me = owner.me().await.id;
    let board = due_board(owner, TEST_WS, "private", "Release").await;
    let card = create_card(owner, TEST_WS, &board, "Build", &me, due(1), "todo").await;
    let writer = agent_writing(&ts, owner).await;
    let (from, to) = (100 * DAY, 101 * DAY - 1);
    for (target, kind, start, end) in [
        // Begun the day before: a half hour of it is in the window.
        (
            json!({"blockId": card}),
            "work",
            from - 30 * MINUTE,
            from + 30 * MINUTE,
        ),
        (json!({}), "study", from + 60 * MINUTE, from + 80 * MINUTE),
        (json!({}), "work", to + DAY, to + 2 * DAY),
    ] {
        let mut entry = here(&target);
        entry["kind"] = json!(kind);
        entry["startedAt"] = json!(start);
        entry["endedAt"] = json!(end);
        called(&writer, "save_time_entry", &entry).await;
    }
    let reader = agent_of(&ts, owner, "read", &[TEST_WORKSPACE_ID]).await;
    let window = json!({"from": from, "to": to});
    let told = called(&reader, "get_time_summary", &here(&window)).await;
    assert_eq!(told["userId"], me);
    assert_eq!(told["totalMinutes"], 50, "{told}");
    assert_eq!(told["summary"]["count"], 2, "{told}");
    assert_eq!(told["truncated"], false);
    assert_eq!(
        each(&told, "byContainer", "title"),
        [&json!("Release"), &Value::Null]
    );
    assert_eq!(each(&told, "byContainer", "minutes"), [30, 20]);
    assert_eq!(told["byItem"][0]["title"], "Build", "{told}");
    assert_eq!(
        told["byDay"],
        json!([{"date": "1970-04-11", "minutes": 50}])
    );
    let of_board = json!({"from": from, "to": to, "containerId": board});
    let of_board = called(&reader, "get_time_summary", &here(&of_board)).await;
    assert_eq!(of_board["totalMinutes"], 30, "{of_board}");
    for wrong in [
        json!({"from": from}),
        json!({"from": to, "to": from}),
        json!({"from": -1, "to": from}),
        json!({"from": 0, "to": 92 * DAY + 1}),
    ] {
        let code = rpc_code(&reader, "get_time_summary", &here(&wrong)).await;
        assert_eq!(code, -32602, "{wrong}");
    }

    let nothing = json!({"entry": null, "elapsedMinutes": null});
    let idle = called(&reader, "get_active_timer", &here(&json!({}))).await;
    assert_eq!(idle, nothing);
    owner
        .post(
            "/users/me/time/start",
            &json!({"workspaceId": TEST_WORKSPACE_ID, "blockId": card, "kind": "work",
                    "note": ""}),
        )
        .await
        .check_created();
    let running = called(&reader, "get_active_timer", &here(&json!({}))).await;
    assert_eq!(running["entry"]["blockId"], card, "{running}");
    assert_eq!(running["elapsedMinutes"], 0);
    let now = fvoci_server::auth::now_millis();
    let today = json!({"from": now - DAY, "to": now + DAY});
    let told = called(&reader, "get_time_summary", &here(&today)).await;
    assert_eq!(
        (&told["totalMinutes"], &told["byItem"]),
        (&json!(0), &json!([])),
        "a running timer counts once it is stopped: {told}"
    );

    // Another member is told of their own time alone, which is none.
    let other = agent_of(&ts, &ts.client2, "read", &[TEST_WORKSPACE_ID]).await;
    let told = called(&other, "get_time_summary", &here(&window)).await;
    assert_eq!(told["totalMinutes"], 0, "{told}");
    assert_eq!(told["byContainer"], json!([]), "{told}");
    let idle = called(&other, "get_active_timer", &here(&json!({}))).await;
    assert_eq!(idle, nothing);
    let unknown = here(&json!({"deckContainerId": UNKNOWN_ID}));
    assert_eq!(
        refused(&other, "get_fsrs_stats", &unknown).await["status"],
        404
    );
    ts.teardown().await;
}

#[tokio::test]
async fn the_running_timer_is_told_of_whatever_was_logged_to_a_time_to_come() {
    let ts = Setup::native().start().await.init_basic().await;
    let board = due_board(&ts.client, TEST_WS, "private", "Release").await;
    let start = json!({"workspaceId": TEST_WORKSPACE_ID, "containerId": board, "kind": "work",
                       "note": ""});
    let started = ts.client.post("/users/me/time/start", &start).await;
    started.check_created();
    // As many as one read of the entries holds, each begun after the timer.
    let store = ts.app.store().system();
    let seeded = store.execute_unchecked(
        "INSERT INTO time_entries (id, org_id, user_id, workspace_id, kind, started_at, \
             ended_at, created_at, updated_at) \
         SELECT gen_random_uuid(), org_id, user_id, workspace_id, kind, \
             started_at + n * interval '1 day', started_at + (n + 1) * interval '1 day', \
             created_at, updated_at \
         FROM time_entries CROSS JOIN generate_series(1, 1000) AS n",
    );
    seeded.await.expect("seeded");
    let reader = agent_of(&ts, &ts.client, "read", &[TEST_WORKSPACE_ID]).await;
    let running = called(&reader, "get_active_timer", &here(&json!({}))).await;
    assert_eq!(running["entry"]["containerId"], board, "{running}");
    assert_eq!(running["entry"]["endedAt"], Value::Null, "{running}");
    ts.teardown().await;
}

#[tokio::test]
async fn a_time_summary_leaves_an_entry_out_past_the_five_thousandth_alone() {
    let ts = Setup::native().start().await.init_basic().await;
    let writer = agent_writing(&ts, &ts.client).await;
    let from = 100 * DAY;
    let save = async |minute: i64| {
        let start = from + minute * MINUTE;
        let entry = json!({"kind": "work", "startedAt": start, "endedAt": start + MINUTE});
        called(&writer, "save_time_entry", &here(&entry)).await
    };
    save(0).await;
    let store = ts.app.store().system();
    let seeded = store.execute_unchecked(
        "INSERT INTO time_entries (id, org_id, user_id, workspace_id, kind, started_at, \
             ended_at, created_at, updated_at) \
         SELECT gen_random_uuid(), org_id, user_id, workspace_id, kind, \
             started_at + n * interval '1 minute', ended_at + n * interval '1 minute', \
             created_at, updated_at \
         FROM time_entries CROSS JOIN generate_series(1, 4999) AS n",
    );
    assert_eq!(seeded.await.expect("seeded"), 4_999);
    let window = here(&json!({"from": from, "to": from + 10 * DAY}));
    for (minutes, truncated) in [(5_000, false), (5_001, true)] {
        let told = called(&writer, "get_time_summary", &window).await;
        assert_eq!(told["totalMinutes"], minutes);
        assert_eq!(told["byContainer"][0]["minutes"], 5_000);
        assert_eq!(told["truncated"], truncated, "{minutes}");
        save(minutes).await;
    }
    ts.teardown().await;
}
