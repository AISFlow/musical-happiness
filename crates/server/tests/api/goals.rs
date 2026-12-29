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
use serde_json::Value;

use crate::common::{Setup, TEST_WORKSPACE_ID, TestServer};
use crate::guests::guest_of_the_workspace;
use crate::steps::Steps;

/// The steps of a server, in which `{goals}` is where the goals of the workspace are
/// and `{none}` an identifier of nothing.
fn steps_of(th: &TestServer) -> Steps {
    let mut steps = Steps::of(th);
    steps.name("goals", steps.filled("{ws}/goals"));
    steps.name("none", new_id());
    steps
}

/// A goal of user1 for the last quarter of 2026, `{goal}` in the steps.
async fn goal_of_user1(steps: &mut Steps, title: &str) -> GoalView {
    steps.name("title", title);
    let made = r#"POST {goals} {"title": "{title}", "periodLabel": "2026 Q4"} => 201
    | goal=/goal/id"#;
    steps.run(made).await.json()
}

/// A private board of user1, `{board}`, with `done` cards done of `all` (via `doneWhen`).
async fn private_board(steps: &mut Steps, title: &str, done: usize, all: usize) -> Vec<String> {
    steps.name("title", title);
    let board = r#"POST {ws}/boards {"workspaceId": "{workspace}", "visibility": "private",
    "title": "{title}", "cardProperties": [{"id": "status", "name": "Status", "type": "select",
        "options": [{"id": "todo", "label": "Todo"}, {"id": "done", "label": "Done"}]}],
    "doneWhen": {"propertyId": "status", "optionIds": ["done"]}} => 201 | board=/id"#;
    steps.run(board).await.json::<Container>();
    let mut card_ids = Vec::with_capacity(all);
    for index in 0..all {
        steps.name("index", index.to_string());
        steps.name("status", if index < done { "done" } else { "todo" });
        let card = r#"POST {ws}/boards/{board}/cards
    {"title": "card {index}", "properties": {"status": "{status}"}} => 201"#;
        card_ids.push(steps.run(card).await.json::<Card>().id);
    }
    card_ids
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
async fn the_list_filters_and_refuses_what_it_does_not_know(steps: &mut Steps) {
    let at_risk = "GET {goals}?status=at_risk&q=beta => 200";
    let list: GoalList = steps.run(at_risk).await.json();
    assert_eq!(list.goals.len(), 1, "the at-risk goal alone");
    let asked = "
GET {goals}?status=red => 400
GET {goals}?includeArchived=yes => 400
GET {goals}?unknown=1 => 400
GET {goals}/{goal}/checkins?cursor=nope => 400
GET {goals}/{none} => 404";
    steps.run(asked).await;
}

/// A regular member cannot hijack `ownerUserId` to bypass `deleteGoal` 403, while the
/// owner and creator can reassign it; `sortOrder` is bounded to prevent bigint overflow.
async fn owner_reassignment_and_sort_order_are_guarded(th: &TestServer, steps: &mut Steps) {
    steps.name("user1", th.client.me().await.id);
    steps.name("user2", th.client2.me().await.id);
    let asked = r#"
member: PATCH {goals}/{goal} {"ownerUserId": "{user2}"} => 403
member: DELETE {goals}/{goal} => 403
# The owner can hand off the ownership of the goal.
PATCH {goals}/{goal} {"ownerUserId": " {user2} "} => 200 | /goal/ownerUserId is "{user2}""#;
    steps.run(asked).await.json::<GoalView>();
    // Its creator can reclaim it.
    let reclaimed = r#"PATCH {goals}/{goal} {"ownerUserId": "{user1}"} => 200
    | /goal/ownerUserId is "{user1}""#;
    steps.run(reclaimed).await.json::<GoalView>();
    for bad in [-1_i64, GOAL_SORT_ORDER_MAX + 1, i64::MAX] {
        steps.name("bad", bad.to_string());
        let asked = r#"
PATCH {goals}/{goal} {"sortOrder": {bad}} => 400
PATCH {goals}/{goal}/key-results/{kr} {"sortOrder": {bad}} => 400"#;
        steps.run(asked).await;
    }
    steps.name("most", GOAL_SORT_ORDER_MAX.to_string());
    let asked = r#"
PATCH {goals}/{goal} {"sortOrder": {most}} => 200
POST {goals} {"title": "After max"} => 201"#;
    let after_max: GoalView = steps.run(asked).await.json();
    // A new goal appends cleanly past GOAL_SORT_ORDER_MAX.
    let appended = after_max.goal.sort_order;
    assert_eq!(appended, GOAL_SORT_ORDER_MAX + 1, "past the most");
}

#[tokio::test]
async fn goals_key_results_and_check_ins_round_trip() {
    let th = Setup::native().start().await.init_basic().await;
    let mut steps = steps_of(&th);
    let goal = goal_of_user1(&mut steps, "Ship the beta").await;
    assert_eq!((goal.progress_percent, goal.needs_checkin), (0, true));
    let child = r#"POST {goals} {"title": "Docs", "parentGoalId": "{goal}"} => 201
    | child=/goal/id"#;
    steps.run(child).await.json::<GoalView>();
    let kr = r#"POST {goals}/{goal}/key-results
    {"title": "Pages", "targetValue": 10, "currentValue": 4} => 201 | kr=/id"#;
    let kr: KeyResultView = steps.run(kr).await.json();
    let made = (kr.progress_percent, kr.source_readable, kr.live);
    assert_eq!(made, (40.0, true, false));
    let patched = r#"PATCH {goals}/{goal}/key-results/{kr} {"currentValue": 5} => 200"#;
    let patched: KeyResultView = steps.run(patched).await.json();
    assert_eq!(patched.progress_percent, 50.0);
    let asked = r#"
PATCH {goals}/{child}/key-results/{kr} {"currentValue": 6} => 404
POST {goals}/{goal}/checkins {"status": "at_risk", "progressNote": "Half way",
    "blockersNote": "", "nextFocusNote": "Review"} => 201 | checkin=/checkin/id"#;
    let posted: PostedGoalCheckin = steps.run(asked).await.json();
    let after = (posted.checkin.progress_percent, posted.goal.needs_checkin);
    assert_eq!(after, (50, false));
    let page = "GET {goals}/{goal}/checkins?limit=1 => 200";
    let page: GoalCheckinPage = steps.run(page).await.json();
    assert_eq!((page.checkins.len(), page.next_cursor), (1, None));
    let detail: GoalDetail = steps.run("GET {goals}/{goal} => 200").await.json();
    let below = (detail.child_goal_ids, detail.history.len());
    assert_eq!(below, (vec![steps.named("child").to_owned()], 1));

    the_list_filters_and_refuses_what_it_does_not_know(&mut steps).await;

    let asked = "
member: DELETE {goals}/{goal}/checkins/{checkin} => 403
member: DELETE {goals}/{goal} => 403";
    steps.run(asked).await;
    owner_reassignment_and_sort_order_are_guarded(&th, &mut steps).await;
    let asked = "
DELETE {goals}/{goal}/checkins/{checkin} => 204
DELETE {goals}/{goal}/key-results/{kr} => 204
DELETE {goals}/{goal} => 204
GET {goals}/{child} => 200";
    let detail: GoalDetail = steps.run(asked).await.json();
    assert_eq!(detail.view.goal.parent_goal_id, None);
    th.teardown().await;
}

#[tokio::test]
async fn a_key_result_on_a_private_board_is_counted_only_for_who_reads_the_board() {
    let th = Setup::native().start().await.init_basic().await;
    let mut steps = steps_of(&th);
    let card_ids = private_board(&mut steps, "Secret launch board", 1, 4).await;
    goal_of_user1(&mut steps, "Launch").await;
    steps.name("krs", steps.filled("{goals}/{goal}/key-results"));
    let kr = r#"POST {krs} {"title": "Cards done", "targetValue": 4,
    "sourceKind": "board_cards_done", "sourceContainerId": "{board}"} => 201 | kr=/id"#;
    let kr: KeyResultView = steps.run(kr).await.json();
    assert_eq!((kr.current_value, kr.live), (1.0, true));
    assert_eq!(kr.source_title.as_deref(), Some("Secret launch board"));

    // User2 works in the workspace but does not read the private board: naming it is
    // refused exactly as naming a board that is not there.
    let hidden = r#"member: POST {krs} {"title": "Peek", "targetValue": 4,
    "sourceKind": "board_cards_done", "sourceContainerId": "{board}"} => 400"#;
    let hidden = steps.run(hidden).await;
    let absent = r#"member: POST {krs} {"title": "Peek", "targetValue": 4,
    "sourceKind": "board_cards_done", "sourceContainerId": "{none}"}"#;
    let absent = steps.ask(absent).await;
    assert_eq!(problem_of(&hidden), problem_of(&absent));

    let rest: Vec<&str> = card_ids[1..].iter().map(String::as_str).collect();
    let done = r#"PATCH {ws}/cards/{card} {"updatedProperties": {"status": "done"}} => 200"#;
    steps.each("card", &rest, done).await;
    let as_user1: GoalList = steps.run("GET {goals} => 200").await.json();
    let live = as_user1.goals[0].key_results[0].current_value;
    assert_eq!(live, 4.0, "live for a reader");
    let as_user2 = "member: GET {goals} => 200 | without {board}
    | without Secret launch board";
    let as_user2: GoalList = steps.run(as_user2).await.json();
    let seen = &as_user2.goals[0].key_results[0];
    let shown = (seen.current_value, seen.live, seen.source_readable);
    assert_eq!(shown, (1.0, false, false));
    let asked = r#"
# User2 cannot forge currentValue on a live KR to overwrite the synced snapshot.
member: PATCH {krs}/{kr} {"currentValue": 4} => 400
member: POST {krs} {"title": "Forged hours", "sourceKind": "time_hours",
    "targetValue": 10, "currentValue": 5} => 400
member: POST {goals}/{goal}/checkins {"status": "on_track"} => 201"#;
    let posted: PostedGoalCheckin = steps.run(asked).await.json();
    // The value last synced, never the board's.
    assert_eq!(posted.checkin.progress_percent, 25, "the value last synced");
    th.teardown().await;
}

#[tokio::test]
async fn a_guest_is_told_the_goals_are_not_there_and_today_asks_for_the_check_in() {
    let th = Setup::native().start().await.init_basic().await;
    let mut steps = steps_of(&th);
    let goal = goal_of_user1(&mut steps, "Weekly").await;
    let today: AccountToday = steps.run("GET /users/me/today => 200").await.json();
    let due = today.due_goal_checkins.iter();
    let due: Vec<&str> = due.map(|item| item.goal_id.as_str()).collect();
    assert_eq!(due, [goal.goal.id.as_str()]);
    let theirs = r#"member: POST {goals} {"title": "User2's"} => 201 | theirs=/goal/id"#;
    steps.run(theirs).await.json::<GoalView>();
    let other = r#"member: GET /users/me/today => 200
    | /dueGoalCheckins/0/goalId is "{theirs}""#;
    steps.run(other).await.json::<AccountToday>();
    let asked = r#"
POST {goals}/{goal}/checkins {"status": "on_track"} => 201
# Checked in this week.
GET /users/me/today => 200 | /dueGoalCheckins is []"#;
    steps.run(asked).await.json::<AccountToday>();

    guest_of_the_workspace(&th).await;
    // A guest is asked for no check-in of the goals they no longer reach.
    let demoted = "member: GET /users/me/today => 200 | /dueGoalCheckins is []";
    steps.run(demoted).await.json::<AccountToday>();
    let as_guest = steps.run("member: GET {goals} => 404").await;
    let nowhere = steps.ask("member: GET /w/{none}/goals").await;
    assert_eq!(problem_of(&as_guest), problem_of(&nowhere));
    th.teardown().await;
}

#[tokio::test]
async fn workspace_wide_time_hours_rolls_up_readable_boards_and_courses_excluding_private() {
    const FEB_1: i64 = 1_769_904_000_000;
    const HALF_HOUR: i64 = 1_800_000;
    let th = Setup::native().start().await.init_basic().await;
    let mut steps = steps_of(&th);
    let user1 = th.client.me().await.id;
    let board = |title: &str, visibility| Container {
        workspace_id: TEST_WORKSPACE_ID.to_owned(),
        visibility,
        title: title.to_owned(),
        ..Container::default()
    };
    let open = board("Open delivery board", ContainerVisibility::Open);
    let readable_board: Container = th.client.create_board(&open).await.created_json();
    let course = r#"POST {ws}/courses {"visibility": "open", "title": "Rust study course"} => 201
    | course=/id"#;
    let readable_course: Value = steps.run(course).await.json();
    let course_id = readable_course["id"].as_str().expect("course id");
    let private = board("User2 private board", ContainerVisibility::Private);
    let hidden_private_board = th.client2.create_board(&private).await;
    let hidden_private_board: Container = hidden_private_board.created_json();

    for (container, half_hours, offset_hours) in [
        (Some(readable_board.id.as_str()), 4_i64, 0_i64), // 2.0h on readable board
        (Some(course_id), 3_i64, 4_i64),                  // 1.5h on readable course
        (Some(hidden_private_board.id.as_str()), 8_i64, 8_i64), // 4.0h on unreadable private board
        (None, 2_i64, 16_i64),                            // 1.0h workspace-wide
    ] {
        let start = FEB_1 + offset_hours * 2 * HALF_HOUR;
        let end = start + half_hours * HALF_HOUR;
        let entry = NewStoredTimeEntry {
            workspace_id: Some(TEST_WORKSPACE_ID),
            container_id: container,
            block_id: None,
            target_kind: None,
            target_title: None,
            kind: TimeEntryKind::Work,
            note: "",
        };
        let store = th.app.store();
        let made = store.create_time_entry(&user1, &entry, start, end, start);
        made.await.expect("a time entry");
    }

    let goal = r#"POST {goals}
    {"title": "Focus hours", "startDate": "2026-01-01", "dueDate": "2026-03-31"} => 201
    | goal=/goal/id"#;
    steps.run(goal).await.json::<GoalView>();
    let kr = r#"POST {goals}/{goal}/key-results
    {"title": "Deep work", "sourceKind": "time_hours", "targetValue": 10} => 201"#;
    let kr: KeyResultView = steps.run(kr).await.json();
    // 2.0h board + 1.5h course + 1.0h workspace-wide, excluding 4.0h unreadable private board.
    let counted = (kr.current_value, kr.live, kr.source_readable);
    assert_eq!(counted, (4.5, true, true), "all but the private board");
    let listed: GoalList = steps.run("GET {goals} => 200").await.json();
    assert_eq!(listed.goals[0].key_results[0].current_value, 4.5);
    let detail: GoalDetail = steps.run("GET {goals}/{goal} => 200").await.json();
    assert_eq!(detail.view.key_results[0].current_value, 4.5);
    th.teardown().await;
}
