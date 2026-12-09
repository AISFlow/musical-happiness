//! Store integration tests for `goals` and `goal_key_results`: the live rollup of key
//! results only where the reader reads their source, the caps, the alignment of two
//! levels and who removes a goal.

use std::collections::HashMap;

use fvoci_model::goal::{
    CheckinStatus, CreateGoal, CreateGoalCheckin, CreateKeyResult, GoalFilter, KeyResultSource,
    KeyResultView, NewGoal, PatchGoal,
};
use fvoci_model::{Block, BlockType, Container, ContainerKind, new_id};
use fvoci_store::goals::{GoalActor, GoalReader, GoalRemoval, ReadContainer};
use fvoci_store::testing::time_sql;
use fvoci_store::{Store, StoreError};

use crate::common::{self, TestStore};

pub(crate) const HOUR: i64 = 3_600_000;
pub(crate) const FEB_1: i64 = 1_769_904_000_000;
const DEC_1: i64 = 1_764_547_200_000;

/// Seeds a goal with a key result reading `board_id` and a check-in, by `user_id`, so
/// `tenancy_tables` sees `org_wall` keep the three goal tables apart.
pub(crate) async fn seed_tenancy(
    store: &Store,
    workspace_id: &str,
    board: &Container,
    user_id: &str,
) {
    let reader = reader_of(user_id, &[board]);
    let goal = store
        .create_goal(workspace_id, user_id, &new_goal("Tenancy"))
        .await
        .expect("a goal");
    store
        .create_key_result(workspace_id, &goal.id, &board_kr(&board.id, 10.0), &reader)
        .await
        .expect("a key result");
    store
        .post_goal_checkin(
            workspace_id,
            &goal.id,
            &checkin(CheckinStatus::OnTrack),
            &reader,
        )
        .await
        .expect("a check-in");
}

pub(crate) fn new_goal(title: &str) -> NewGoal {
    CreateGoal {
        title: title.to_owned(),
        description: String::new(),
        period_label: "2026 Q1".to_owned(),
        start_date: Some("2026-01-01".to_owned()),
        due_date: Some("2026-03-31".to_owned()),
        parent_goal_id: None,
        owner_user_id: None,
        status: None,
    }
    .check_request()
    .expect("a goal")
}

pub(crate) fn checkin(status: CheckinStatus) -> fvoci_model::goal::NewGoalCheckin {
    CreateGoalCheckin {
        status,
        progress_note: "Shipped the draft".to_owned(),
        blockers_note: String::new(),
        next_focus_note: "Review".to_owned(),
        progress_percent: None,
    }
    .check_request()
    .expect("a check-in")
}

pub(crate) fn board_kr(board_id: &str, target: f64) -> fvoci_model::goal::NewKeyResult {
    kr(KeyResultSource::BoardCardsDone, Some(board_id), target)
}

pub(crate) fn kr(
    source: KeyResultSource,
    container: Option<&str>,
    target: f64,
) -> fvoci_model::goal::NewKeyResult {
    CreateKeyResult {
        title: format!("{source} result"),
        unit: String::new(),
        start_value: Some(0.0),
        current_value: None,
        target_value: Some(target),
        weight: None,
        source_kind: Some(source),
        source_container_id: container.map(str::to_owned),
    }
    .check_request()
    .expect("a key result")
}

pub(crate) fn reader_of(user_id: &str, containers: &[&Container]) -> GoalReader {
    GoalReader {
        user_id: user_id.to_owned(),
        containers: containers
            .iter()
            .map(|container| {
                let read = ReadContainer {
                    title: container.title.clone(),
                    is_board: container.kind == ContainerKind::Board,
                };
                (container.id.clone(), read)
            })
            .collect::<HashMap<_, _>>(),
    }
}

pub(crate) async fn cards(
    test: &TestStore,
    board_id: &str,
    user_id: &str,
    done: usize,
    open: usize,
) {
    for index in 0..done + open {
        let mut card = Block {
            id: new_id(),
            container_id: board_id.to_owned(),
            block_type: BlockType::Card,
            title: format!("card {index}"),
            ..Block::default()
        };
        test.insert_block(&mut card, user_id).await.expect("a card");
        if index < done {
            let sql = format!("UPDATE blocks SET is_done = true WHERE id = '{}'", card.id);
            test.execute_unchecked(&sql).await.expect("done");
        }
    }
}

pub(crate) async fn hours(
    test: &TestStore,
    user_id: &str,
    workspace_id: &str,
    container: Option<&str>,
    at: i64,
    hours: i64,
) {
    let container = container.map_or_else(|| "NULL".to_owned(), |id| format!("'{id}'"));
    test.execute_unchecked(&format!(
        "INSERT INTO time_entries (id, org_id, user_id, workspace_id, container_id, kind, \
         started_at, ended_at, note, created_at, updated_at) VALUES ('{}', '{}', '{user_id}', \
         '{workspace_id}', {container}, 'work', {}, {}, '', {}, {})",
        new_id(),
        test.org_id,
        time_sql(at),
        time_sql(at + hours * HOUR),
        time_sql(at),
        time_sql(at),
    ))
    .await
    .expect("a time entry");
}

pub(crate) fn only(views: &[KeyResultView], source: KeyResultSource) -> &KeyResultView {
    views
        .iter()
        .find(|view| view.source_kind == source)
        .expect("the key result")
}

pub(crate) fn refused_at(error: &StoreError, pointer: &str) -> bool {
    matches!(error, StoreError::Refused(refused) if refused.iter().any(|r| r.pointer == pointer))
}

#[tokio::test]
async fn a_reader_of_the_board_sees_it_live_and_another_the_value_last_synced() {
    let test = common::setup().await;
    let alice = common::user(&test, "alice").await;
    let bob = common::user(&test, "bob").await;
    let workspace_id = common::workspace_of(&test, &[&alice, &bob]).await;
    let boards = common::create_test_boards(&test, &workspace_id, &alice, 1).await;
    let board = &boards[0];
    cards(&test, &board.id, &alice, 1, 3).await;
    let alice_reads = reader_of(&alice, &[board]);
    let bob_reads = reader_of(&bob, &[]);
    let goal = test
        .create_goal(&workspace_id, &alice, &new_goal("Launch"))
        .await
        .expect("goal");
    let done = test
        .create_key_result(
            &workspace_id,
            &goal.id,
            &board_kr(&board.id, 4.0),
            &alice_reads,
        )
        .await
        .expect("a board key result");
    assert_eq!(
        (done.current_value, done.live, done.synced_at.is_some()),
        (1.0, true, true)
    );
    test.create_key_result(
        &workspace_id,
        &goal.id,
        &kr(KeyResultSource::BoardCardsPercent, Some(&board.id), 100.0),
        &alice_reads,
    )
    .await
    .expect("a percent key result");
    let refused = test
        .create_key_result(
            &workspace_id,
            &goal.id,
            &board_kr(&board.id, 4.0),
            &bob_reads,
        )
        .await
        .expect_err("bob reads no board");
    assert!(refused_at(&refused, "/sourceContainerId"), "{refused:?}");
    cards(&test, &board.id, &alice, 1, 0).await;

    let as_alice = test
        .list_goals(&workspace_id, &GoalFilter::default(), &alice_reads, FEB_1)
        .await
        .expect("listed");
    let view = &as_alice.goals[0];
    let live = only(&view.key_results, KeyResultSource::BoardCardsDone);
    assert_eq!(
        (live.current_value, live.source_title.as_deref()),
        (2.0, Some(board.title.as_str()))
    );
    assert_eq!(
        only(&view.key_results, KeyResultSource::BoardCardsPercent).current_value,
        40.0
    );
    assert_eq!(view.progress_percent, 45, "50% and 40% weighed alike");

    let as_bob = test
        .list_goals(&workspace_id, &GoalFilter::default(), &bob_reads, FEB_1)
        .await
        .expect("listed");
    let hidden = only(
        &as_bob.goals[0].key_results,
        KeyResultSource::BoardCardsDone,
    );
    assert_eq!(
        (hidden.current_value, hidden.live, hidden.source_readable),
        (1.0, false, false),
        "the value alice synced, never the board's live count"
    );
    assert_eq!(
        (
            hidden.source_container_id.as_ref(),
            hidden.source_title.as_ref()
        ),
        (None, None)
    );
    let json = serde_json::to_string(&as_bob).expect("json");
    assert!(
        !json.contains(&board.id) && !json.contains(&board.title),
        "{json}"
    );
    test.teardown().await;
}

#[tokio::test]
async fn a_card_template_is_no_card_of_the_board_it_counts() {
    let test = common::setup().await;
    let alice = common::user(&test, "alice").await;
    let workspace_id = common::workspace_of(&test, &[&alice]).await;
    let boards = common::create_test_boards(&test, &workspace_id, &alice, 1).await;
    let board = &boards[0];
    cards(&test, &board.id, &alice, 4, 0).await;
    let mut template = Block {
        id: new_id(),
        container_id: board.id.clone(),
        block_type: BlockType::Card,
        title: "Template".to_owned(),
        ..Block::default()
    };
    template.mark_template();
    test.insert_block(&mut template, &alice)
        .await
        .expect("a card template");
    let reads = reader_of(&alice, &[board]);
    let goal = test
        .create_goal(&workspace_id, &alice, &new_goal("Ship"))
        .await
        .expect("goal");
    for source in [
        KeyResultSource::BoardCardsDone,
        KeyResultSource::BoardCardsPercent,
    ] {
        test.create_key_result(
            &workspace_id,
            &goal.id,
            &kr(source, Some(&board.id), 100.0),
            &reads,
        )
        .await
        .expect("a board key result");
    }
    let listed = test
        .list_goals(&workspace_id, &GoalFilter::default(), &reads, FEB_1)
        .await
        .expect("listed");
    let krs = &listed.goals[0].key_results;
    assert_eq!(
        (
            only(krs, KeyResultSource::BoardCardsDone).current_value,
            only(krs, KeyResultSource::BoardCardsPercent).current_value,
        ),
        (4.0, 100.0),
        "four cards done of four, the template left out"
    );
    test.teardown().await;
}

#[tokio::test]
async fn hours_count_for_the_owner_alone_within_the_goal_and_where_they_read() {
    let test = common::setup().await;
    let alice = common::user(&test, "alice").await;
    let bob = common::user(&test, "bob").await;
    let workspace_id = common::workspace_of(&test, &[&alice, &bob]).await;
    let boards = common::create_test_boards(&test, &workspace_id, &alice, 2).await;
    let (shown, hidden) = (&boards[0], &boards[1]);
    hours(&test, &alice, &workspace_id, None, FEB_1, 2).await;
    hours(
        &test,
        &alice,
        &workspace_id,
        Some(&shown.id),
        FEB_1 + 10 * HOUR,
        3,
    )
    .await;
    hours(
        &test,
        &alice,
        &workspace_id,
        Some(&hidden.id),
        FEB_1 + 20 * HOUR,
        5,
    )
    .await;
    hours(&test, &alice, &workspace_id, None, DEC_1, 7).await;
    hours(&test, &bob, &workspace_id, None, FEB_1, 11).await;
    let alice_reads = reader_of(&alice, &[shown]);
    let goal = test
        .create_goal(&workspace_id, &alice, &new_goal("Focus"))
        .await
        .expect("goal");
    let all = test
        .create_key_result(
            &workspace_id,
            &goal.id,
            &kr(KeyResultSource::TimeHours, None, 40.0),
            &alice_reads,
        )
        .await
        .expect("hours");
    assert_eq!(
        all.current_value, 5.0,
        "2 h + 3 h: not before the start, not on a hidden board, not bob's"
    );
    let on_board = test
        .create_key_result(
            &workspace_id,
            &goal.id,
            &kr(KeyResultSource::TimeHours, Some(&shown.id), 10.0),
            &alice_reads,
        )
        .await
        .expect("hours on a board");
    assert_eq!(on_board.current_value, 3.0);
    let as_bob = test
        .list_goals(
            &workspace_id,
            &GoalFilter::default(),
            &reader_of(&bob, &[shown]),
            FEB_1,
        )
        .await
        .expect("listed");
    for view in &as_bob.goals[0].key_results {
        assert!(
            !view.live && !view.source_readable,
            "only the owner reads their hours"
        );
    }
    test.teardown().await;
}

#[tokio::test]
async fn goals_align_two_levels_deep_and_never_under_themselves() {
    let test = common::setup().await;
    let alice = common::user(&test, "alice").await;
    let workspace_id = common::workspace_of(&test, &[&alice]).await;
    let other_workspace = common::workspace_of(&test, &[&alice]).await;
    let top = test
        .create_goal(&workspace_id, &alice, &new_goal("Top"))
        .await
        .expect("top");
    let under = |parent: &str| NewGoal {
        parent_goal_id: Some(parent.to_owned()),
        ..new_goal("Under")
    };
    let child = test
        .create_goal(&workspace_id, &alice, &under(&top.id))
        .await
        .expect("child");
    let third = test
        .create_goal(&workspace_id, &alice, &under(&child.id))
        .await
        .expect_err("too deep");
    assert!(refused_at(&third, "/parentGoalId"), "{third:?}");
    let elsewhere = test
        .create_goal(&other_workspace, &alice, &under(&top.id))
        .await
        .expect_err("other workspace");
    assert!(refused_at(&elsewhere, "/parentGoalId"), "{elsewhere:?}");
    let reparent = |parent: &str| {
        PatchGoal {
            parent_goal_id: Some(Some(parent.to_owned())),
            ..PatchGoal::default()
        }
        .check_request()
        .expect("a change")
    };
    let alice_actor = GoalActor {
        user_id: &alice,
        manages: false,
    };
    for (goal, parent) in [(&top.id, &top.id), (&top.id, &child.id)] {
        let error = test
            .update_goal(&workspace_id, goal, alice_actor, &reparent(parent))
            .await
            .expect_err("refused");
        assert!(refused_at(&error, "/parentGoalId"), "{error:?}");
    }
    let removed = test
        .delete_goal(&workspace_id, &top.id, alice_actor)
        .await
        .expect("removed");
    assert_eq!(removed, GoalRemoval::Removed);
    let detail = test
        .get_goal(&workspace_id, &child.id, &reader_of(&alice, &[]), FEB_1)
        .await
        .expect("kept");
    assert_eq!(
        detail.view.goal.parent_goal_id, None,
        "the goal under it stays, at the top"
    );
    test.teardown().await;
}
