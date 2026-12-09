//! Store integration tests for `goal_checkins`: the snapshot a check-in takes and the
//! light it gives its goal, the pages of the history, who removes one, the goals Today
//! asks to check in, and what a removed workspace leaves.

use fvoci_model::goal::{CheckinStatus, CreateGoalCheckin, GoalStatus, KeyResultSource};
use fvoci_model::{TodayWorkspaceMeta, WorkspaceRole};
use fvoci_store::goals::{GoalActor, GoalRemoval};

use crate::common;
use crate::goals::{board_kr, checkin, new_goal, reader_of};

const DAY: i64 = 86_400_000;

#[tokio::test]
async fn a_check_in_snapshots_the_progress_and_lights_the_goal() {
    let test = common::setup().await;
    let alice = common::user(&test, "alice").await;
    let workspace_id = common::workspace_of(&test, &[&alice]).await;
    let reader = reader_of(&alice, &[]);
    let goal = test
        .create_goal(&workspace_id, &alice, &new_goal("Manual"))
        .await
        .expect("goal");
    let by_hand = CreateGoalCheckin {
        status: CheckinStatus::OffTrack,
        progress_note: "Half".to_owned(),
        blockers_note: "Hiring".to_owned(),
        next_focus_note: "Interviews".to_owned(),
        progress_percent: Some(50),
    }
    .check_request()
    .expect("a check-in");
    let posted = test
        .post_goal_checkin(&workspace_id, &goal.id, &by_hand, &reader)
        .await
        .expect("posted");
    assert_eq!(
        (posted.checkin.progress_percent, posted.goal.goal.status),
        (50, GoalStatus::OffTrack)
    );
    assert_eq!(
        (posted.goal.progress_percent, posted.goal.needs_checkin),
        (50, false)
    );
    let again = test
        .post_goal_checkin(
            &workspace_id,
            &goal.id,
            &checkin(CheckinStatus::Achieved),
            &reader,
        )
        .await
        .expect("posted");
    assert_eq!(
        again.checkin.progress_percent, 50,
        "the last one's progress without a new one"
    );
    assert_eq!(again.goal.goal.status, GoalStatus::Achieved);
    let detail = test
        .get_goal(&workspace_id, &goal.id, &reader, again.checkin.created_at)
        .await
        .expect("detail");
    let lights: Vec<_> = detail.history.iter().map(|point| point.status).collect();
    assert_eq!(
        lights,
        [CheckinStatus::OffTrack, CheckinStatus::Achieved],
        "oldest first"
    );
    test.teardown().await;
}

#[tokio::test]
async fn a_check_in_counts_the_board_as_its_author_reads_it() {
    let test = common::setup().await;
    let alice = common::user(&test, "alice").await;
    let bob = common::user(&test, "bob").await;
    let workspace_id = common::workspace_of(&test, &[&alice, &bob]).await;
    let boards = common::create_test_boards(&test, &workspace_id, &alice, 1).await;
    let alice_reads = reader_of(&alice, &[&boards[0]]);
    let goal = test
        .create_goal(&workspace_id, &alice, &new_goal("Board"))
        .await
        .expect("goal");
    test.create_key_result(
        &workspace_id,
        &goal.id,
        &board_kr(&boards[0].id, 4.0),
        &alice_reads,
    )
    .await
    .expect("kr");
    let sql = |done: &str| {
        format!(
            "INSERT INTO blocks (id, org_id, container_id, type, title, fields, created_at, \
             updated_at, is_done) SELECT gen_random_uuid(), org_id, id, 'card', 'c', '{{}}', \
             now(), now(), {done} FROM containers WHERE id = '{}'",
            boards[0].id
        )
    };
    for done in ["true", "true", "false", "false"] {
        test.execute_unchecked(&sql(done)).await.expect("a card");
    }
    let by_bob = test
        .post_goal_checkin(
            &workspace_id,
            &goal.id,
            &checkin(CheckinStatus::OnTrack),
            &reader_of(&bob, &[]),
        )
        .await
        .expect("posted");
    assert_eq!(
        by_bob.checkin.progress_percent, 0,
        "bob reads no board: the value last synced"
    );
    let kr = &by_bob.goal.key_results[0];
    assert!(!kr.source_readable && kr.source_container_id.is_none());
    let by_alice = test
        .post_goal_checkin(
            &workspace_id,
            &goal.id,
            &checkin(CheckinStatus::OnTrack),
            &alice_reads,
        )
        .await
        .expect("posted");
    assert_eq!(by_alice.checkin.progress_percent, 50);
    let now_bob = test
        .post_goal_checkin(
            &workspace_id,
            &goal.id,
            &checkin(CheckinStatus::OnTrack),
            &reader_of(&bob, &[]),
        )
        .await
        .expect("posted");
    assert_eq!(now_bob.checkin.progress_percent, 50, "alice synced it");
    assert_eq!(
        now_bob.goal.key_results[0].source_kind,
        KeyResultSource::BoardCardsDone
    );
    test.teardown().await;
}

#[tokio::test]
async fn the_history_pages_newest_first_and_an_author_or_manager_removes_a_check_in() {
    let test = common::setup().await;
    let alice = common::user(&test, "alice").await;
    let bob = common::user(&test, "bob").await;
    let workspace_id = common::workspace_of(&test, &[&alice, &bob]).await;
    let reader = reader_of(&alice, &[]);
    let goal = test
        .create_goal(&workspace_id, &alice, &new_goal("Pages"))
        .await
        .expect("goal");
    let mut posted = Vec::new();
    for _ in 0..5 {
        let one = test
            .post_goal_checkin(
                &workspace_id,
                &goal.id,
                &checkin(CheckinStatus::OnTrack),
                &reader,
            )
            .await
            .expect("posted");
        posted.push(one.checkin.id);
    }
    posted.reverse();
    let mut seen = Vec::new();
    let mut cursor = None;
    loop {
        let page = test
            .goal_checkins(&workspace_id, &goal.id, cursor.as_ref(), 2)
            .await
            .expect("a page");
        seen.extend(page.checkins.iter().map(|checkin| checkin.id.clone()));
        let Some(next) = page.next_cursor else { break };
        cursor = Some(next.parse().expect("a cursor"));
    }
    assert_eq!(seen, posted);
    let bob_asks = GoalActor {
        user_id: &bob,
        manages: false,
    };
    let refused = test
        .delete_goal_checkin(&workspace_id, &goal.id, &posted[0], bob_asks)
        .await
        .expect("asked");
    assert_eq!(refused, GoalRemoval::NotAllowed);
    let manager = GoalActor {
        user_id: &bob,
        manages: true,
    };
    let removed = test
        .delete_goal_checkin(&workspace_id, &goal.id, &posted[0], manager)
        .await
        .expect("asked");
    assert_eq!(removed, GoalRemoval::Removed);
    let author = GoalActor {
        user_id: &alice,
        manages: false,
    };
    test.delete_goal_checkin(&workspace_id, &goal.id, &posted[1], author)
        .await
        .expect("removed");
    let gone = test
        .delete_goal_checkin(&workspace_id, &goal.id, &posted[1], author)
        .await
        .expect_err("gone");
    assert!(
        matches!(gone, fvoci_store::StoreError::NotFound(_)),
        "{gone:?}"
    );
    let not_theirs = test
        .delete_goal(&workspace_id, &goal.id, bob_asks)
        .await
        .expect("asked");
    assert_eq!(not_theirs, GoalRemoval::NotAllowed);
    test.teardown().await;
}

#[tokio::test]
async fn today_asks_the_owner_for_a_check_in_a_week_after_the_last() {
    let test = common::setup().await;
    let alice = common::user(&test, "alice").await;
    let bob = common::user(&test, "bob").await;
    let guest = common::user(&test, "guest").await;
    let workspace_id = common::workspace_of(&test, &[&alice, &bob]).await;
    test.add_workspace_member(&workspace_id, &guest, WorkspaceRole::Guest)
        .await
        .expect("guest");
    let meta = TodayWorkspaceMeta {
        workspace_id: workspace_id.clone(),
        ..TodayWorkspaceMeta::default()
    };
    let reader = reader_of(&alice, &[]);
    let mine = test
        .create_goal(&workspace_id, &alice, &new_goal("Mine"))
        .await
        .expect("goal");
    let theirs = fvoci_model::goal::NewGoal {
        owner_user_id: Some(bob.clone()),
        ..new_goal("Bob's")
    };
    test.create_goal(&workspace_id, &alice, &theirs)
        .await
        .expect("goal for bob");
    let guests = fvoci_model::goal::NewGoal {
        owner_user_id: Some(guest.clone()),
        ..new_goal("Guest")
    };
    test.create_goal(&workspace_id, &alice, &guests)
        .await
        .expect_err("a guest owns no goal");
    let due = |now: i64| {
        let meta = meta.clone();
        let (test, workspace_id, alice) = (&test, &workspace_id, &alice);
        async move {
            let (due, more) = test
                .due_goal_checkins(workspace_id, &meta, alice, now)
                .await
                .expect("due");
            assert!(!more);
            due.into_iter().map(|goal| goal.title).collect::<Vec<_>>()
        }
    };
    let posted = test
        .post_goal_checkin(
            &workspace_id,
            &mine.id,
            &checkin(CheckinStatus::AtRisk),
            &reader,
        )
        .await
        .expect("posted");
    let at = posted.checkin.created_at;
    assert!(due(at + DAY).await.is_empty(), "checked in a day ago");
    assert_eq!(due(at + 7 * DAY).await, ["Mine"], "a week on");
    let achieved = test
        .post_goal_checkin(
            &workspace_id,
            &mine.id,
            &checkin(CheckinStatus::Achieved),
            &reader,
        )
        .await
        .expect("posted");
    assert!(
        due(achieved.checkin.created_at + 30 * DAY).await.is_empty(),
        "an achieved goal asks nothing"
    );
    test.teardown().await;
}

#[tokio::test]
async fn a_removed_workspace_takes_its_goals_and_an_archived_goal_takes_no_check_in() {
    let test = common::setup().await;
    let alice = common::user(&test, "alice").await;
    let workspace_id = common::workspace_of(&test, &[&alice]).await;
    let reader = reader_of(&alice, &[]);
    let goal = test
        .create_goal(&workspace_id, &alice, &new_goal("Archived"))
        .await
        .expect("goal");
    let archive = fvoci_model::goal::PatchGoal {
        archived: Some(true),
        ..Default::default()
    }
    .check_request()
    .expect("a change");
    test.update_goal(
        &workspace_id,
        &goal.id,
        GoalActor {
            user_id: &alice,
            manages: false,
        },
        &archive,
    )
    .await
    .expect("archived");
    let refused = test
        .post_goal_checkin(
            &workspace_id,
            &goal.id,
            &checkin(CheckinStatus::OnTrack),
            &reader,
        )
        .await
        .expect_err("archived");
    assert!(
        matches!(refused, fvoci_store::StoreError::Refused(_)),
        "{refused:?}"
    );
    let child = fvoci_model::goal::NewGoal {
        parent_goal_id: Some(goal.id.clone()),
        ..new_goal("Child")
    };
    let child = test
        .create_goal(&workspace_id, &alice, &child)
        .await
        .expect("child");
    test.post_goal_checkin(
        &workspace_id,
        &child.id,
        &checkin(CheckinStatus::OnTrack),
        &reader,
    )
    .await
    .expect("posted");
    for statement in [
        format!("UPDATE organization_members SET role = 'admin' WHERE user_id = '{alice}'"),
        format!("UPDATE users SET is_admin = true WHERE id = '{alice}'"),
    ] {
        test.execute_unchecked(&statement)
            .await
            .expect("an administrator");
    }
    test.trash_workspace(&workspace_id, &alice)
        .await
        .expect("trashed");
    test.purge_workspace(&workspace_id, i64::MAX)
        .await
        .expect("purged");
    for table in ["goals", "goal_key_results", "goal_checkins"] {
        let left = test
            .system()
            .texts_unchecked(&format!(
                "SELECT id::text FROM {table} WHERE workspace_id = '{workspace_id}'"
            ))
            .await
            .expect("read");
        assert!(left.is_empty(), "{table}: {left:?}");
    }
    test.teardown().await;
}

#[tokio::test]
async fn a_dropped_goal_takes_no_check_in_until_it_is_taken_up_again() {
    let test = common::setup().await;
    let alice = common::user(&test, "alice").await;
    let workspace_id = common::workspace_of(&test, &[&alice]).await;
    let reader = reader_of(&alice, &[]);
    let by = GoalActor {
        user_id: &alice,
        manages: false,
    };
    let goal = test
        .create_goal(&workspace_id, &alice, &new_goal("Dropped"))
        .await
        .expect("goal");
    let status = |status| {
        fvoci_model::goal::PatchGoal {
            status: Some(status),
            ..Default::default()
        }
        .check_request()
        .expect("a change")
    };
    test.update_goal(&workspace_id, &goal.id, by, &status(GoalStatus::Dropped))
        .await
        .expect("dropped");
    let refused = test
        .post_goal_checkin(
            &workspace_id,
            &goal.id,
            &checkin(CheckinStatus::OnTrack),
            &reader,
        )
        .await
        .expect_err("a check-in would bring the dropped goal back");
    assert!(
        matches!(refused, fvoci_store::StoreError::Refused(_)),
        "{refused:?}"
    );
    let detail = test
        .get_goal(&workspace_id, &goal.id, &reader, goal.created_at)
        .await
        .expect("detail");
    assert_eq!(
        (detail.view.goal.status, detail.history.len()),
        (GoalStatus::Dropped, 0)
    );
    test.update_goal(&workspace_id, &goal.id, by, &status(GoalStatus::OnTrack))
        .await
        .expect("taken up again");
    let posted = test
        .post_goal_checkin(
            &workspace_id,
            &goal.id,
            &checkin(CheckinStatus::AtRisk),
            &reader,
        )
        .await
        .expect("posted");
    assert_eq!(posted.goal.goal.status, GoalStatus::AtRisk);
    test.teardown().await;
}

#[tokio::test]
async fn due_goal_checkins_sorts_never_checked_in_first_before_truncating() {
    let test = common::setup().await;
    let alice = common::user(&test, "alice").await;
    let workspace_id = common::workspace_of(&test, &[&alice]).await;
    let reader = reader_of(&alice, &[]);
    let meta = TodayWorkspaceMeta {
        workspace_id: workspace_id.clone(),
        ..TodayWorkspaceMeta::default()
    };
    let mut last_at = 0_i64;
    for index in 0..100 {
        let goal = test
            .create_goal(
                &workspace_id,
                &alice,
                &new_goal(&format!("Checked {index}")),
            )
            .await
            .expect("goal");
        let posted = test
            .post_goal_checkin(
                &workspace_id,
                &goal.id,
                &checkin(CheckinStatus::OnTrack),
                &reader,
            )
            .await
            .expect("posted");
        last_at = posted.checkin.created_at;
    }
    let never = test
        .create_goal(&workspace_id, &alice, &new_goal("Never checked in"))
        .await
        .expect("101st goal");
    let (due, more) = test
        .due_goal_checkins(&workspace_id, &meta, &alice, last_at + 10 * DAY)
        .await
        .expect("due");
    assert!(more, "101 overdue goals sets has_more");
    assert_eq!(due.len(), 100);
    assert_eq!(
        due[0].goal_id, never.id,
        "never-checked-in goal sorts before checked-in goals even with higher sort_order"
    );
    assert_eq!(due[0].last_checkin_at, None);
    test.teardown().await;
}
