//! Store integration tests for where a key result's value comes from: a source changed
//! starts from the start value until the new one is read, and a board taken to the trash
//! is read no more, its key result keeping the value last read.

use fvoci_model::goal::{
    CheckinStatus, GoalFilter, KeyResultSource, KeyResultView, PatchKeyResult,
};

use crate::common;
use crate::goals::{FEB_1, HOUR, board_kr, cards, checkin, hours, kr, new_goal, reader_of};

fn by_id<'a>(views: &'a [KeyResultView], id: &str) -> &'a KeyResultView {
    views
        .iter()
        .find(|view| view.id == id)
        .expect("the key result")
}

#[tokio::test]
async fn a_new_source_starts_from_the_start_until_it_is_read() {
    let test = common::setup().await;
    let alice = common::user(&test, "alice").await;
    let bob = common::user(&test, "bob").await;
    let workspace_id = common::workspace_of(&test, &[&alice, &bob]).await;
    let boards = common::create_test_boards(&test, &workspace_id, &alice, 1).await;
    let board = &boards[0];
    cards(&test, &board.id, &alice, 7, 3).await;
    let goal = test
        .create_goal(&workspace_id, &alice, &new_goal("Ship"))
        .await
        .expect("goal");
    let made = test
        .create_key_result(
            &workspace_id,
            &goal.id,
            &board_kr(&board.id, 20.0),
            &reader_of(&alice, &[board]),
        )
        .await
        .expect("a board key result");
    assert_eq!(made.current_value, 7.0);
    // Bob reads the board, and no one's hours but his own.
    let bob_reads = reader_of(&bob, &[board]);
    let renamed = PatchKeyResult {
        title: Some("Cards shipped".to_owned()),
        ..PatchKeyResult::default()
    }
    .check_request()
    .expect("a change");
    let kept = test
        .update_key_result(&workspace_id, &goal.id, &made.id, &renamed, &bob_reads)
        .await
        .expect("renamed");
    assert_eq!(
        (kept.current_value, kept.synced_at.is_some()),
        (7.0, true),
        "an edit that keeps the source keeps its value"
    );
    let to_hours = PatchKeyResult {
        source_kind: Some(KeyResultSource::TimeHours),
        ..PatchKeyResult::default()
    }
    .check_request()
    .expect("a change");
    let moved = test
        .update_key_result(&workspace_id, &goal.id, &made.id, &to_hours, &bob_reads)
        .await
        .expect("moved to hours");
    assert_eq!(
        (
            moved.current_value,
            moved.synced_at,
            moved.live,
            moved.source_readable
        ),
        (0.0, None, false, false),
        "seven cards are not seven hours"
    );
    let listed = test
        .list_goals(&workspace_id, &GoalFilter::default(), &bob_reads, FEB_1)
        .await
        .expect("listed");
    assert_eq!(
        by_id(&listed.goals[0].key_results, &made.id).current_value,
        0.0
    );
    test.teardown().await;
}

#[tokio::test]
async fn hours_of_a_board_in_the_trash_are_read_no_more_and_the_whole_workspace_still_is() {
    let test = common::setup().await;
    let alice = common::user(&test, "alice").await;
    let workspace_id = common::workspace_of(&test, &[&alice]).await;
    let boards = common::create_test_boards(&test, &workspace_id, &alice, 2).await;
    let (source, other) = (&boards[0], &boards[1]);
    hours(&test, &alice, &workspace_id, Some(&source.id), FEB_1, 2).await;
    hours(
        &test,
        &alice,
        &workspace_id,
        Some(&other.id),
        FEB_1 + 10 * HOUR,
        5,
    )
    .await;
    let goal = test
        .create_goal(&workspace_id, &alice, &new_goal("Focus"))
        .await
        .expect("goal");
    let reads = reader_of(&alice, &[source, other]);
    let on_board = test
        .create_key_result(
            &workspace_id,
            &goal.id,
            &kr(KeyResultSource::TimeHours, Some(&source.id), 10.0),
            &reads,
        )
        .await
        .expect("hours on a board");
    let whole = test
        .create_key_result(
            &workspace_id,
            &goal.id,
            &kr(KeyResultSource::TimeHours, None, 10.0),
            &reads,
        )
        .await
        .expect("hours of the workspace");
    assert_eq!((on_board.current_value, whole.current_value), (2.0, 7.0));

    test.delete_container(&source.id, &alice)
        .await
        .expect("the board to the trash");
    let after = reader_of(&alice, &[other]);
    let listed = test
        .list_goals(&workspace_id, &GoalFilter::default(), &after, FEB_1)
        .await
        .expect("listed");
    let views = &listed.goals[0].key_results;
    let gone = by_id(views, &on_board.id);
    assert_eq!(
        (gone.current_value, gone.live, gone.source_readable),
        (2.0, false, false),
        "the value last read, not the workspace's hours"
    );
    let still = by_id(views, &whole.id);
    assert_eq!((still.current_value, still.live), (5.0, true));
    let posted = test
        .post_goal_checkin(
            &workspace_id,
            &goal.id,
            &checkin(CheckinStatus::OnTrack),
            &after,
        )
        .await
        .expect("a check-in");
    assert_eq!(
        by_id(&posted.goal.key_results, &on_board.id).current_value,
        2.0
    );

    // Back from the trash, the board is not its source again: the link went with it.
    let restored = test
        .undelete_container(&source.id, &alice)
        .await
        .expect("restored");
    let listed = test
        .list_goals(
            &workspace_id,
            &GoalFilter::default(),
            &reader_of(&alice, &[&restored, other]),
            FEB_1,
        )
        .await
        .expect("listed");
    let unlinked = by_id(&listed.goals[0].key_results, &on_board.id);
    assert_eq!(
        (
            unlinked.source_container_id.as_deref(),
            unlinked.current_value,
            unlinked.live
        ),
        (None, 2.0, false)
    );
    test.teardown().await;
}
