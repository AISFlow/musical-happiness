//! What an agent is told of boards as a whole: the numbers of one, the cards given to the
//! person across them, and the views of one.

use fvoci_model::add_days;
use serde_json::{Value, json};

use super::expansion::rpc_code;
use super::records::{each, here};
use crate::calendar_feed::{create_card, due_board};
use crate::common::{Setup, TEST_WORKSPACE_ID, TEST_WS, UNKNOWN_ID};
use crate::mcp::{agent_of, called, refused};
use crate::references::let_read;

/// The day `days` from today, in UTC.
pub(super) fn day(days: i64) -> String {
    let today = fvoci_model::day_at(
        fvoci_server::auth::now_millis(),
        &fvoci_model::TimeZone::default(),
    );
    add_days(&today.expect("today"), days).expect("a day")
}

/// The date value of a card due that day.
pub(super) fn due(days: i64) -> Value {
    json!({"from": day(days)})
}

#[tokio::test]
async fn the_cards_of_a_board_are_counted_and_the_persons_own_are_listed_across_boards() {
    let ts = Setup::native().start().await.init_basic().await;
    let (owner, other) = (&ts.client, &ts.client2);
    let (me, them) = (owner.me().await.id, other.me().await.id);
    let board = due_board(owner, TEST_WS, "private", "Release").await;
    let mut cards = Vec::new();
    for (title, person, due, status) in [
        ("late", &me, due(-3), "todo"),
        ("soon", &me, due(3), "todo"),
        ("far", &me, due(60), "todo"),
        ("done", &me, due(-5), "done"),
        ("theirs", &them, due(1), "todo"),
        ("undated", &String::new(), Value::Null, "todo"),
    ] {
        cards.push(create_card(owner, TEST_WS, &board, title, person, due, status).await);
    }
    let template = json!({"title": "template", "isTemplate": true,
                          "properties": {"assignee": me, "due": due(-9)}});
    owner
        .post(&format!("{TEST_WS}/boards/{board}/cards"), &template)
        .await
        .check_created();
    // Given to the person on a board they do not read.
    let hidden = due_board(other, TEST_WS, "private", "hidden-title").await;
    let unseen = create_card(other, TEST_WS, &hidden, "hidden", &me, due(1), "todo").await;
    let agent = agent_of(&ts, owner, "read", &[TEST_WORKSPACE_ID]).await;

    let numbers = called(
        &agent,
        "get_board_insights",
        &here(&json!({"boardId": board})),
    )
    .await;
    assert_eq!(
        numbers["cards"],
        json!({"total": 6, "completed": 1, "open": 5, "overdue": 1, "dueSoon": 2,
               "noDueDate": 1, "unassigned": 1, "completedPercent": 16}),
        "{numbers}"
    );
    assert_eq!(numbers["hasDoneRule"], true);
    let status = &numbers["byProperty"][0];
    assert_eq!(
        (&status["propertyId"], &status["unset"]),
        (&json!("status"), &json!(0))
    );
    assert_eq!(each(status, "options", "cards"), [5, 1]);
    assert_eq!(each(status, "options", "open"), [5, 0]);
    assert_eq!(
        numbers["byAssignee"],
        json!([{"userId": me, "cards": 4, "open": 3, "overdue": 1},
               {"userId": them, "cards": 1, "open": 1, "overdue": 0}])
    );

    for (more, given, has_more) in [
        (json!({}), vec!["late", "soon"], false),
        (json!({"daysAhead": 0}), vec!["late"], false),
        (json!({"daysAhead": 90}), vec!["late", "soon", "far"], false),
        (json!({"limit": 1}), vec!["late"], true),
    ] {
        let work = called(&agent, "list_my_work", &here(&more)).await;
        assert_eq!(each(&work, "cards", "title"), given, "{more}: {work}");
        assert_eq!(work["hasMore"], has_more, "{more}: {work}");
        assert_eq!(work["cards"][0]["overdueDays"], 3, "{work}");
        assert!(!work.to_string().contains(&unseen), "{work}");
    }
    for wrong in [
        json!({"daysAhead": 91}),
        json!({"limit": 0}),
        json!({"limit": 101}),
    ] {
        let code = rpc_code(&agent, "list_my_work", &here(&wrong)).await;
        assert_eq!(code, -32602, "{wrong}");
    }

    // Once the board is read, its card is the person's work as well.
    let_read(other, &hidden, &me).await;
    let work = called(&agent, "list_my_work", &here(&json!({}))).await;
    assert_eq!(
        each(&work, "cards", "title"),
        ["late", "hidden", "soon"],
        "{work}"
    );
    ts.teardown().await;
}

#[tokio::test]
async fn the_views_of_a_board_are_listed_with_what_its_cards_take() {
    let ts = Setup::native().start().await.init_basic().await;
    let board = due_board(&ts.client, TEST_WS, "private", "Release").await;
    let mut made = Vec::new();
    for title in ["Kanban", "Table"] {
        let view = json!({"title": title, "fields": {"viewType": "board"}});
        let view: Value = ts
            .client
            .post(&format!("{TEST_WS}/boards/{board}/views"), &view)
            .await
            .created_json();
        made.push(view["view"]["id"].clone());
    }
    let agent = agent_of(&ts, &ts.client, "read", &[TEST_WORKSPACE_ID]).await;
    let of_board = here(&json!({"boardId": board}));
    let listed = called(&agent, "list_board_views", &of_board).await;
    let ids = each(&listed, "views", "id");
    assert!(made.iter().all(|id| ids.contains(&id)), "{listed}");
    assert_eq!(
        each(&listed, "cardProperties", "id"),
        ["assignee", "due", "status"]
    );
    assert_eq!(listed["dueDatePropertyId"], "due");
    assert_eq!(listed["doneWhen"]["optionIds"], json!(["done"]));
    assert_eq!(listed["truncated"], false);
    let one = here(&json!({"boardId": board, "viewId": made[1]}));
    let one = called(&agent, "list_board_views", &one).await;
    assert_eq!(each(&one, "views", "title"), ["Table"]);
    // Of views past the text of an answer the first is given, and one asked for alone.
    let store = ts.app.store().system();
    let long = "UPDATE blocks SET title = repeat('x', 40000) WHERE type = 'view'";
    assert_eq!(store.execute_unchecked(long).await.expect("lengthened"), 2);
    for (view, truncated) in [(Value::Null, true), (made[1].clone(), false)] {
        let asked = here(&json!({"boardId": board, "viewId": view}));
        let told = called(&agent, "list_board_views", &asked).await;
        assert_eq!(each(&told, "views", "id").len(), 1);
        assert_eq!(told["truncated"], truncated, "{view}");
    }
    let none = here(&json!({"boardId": board, "viewId": UNKNOWN_ID}));
    assert_eq!(
        refused(&agent, "list_board_views", &none).await["status"],
        404
    );

    // One who is not on the private board is told nothing of it.
    let stranger = agent_of(&ts, &ts.client2, "read", &[TEST_WORKSPACE_ID]).await;
    for tool in ["get_board_insights", "list_board_views"] {
        let problem = refused(&stranger, tool, &of_board).await;
        assert!(
            problem["status"] == 403 || problem["status"] == 404,
            "{tool}: {problem}"
        );
        assert!(!problem.to_string().contains("Release"), "{problem}");
    }
    ts.teardown().await;
}

#[tokio::test]
async fn work_is_chosen_and_ordered_by_the_days_of_the_person_it_is_given_to() {
    const HOUR: i64 = 3_600_000;
    let ts = Setup::native().start().await.init_basic().await;
    let owner = &ts.client;
    let me = owner.me().await.id;
    let zone = "Pacific/Kiritimati";
    let settings = json!({"timeZone": zone});
    owner
        .patch("/users/me/settings", &settings)
        .await
        .check_ok();
    // Fourteen hours ahead of UTC, all year: the next midnight there.
    let there = fvoci_server::auth::now_millis() + 14 * HOUR;
    let midnight = (there.div_euclid(24 * HOUR) + 1) * 24 * HOUR - 14 * HOUR;
    let zone = zone.parse().expect("a zone");
    let today = fvoci_model::day_at(midnight - 1, &zone).expect("a day");
    let board = due_board(owner, TEST_WS, "private", "Release").await;
    for (title, due) in [
        ("tomorrow", json!(midnight)),
        ("today", json!(today)),
        ("tonight", json!(midnight - 1_000)),
        ("this morning", json!(midnight - 23 * HOUR)),
    ] {
        create_card(
            owner,
            TEST_WS,
            &board,
            title,
            &me,
            json!({"from": due}),
            "todo",
        )
        .await;
    }
    let agent = agent_of(&ts, owner, "read", &[TEST_WORKSPACE_ID]).await;
    let all = ["this morning", "tonight", "today"];
    for (limit, has_more) in [(3, false), (2, true)] {
        let asked = here(&json!({"daysAhead": 0, "limit": limit}));
        let work = called(&agent, "list_my_work", &asked).await;
        assert_eq!(each(&work, "cards", "title"), all[..limit], "{work}");
        assert_eq!(each(&work, "cards", "dueDate"), vec![&today; limit]);
        assert_eq!(work["hasMore"], has_more, "{work}");
    }
    ts.teardown().await;
}
