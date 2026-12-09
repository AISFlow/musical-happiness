//! API tests of the goals of a workspace (`/w/{workspaceId}/goals`): goals, key results
//! and check-ins over HTTP, a key result on a private board that a member who does not
//! read it never sees counted, a guest told what anybody else is, and Today asking for
//! the week's check-in of a goal its owner still reaches.

use fvoci_model::goal::{
    GOAL_SORT_ORDER_MAX, GoalCheckinPage, GoalDetail, GoalList, GoalView, KeyResultView,
    PostedGoalCheckin,
};
use fvoci_model::{AccountToday, Card, Container, ContainerVisibility, TimeEntryKind, new_id};
use fvoci_store::NewStoredTimeEntry;
use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::common::{Setup, TEST_WORKSPACE_ID, TEST_WS, TestServer};
use crate::guests::guest_of_the_workspace;

fn goals_path(rest: &str) -> String {
    format!("{TEST_WS}/goals{rest}")
}

async fn goal_of_user1(th: &TestServer, title: &str) -> GoalView {
    th.client
        .post(
            &goals_path(""),
            &json!({"title": title, "periodLabel": "2026 Q4"}),
        )
        .await
        .created_json()
}

/// A private board of user1 with `done` cards done of `all` (via `doneWhen`).
async fn private_board(
    th: &TestServer,
    title: &str,
    done: usize,
    all: usize,
) -> (Container, Vec<String>) {
    let board: Container = th
        .client
        .post(
            &format!("{TEST_WS}/boards"),
            &json!({
                "workspaceId": TEST_WORKSPACE_ID,
                "visibility": "private",
                "title": title,
                "cardProperties": [{
                    "id": "status",
                    "name": "Status",
                    "type": "select",
                    "options": [
                        {"id": "todo", "label": "Todo"},
                        {"id": "done", "label": "Done"},
                    ],
                }],
                "doneWhen": {"propertyId": "status", "optionIds": ["done"]},
            }),
        )
        .await
        .created_json();
    let mut card_ids = Vec::with_capacity(all);
    for index in 0..all {
        let status = if index < done { "done" } else { "todo" };
        let card: Card = th
            .client
            .post(
                &format!("{TEST_WS}/boards/{}/cards", board.id),
                &json!({
                    "title": format!("card {index}"),
                    "properties": {"status": status},
                }),
            )
            .await
            .created_json();
        card_ids.push(card.id);
    }
    (board, card_ids)
}

/// The problem of a response, without what differs between any two.
fn problem_of(response: &crate::common::ApiResponse) -> (StatusCode, Value) {
    let (status, mut body) = response.problem();
    if let Some(object) = body.as_object_mut() {
        object.remove("requestId");
        object.remove("instance");
    }
    (status, body)
}

/// The list finds the goal at risk by a word of its title, and a query of a status,
/// a flag, a parameter or a cursor that is none is refused; a goal not there is 404.
async fn the_list_filters_and_refuses_what_it_does_not_know(th: &TestServer, goal_id: &str) {
    let list: GoalList = th
        .client
        .get(&goals_path("?status=at_risk&q=beta"))
        .await
        .ok_json();
    assert_eq!(list.goals.len(), 1, "the at-risk goal alone");
    for bad in ["?status=red", "?includeArchived=yes", "?unknown=1"] {
        th.client.get(&goals_path(bad)).await.check_bad_request();
    }
    th.client
        .get(&goals_path(&format!("/{goal_id}/checkins?cursor=nope")))
        .await
        .check_bad_request();
    th.client
        .get(&goals_path(&format!("/{}", new_id())))
        .await
        .check_not_found();
}

/// A regular member cannot hijack `ownerUserId` to bypass `deleteGoal` 403, while the
/// owner and creator can reassign it; `sortOrder` is bounded to prevent bigint overflow.
async fn owner_reassignment_and_sort_order_are_guarded(
    th: &TestServer,
    goal_id: &str,
    kr_id: &str,
) {
    let user1_id = th.client.me().await.id;
    let user2_id = th.client2.me().await.id;
    th.client2
        .patch(
            &goals_path(&format!("/{goal_id}")),
            &json!({"ownerUserId": user2_id}),
        )
        .await
        .check_forbidden();
    th.client2
        .delete(&goals_path(&format!("/{goal_id}")))
        .await
        .check_forbidden();
    let handed: GoalView = th
        .client
        .patch(
            &goals_path(&format!("/{goal_id}")),
            &json!({"ownerUserId": format!(" {user2_id} ")}),
        )
        .await
        .ok_json();
    assert_eq!(
        handed.goal.owner_user_id, user2_id,
        "owner can hand off goal ownership"
    );
    let reclaimed: GoalView = th
        .client
        .patch(
            &goals_path(&format!("/{goal_id}")),
            &json!({"ownerUserId": user1_id}),
        )
        .await
        .ok_json();
    assert_eq!(
        reclaimed.goal.owner_user_id, user1_id,
        "creator can reclaim goal ownership"
    );
    for bad in [-1_i64, GOAL_SORT_ORDER_MAX + 1, i64::MAX] {
        th.client
            .patch(
                &goals_path(&format!("/{goal_id}")),
                &json!({"sortOrder": bad}),
            )
            .await
            .check_bad_request();
        th.client
            .patch(
                &goals_path(&format!("/{goal_id}/key-results/{kr_id}")),
                &json!({"sortOrder": bad}),
            )
            .await
            .check_bad_request();
    }
    th.client
        .patch(
            &goals_path(&format!("/{goal_id}")),
            &json!({"sortOrder": GOAL_SORT_ORDER_MAX}),
        )
        .await
        .check_ok();
    let after_max: GoalView = th
        .client
        .post(&goals_path(""), &json!({"title": "After max"}))
        .await
        .created_json();
    assert_eq!(
        after_max.goal.sort_order,
        GOAL_SORT_ORDER_MAX + 1,
        "new goal appends cleanly past GOAL_SORT_ORDER_MAX"
    );
}

#[tokio::test]
async fn goals_key_results_and_check_ins_round_trip() {
    let th = Setup::native().start().await.init_basic().await;
    let goal = goal_of_user1(&th, "Ship the beta").await;
    assert_eq!((goal.progress_percent, goal.needs_checkin), (0, true));
    let child: GoalView = th
        .client
        .post(
            &goals_path(""),
            &json!({"title": "Docs", "parentGoalId": goal.goal.id}),
        )
        .await
        .created_json();
    let kr: KeyResultView = th
        .client
        .post(
            &goals_path(&format!("/{}/key-results", goal.goal.id)),
            &json!({"title": "Pages", "targetValue": 10, "currentValue": 4}),
        )
        .await
        .created_json();
    assert_eq!(
        (kr.progress_percent, kr.source_readable, kr.live),
        (40.0, true, false)
    );
    let patched: KeyResultView = th
        .client
        .patch(
            &goals_path(&format!("/{}/key-results/{}", goal.goal.id, kr.id)),
            &json!({"currentValue": 5}),
        )
        .await
        .ok_json();
    assert_eq!(patched.progress_percent, 50.0);
    let elsewhere = goals_path(&format!("/{}/key-results/{}", child.goal.id, kr.id));
    th.client
        .patch(&elsewhere, &json!({"currentValue": 6}))
        .await
        .check_not_found();

    let posted: PostedGoalCheckin = th
        .client
        .post(
            &goals_path(&format!("/{}/checkins", goal.goal.id)),
            &json!({"status": "at_risk", "progressNote": "Half way", "blockersNote": "", "nextFocusNote": "Review"}),
        )
        .await
        .created_json();
    assert_eq!(
        (posted.checkin.progress_percent, posted.goal.needs_checkin),
        (50, false)
    );
    let page: GoalCheckinPage = th
        .client
        .get(&goals_path(&format!("/{}/checkins?limit=1", goal.goal.id)))
        .await
        .ok_json();
    assert_eq!((page.checkins.len(), page.next_cursor), (1, None));
    let detail: GoalDetail = th
        .client
        .get(&goals_path(&format!("/{}", goal.goal.id)))
        .await
        .ok_json();
    assert_eq!(
        (detail.child_goal_ids, detail.history.len()),
        (vec![child.goal.id.clone()], 1)
    );

    the_list_filters_and_refuses_what_it_does_not_know(&th, &goal.goal.id).await;

    let checkin = goals_path(&format!("/{}/checkins/{}", goal.goal.id, posted.checkin.id));
    th.client2.delete(&checkin).await.check_forbidden();
    th.client2
        .delete(&goals_path(&format!("/{}", goal.goal.id)))
        .await
        .check_forbidden();
    owner_reassignment_and_sort_order_are_guarded(&th, &goal.goal.id, &kr.id).await;
    th.client.delete(&checkin).await.check_no_content();
    th.client
        .delete(&goals_path(&format!(
            "/{}/key-results/{}",
            goal.goal.id, kr.id
        )))
        .await
        .check_no_content();
    th.client
        .delete(&goals_path(&format!("/{}", goal.goal.id)))
        .await
        .check_no_content();
    let detail: GoalDetail = th
        .client
        .get(&goals_path(&format!("/{}", child.goal.id)))
        .await
        .ok_json();
    assert_eq!(detail.view.goal.parent_goal_id, None);
    th.teardown().await;
}

#[tokio::test]
async fn a_key_result_on_a_private_board_is_counted_only_for_who_reads_the_board() {
    let th = Setup::native().start().await.init_basic().await;
    let (board, card_ids) = private_board(&th, "Secret launch board", 1, 4).await;
    let goal = goal_of_user1(&th, "Launch").await;
    let krs = goals_path(&format!("/{}/key-results", goal.goal.id));
    let kr: KeyResultView = th
        .client
        .post(&krs, &json!({"title": "Cards done", "targetValue": 4, "sourceKind": "board_cards_done", "sourceContainerId": board.id}))
        .await
        .created_json();
    assert_eq!((kr.current_value, kr.live), (1.0, true));
    assert_eq!(kr.source_title.as_deref(), Some("Secret launch board"));

    // User2 works in the workspace but does not read the private board: naming it is
    // refused exactly as naming a board that is not there.
    let named = |board_id: &str| json!({"title": "Peek", "targetValue": 4, "sourceKind": "board_cards_done", "sourceContainerId": board_id});
    let hidden = th.client2.post(&krs, &named(&board.id)).await;
    let absent = th.client2.post(&krs, &named(&new_id())).await;
    hidden.check_bad_request();
    assert_eq!(problem_of(&hidden), problem_of(&absent));

    for card_id in &card_ids[1..] {
        th.client
            .patch(
                &format!("{TEST_WS}/cards/{card_id}"),
                &json!({"updatedProperties": {"status": "done"}}),
            )
            .await
            .check_ok();
    }
    let as_user1: GoalList = th.client.get(&goals_path("")).await.ok_json();
    assert_eq!(
        as_user1.goals[0].key_results[0].current_value, 4.0,
        "live for a reader"
    );
    let response = th.client2.get(&goals_path("")).await;
    let text = response.text();
    assert!(
        !text.contains(&board.id) && !text.contains("Secret launch board"),
        "{text}"
    );
    let as_user2: GoalList = response.ok_json();
    let seen = &as_user2.goals[0].key_results[0];
    assert_eq!(
        (seen.current_value, seen.live, seen.source_readable),
        (1.0, false, false)
    );
    // User2 cannot forge currentValue on a live KR to overwrite the synced snapshot.
    th.client2
        .patch(
            &goals_path(&format!("/{}/key-results/{}", goal.goal.id, kr.id)),
            &json!({"currentValue": 4}),
        )
        .await
        .check_bad_request();
    th.client2
        .post(
            &krs,
            &json!({"title": "Forged hours", "sourceKind": "time_hours", "targetValue": 10, "currentValue": 5}),
        )
        .await
        .check_bad_request();
    let posted: PostedGoalCheckin = th
        .client2
        .post(
            &goals_path(&format!("/{}/checkins", goal.goal.id)),
            &json!({"status": "on_track"}),
        )
        .await
        .created_json();
    assert_eq!(
        posted.checkin.progress_percent, 25,
        "the value last synced, never the board's"
    );
    th.teardown().await;
}

#[tokio::test]
async fn a_guest_is_told_the_goals_are_not_there_and_today_asks_for_the_check_in() {
    let th = Setup::native().start().await.init_basic().await;
    let goal = goal_of_user1(&th, "Weekly").await;
    let today: AccountToday = th.client.get("/users/me/today").await.ok_json();
    let due: Vec<&str> = today
        .due_goal_checkins
        .iter()
        .map(|item| item.goal_id.as_str())
        .collect();
    assert_eq!(due, [goal.goal.id.as_str()]);
    let theirs: GoalView = th
        .client2
        .post(&goals_path(""), &json!({"title": "User2's"}))
        .await
        .created_json();
    let other: AccountToday = th.client2.get("/users/me/today").await.ok_json();
    assert_eq!(other.due_goal_checkins[0].goal_id, theirs.goal.id);
    th.client
        .post(
            &goals_path(&format!("/{}/checkins", goal.goal.id)),
            &json!({"status": "on_track"}),
        )
        .await
        .check_created();
    let today: AccountToday = th.client.get("/users/me/today").await.ok_json();
    assert!(today.due_goal_checkins.is_empty(), "checked in this week");

    guest_of_the_workspace(&th).await;
    let demoted: AccountToday = th.client2.get("/users/me/today").await.ok_json();
    assert!(
        demoted.due_goal_checkins.is_empty(),
        "a guest is asked for no check-in of the goals they no longer reach"
    );
    let as_guest = th.client2.get(&goals_path("")).await;
    let nowhere = th.client2.get(&format!("/w/{}/goals", new_id())).await;
    as_guest.check_not_found();
    assert_eq!(problem_of(&as_guest), problem_of(&nowhere));
    th.teardown().await;
}

#[tokio::test]
async fn workspace_wide_time_hours_rolls_up_readable_boards_and_courses_excluding_private() {
    const FEB_1: i64 = 1_769_904_000_000;
    const HALF_HOUR: i64 = 1_800_000;
    let th = Setup::native().start().await.init_basic().await;
    let user1 = th.client.me().await.id;
    let readable_board: Container = th
        .client
        .create_board(&Container {
            workspace_id: TEST_WORKSPACE_ID.to_owned(),
            visibility: ContainerVisibility::Open,
            title: "Open delivery board".to_owned(),
            ..Container::default()
        })
        .await
        .created_json();
    let readable_course: Value = th
        .client
        .post(
            &format!("{TEST_WS}/courses"),
            &json!({"visibility": "open", "title": "Rust study course"}),
        )
        .await
        .created_json();
    let course_id = readable_course["id"].as_str().expect("course id");
    let hidden_private_board: Container = th
        .client2
        .create_board(&Container {
            workspace_id: TEST_WORKSPACE_ID.to_owned(),
            visibility: ContainerVisibility::Private,
            title: "User2 private board".to_owned(),
            ..Container::default()
        })
        .await
        .created_json();

    for (container, half_hours, offset_hours) in [
        (Some(readable_board.id.as_str()), 4_i64, 0_i64), // 2.0h on readable board
        (Some(course_id), 3_i64, 4_i64),                  // 1.5h on readable course
        (Some(hidden_private_board.id.as_str()), 8_i64, 8_i64), // 4.0h on unreadable private board
        (None, 2_i64, 16_i64),                            // 1.0h workspace-wide
    ] {
        let start = FEB_1 + offset_hours * 2 * HALF_HOUR;
        let end = start + half_hours * HALF_HOUR;
        th.app
            .store()
            .create_time_entry(
                &user1,
                &NewStoredTimeEntry {
                    workspace_id: Some(TEST_WORKSPACE_ID),
                    container_id: container,
                    block_id: None,
                    target_kind: None,
                    target_title: None,
                    kind: TimeEntryKind::Work,
                    note: "",
                },
                start,
                end,
                start,
            )
            .await
            .expect("a time entry");
    }

    let goal: GoalView = th
        .client
        .post(
            &goals_path(""),
            &json!({
                "title": "Focus hours",
                "startDate": "2026-01-01",
                "dueDate": "2026-03-31"
            }),
        )
        .await
        .created_json();
    let kr: KeyResultView = th
        .client
        .post(
            &goals_path(&format!("/{}/key-results", goal.goal.id)),
            &json!({"title": "Deep work", "sourceKind": "time_hours", "targetValue": 10}),
        )
        .await
        .created_json();
    assert_eq!(
        (kr.current_value, kr.live, kr.source_readable),
        (4.5, true, true),
        "2.0h board + 1.5h course + 1.0h workspace-wide, excluding 4.0h unreadable private board"
    );
    let listed: GoalList = th.client.get(&goals_path("")).await.ok_json();
    assert_eq!(listed.goals[0].key_results[0].current_value, 4.5);
    let detail: GoalDetail = th
        .client
        .get(&goals_path(&format!("/{}", goal.goal.id)))
        .await
        .ok_json();
    assert_eq!(detail.view.key_results[0].current_value, 4.5);
    th.teardown().await;
}
