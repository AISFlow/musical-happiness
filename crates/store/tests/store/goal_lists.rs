//! Store integration tests for the fill of a workspace's goals and a goal's key
//! results, the search of the list, and what a trashed board leaves of a key result.

use fvoci_model::goal::{
    CheckinStatus, GoalFilter, GoalList, GoalStatus, KeyResultSource, NewGoal, PatchGoal,
    PatchKeyResult,
};
use fvoci_store::Erasing;
use fvoci_store::goals::{GoalActor, GoalReader, GoalUpdate};

use crate::common::{self, TestStore};
use crate::goals::{board_kr, cards, checkin, kr, new_goal, reader_of, refused_at};

const FEB_1: i64 = 1_769_904_000_000;

#[tokio::test]
async fn a_workspace_keeps_two_hundred_goals_under_way_and_a_goal_twenty_key_results() {
    let test = common::setup().await;
    let alice = common::user(&test, "alice").await;
    let outsider = common::user(&test, "outsider").await;
    let workspace_id = common::workspace_of(&test, &[&alice]).await;
    let stranger = NewGoal {
        owner_user_id: Some(outsider.clone()),
        ..new_goal("Theirs")
    };
    let error = test
        .create_goal(&workspace_id, &alice, &stranger)
        .await
        .expect_err("no member");
    assert!(refused_at(&error, "/ownerUserId"), "{error:?}");
    let mut goals = Vec::new();
    for index in 0..200 {
        goals.push(
            test.create_goal(&workspace_id, &alice, &new_goal(&format!("G{index}")))
                .await
                .expect("goal"),
        );
    }
    let full = test
        .create_goal(&workspace_id, &alice, &new_goal("One more"))
        .await
        .expect_err("full");
    assert!(refused_at(&full, ""), "{full:?}");
    let archive = |archived: bool| {
        PatchGoal {
            archived: Some(archived),
            ..PatchGoal::default()
        }
        .check_request()
        .expect("a change")
    };
    let alice_actor = GoalActor {
        user_id: &alice,
        manages: false,
    };
    test.update_goal(&workspace_id, &goals[0].id, alice_actor, &archive(true))
        .await
        .expect("archived");
    test.create_goal(&workspace_id, &alice, &new_goal("In its place"))
        .await
        .expect("room again");
    let back = test
        .update_goal(&workspace_id, &goals[0].id, alice_actor, &archive(false))
        .await
        .expect_err("full again");
    assert!(refused_at(&back, ""), "{back:?}");
    let reader = reader_of(&alice, &[]);
    for _ in 0..20 {
        test.create_key_result(
            &workspace_id,
            &goals[1].id,
            &kr(KeyResultSource::Manual, None, 10.0),
            &reader,
        )
        .await
        .expect("a key result");
    }
    let past = test
        .create_key_result(
            &workspace_id,
            &goals[1].id,
            &kr(KeyResultSource::Manual, None, 10.0),
            &reader,
        )
        .await
        .expect_err("twenty at most");
    assert!(refused_at(&past, ""), "{past:?}");
    test.teardown().await;
}

/// The titles of the goals `filter` finds, as `reader` lists them.
async fn titles(
    test: &TestStore,
    workspace_id: &str,
    reader: &GoalReader,
    filter: GoalFilter,
) -> Vec<String> {
    listed(test, workspace_id, reader, filter)
        .await
        .goals
        .into_iter()
        .map(|view| view.goal.title)
        .collect()
}

async fn listed(
    test: &TestStore,
    workspace_id: &str,
    reader: &GoalReader,
    filter: GoalFilter,
) -> GoalList {
    test.list_goals(workspace_id, &filter, reader, FEB_1)
        .await
        .expect("listed")
}

#[tokio::test]
async fn the_list_finds_by_period_status_and_words_never_as_a_pattern() {
    let test = common::setup().await;
    let alice = common::user(&test, "alice").await;
    let workspace_id = common::workspace_of(&test, &[&alice]).await;
    let reader = reader_of(&alice, &[]);
    let launch = test
        .create_goal(&workspace_id, &alice, &new_goal("Launch the Atlas"))
        .await
        .expect("goal");
    let other = NewGoal {
        period_label: "2026 Q2".to_owned(),
        ..new_goal("Hire")
    };
    test.create_goal(&workspace_id, &alice, &other)
        .await
        .expect("goal");
    test.post_goal_checkin(
        &workspace_id,
        &launch.id,
        &checkin(CheckinStatus::AtRisk),
        &reader,
    )
    .await
    .expect("check-in");
    let words = |word: &str| GoalFilter {
        words: vec![word.to_owned()],
        ..GoalFilter::default()
    };
    assert_eq!(
        titles(&test, &workspace_id, &reader, words("ATLAS")).await,
        ["Launch the Atlas"]
    );
    assert!(
        titles(&test, &workspace_id, &reader, words("%"))
            .await
            .is_empty(),
        "no pattern"
    );
    let period = GoalFilter {
        period: Some("2026 Q2".to_owned()),
        ..GoalFilter::default()
    };
    assert_eq!(
        titles(&test, &workspace_id, &reader, period).await,
        ["Hire"]
    );
    let status = GoalFilter {
        status: Some(GoalStatus::AtRisk),
        ..GoalFilter::default()
    };
    assert_eq!(
        titles(&test, &workspace_id, &reader, status).await,
        ["Launch the Atlas"]
    );
    let all = listed(&test, &workspace_id, &reader, GoalFilter::default()).await;
    assert_eq!(all.periods, ["2026 Q1", "2026 Q2"]);
    assert_eq!((all.active_count, all.active_limit), (2, 200));
    let archive = PatchGoal {
        archived: Some(true),
        ..PatchGoal::default()
    }
    .check_request()
    .expect("a change");
    let alice_actor = GoalActor {
        user_id: &alice,
        manages: false,
    };
    test.update_goal(&workspace_id, &launch.id, alice_actor, &archive)
        .await
        .expect("archived");
    assert_eq!(
        titles(&test, &workspace_id, &reader, GoalFilter::default()).await,
        ["Hire"]
    );
    let archived_too = GoalFilter {
        include_archived: true,
        ..GoalFilter::default()
    };
    assert_eq!(
        titles(&test, &workspace_id, &reader, archived_too).await,
        ["Hire", "Launch the Atlas"],
        "archived last"
    );
    test.teardown().await;
}

#[tokio::test]
async fn a_trashed_board_leaves_its_key_result_the_value_last_synced() {
    let test = common::setup().await;
    let alice = common::user(&test, "alice").await;
    let workspace_id = common::workspace_of(&test, &[&alice]).await;
    let boards = common::create_test_boards(&test, &workspace_id, &alice, 1).await;
    cards(&test, &boards[0].id, &alice, 2, 2).await;
    let reader = reader_of(&alice, &[&boards[0]]);
    let goal = test
        .create_goal(&workspace_id, &alice, &new_goal("Launch"))
        .await
        .expect("goal");
    let kr = test
        .create_key_result(
            &workspace_id,
            &goal.id,
            &board_kr(&boards[0].id, 4.0),
            &reader,
        )
        .await
        .expect("kr");
    test.delete_container(&boards[0].id, &alice)
        .await
        .expect("trashed");
    let after = listed(&test, &workspace_id, &reader, GoalFilter::default()).await;
    let kept = &after.goals[0].key_results[0];
    assert_eq!(
        (kept.current_value, kept.source_readable, kept.live),
        (2.0, false, false)
    );
    assert_eq!(kept.source_container_id, None);
    let rename = PatchKeyResult {
        title: Some("Board gone, still editable".to_owned()),
        weight: Some(3.0),
        target_value: Some(8.0),
        sort_order: Some(5),
        ..PatchKeyResult::default()
    }
    .check_request()
    .expect("a change");
    let edited = test
        .update_key_result(&workspace_id, &goal.id, &kr.id, &rename, &reader)
        .await
        .expect("non-source patch works on orphaned board KR");
    assert_eq!(
        (
            edited.title.as_str(),
            edited.weight,
            edited.target_value,
            edited.sort_order,
            edited.current_value,
        ),
        ("Board gone, still editable", 3.0, 8.0, 5, 2.0)
    );
    let forge = PatchKeyResult {
        current_value: Some(8.0),
        ..PatchKeyResult::default()
    }
    .check_request()
    .expect("a change");
    let refused = test
        .update_key_result(&workspace_id, &goal.id, &kr.id, &forge, &reader)
        .await
        .expect_err("cannot forge live KR value");
    assert!(refused_at(&refused, "/currentValue"), "{refused:?}");
    test.teardown().await;
}

#[tokio::test]
async fn saturating_next_order_survives_max_bigint_rows() {
    let test = common::setup().await;
    let alice = common::user(&test, "alice").await;
    let workspace_id = common::workspace_of(&test, &[&alice]).await;
    let reader = reader_of(&alice, &[]);
    let first = test
        .create_goal(&workspace_id, &alice, &new_goal("First"))
        .await
        .expect("goal");
    let first_kr = test
        .create_key_result(
            &workspace_id,
            &first.id,
            &kr(KeyResultSource::Manual, None, 10.0),
            &reader,
        )
        .await
        .expect("kr");
    test.execute_unchecked(&format!(
        "UPDATE goals SET sort_order = {} WHERE id = '{}'",
        i64::MAX,
        first.id
    ))
    .await
    .expect("max goal sort_order");
    test.execute_unchecked(&format!(
        "UPDATE goal_key_results SET sort_order = {} WHERE id = '{}'",
        i64::MAX,
        first_kr.id
    ))
    .await
    .expect("max kr sort_order");
    let second = test
        .create_goal(&workspace_id, &alice, &new_goal("Second"))
        .await
        .expect("saturates instead of overflowing bigint");
    assert_eq!(second.sort_order, i64::MAX);
    let second_kr = test
        .create_key_result(
            &workspace_id,
            &first.id,
            &kr(KeyResultSource::Manual, None, 20.0),
            &reader,
        )
        .await
        .expect("kr saturates instead of overflowing bigint");
    assert_eq!(second_kr.sort_order, i64::MAX);
    test.teardown().await;
}

/// An erased owner and check-in author leaves the goal and its history to the workspace,
/// under their tombstone: another member still renames it, takes it over and archives it,
/// and the erased account is no owner it can be given to.
#[tokio::test]
async fn an_erased_owner_leaves_the_goal_and_its_check_ins_to_the_workspace() {
    let test = common::setup().await;
    // The first account administers the instance and the organization: never erased here.
    let _founder = common::user(&test, "founder").await;
    let alice = common::user(&test, "alice").await;
    let bob = common::user(&test, "bob").await;
    let workspace_id = common::workspace_of(&test, &[&alice, &bob]).await;
    let goal = test
        .create_goal(&workspace_id, &alice, &new_goal("Alice's"))
        .await
        .expect("goal");
    let posted = test
        .post_goal_checkin(
            &workspace_id,
            &goal.id,
            &checkin(CheckinStatus::AtRisk),
            &reader_of(&alice, &[]),
        )
        .await
        .expect("checked in");
    crate::account_erasure::erase(&test, &alice, Erasing::AtOnce, 100_000).await;

    let detail = test
        .get_goal(&workspace_id, &goal.id, &reader_of(&bob, &[]), FEB_1)
        .await
        .expect("the goal stays");
    let latest = detail.view.latest_checkin.expect("the check-in stays");
    assert_eq!(
        (latest.id, latest.author_id),
        (posted.checkin.id, alice.clone())
    );
    let bob_actor = GoalActor {
        user_id: &bob,
        manages: false,
    };
    let change = |patch: PatchGoal| patch.check_request().expect("a change");
    let renamed = PatchGoal {
        title: Some("Bob's now".to_owned()),
        ..PatchGoal::default()
    };
    let updated = test
        .update_goal(&workspace_id, &goal.id, bob_actor, &change(renamed))
        .await
        .expect("renamed with an erased owner");
    assert!(matches!(updated, GoalUpdate::Updated(_)));
    let taken = PatchGoal {
        owner_user_id: Some(bob.clone()),
        archived: Some(true),
        ..PatchGoal::default()
    };
    let GoalUpdate::Updated(saved) = test
        .update_goal(&workspace_id, &goal.id, bob_actor, &change(taken))
        .await
        .expect("taken over and archived")
    else {
        panic!("erased owner can be taken over");
    };
    assert_eq!(
        (saved.owner_user_id.as_str(), saved.archived_at.is_some()),
        (bob.as_str(), true)
    );
    let back = PatchGoal {
        owner_user_id: Some(alice.clone()),
        ..PatchGoal::default()
    };
    let refused = test
        .update_goal(&workspace_id, &goal.id, bob_actor, &change(back))
        .await
        .expect_err("an erased account owns nothing new");
    assert!(refused_at(&refused, "/ownerUserId"), "{refused:?}");
    test.teardown().await;
}
