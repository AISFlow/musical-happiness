//! The reminders of cards that fall due: a reminder of a card is made once a day of its
//! kind, its mail is asked about again before it is sent, and a card reminded on its
//! due day is no candidate until its due point moves.

use fvoci_model::{
    Block, BlockPatch, BlockType, CardPropertyDefinition, Container, ContainerVisibility,
    PropertyType, UserSettingsPatch, new_id,
};
use fvoci_store::Paging;
use serde_json::json;

use crate::card_recurrence::{DUE, STATUS, TODO, done_rule, set, status};
use crate::common::{self, TestStore};

/// Creates a board with assignee/due/status properties and one assigned card due `due_date`.
async fn assigned_due_card(test: &TestStore, user: &str, due_date: &str) -> Block {
    let workspace_id = common::workspace_of(test, &[user]).await;
    let mut due_board = Container {
        id: new_id(),
        workspace_id,
        visibility: ContainerVisibility::Open,
        title: "Sprint".to_owned(),
        card_properties: vec![
            status(),
            CardPropertyDefinition::new(DUE, "Due", PropertyType::Date),
            CardPropertyDefinition::new("owner", "Owner", PropertyType::Person),
        ],
        done_when: Some(done_rule()),
        due_date_property_id: Some(DUE.to_owned()),
        ..Container::default()
    };
    test.insert_container(&mut due_board, user)
        .await
        .expect("board");
    let mut item = Block {
        id: new_id(),
        container_id: due_board.id,
        block_type: BlockType::Card,
        title: "Ship release".to_owned(),
        ..Block::default()
    };
    item.fields.insert(
        "properties".to_owned(),
        json!({STATUS: TODO, DUE: {"from": due_date}, "owner": user}),
    );
    test.insert_block(&mut item, user).await.expect("card");
    item
}

/// The mail of a due reminder is asked about again before it is sent: not to an
/// assignee who turned due-date reminders off, or whose address is no longer the one
/// the sweep read.
#[tokio::test]
async fn a_due_reminder_mail_stands_only_while_its_assignee_still_takes_it() {
    let test = common::setup().await;
    let user = common::user(&test, "mailed").await;
    assigned_due_card(&test, &user, "2026-05-10").await;
    let system = test.system();
    let candidate = system
        .due_soon_card_candidates(Some("2026-05-08"), "2026-05-12", None, 50)
        .await
        .expect("candidates")
        .pop()
        .expect("the card");
    let stands = async || {
        system
            .due_reminder_mail_titles(&candidate)
            .await
            .expect("asked")
            .is_some()
    };
    let notify_due = |on: bool| {
        UserSettingsPatch::from_members(json!({"notifyDue": on}).as_object().expect("members"))
            .expect("a change of the settings")
    };
    assert!(stands().await, "the card of a shared organization");
    test.patch_user_settings(&user, &notify_due(false))
        .await
        .expect("turned off");
    assert!(!stands().await, "reminders turned off");
    test.patch_user_settings(&user, &notify_due(true))
        .await
        .expect("turned on");
    assert!(stands().await, "reminders turned on again");
    let hash = test
        .account_by_id(&user)
        .await
        .expect("the account")
        .password_hash;
    test.change_email_now(&user, &hash, "moved@example.com", 1)
        .await
        .expect("the address is changed")
        .expect("the account is held");
    assert!(!stands().await, "written to the address before");
    test.teardown().await;
}

/// A card whose assignee was reminded on its due day is no candidate of the sweep any
/// more, matched by the due point it has now: the reminders of a due time before (a
/// card that repeats in place keeps its identifier) do not keep its next due time out,
/// and the records go once they are old.
#[tokio::test]
async fn a_card_reminded_on_its_due_day_is_no_candidate_until_its_due_point_moves() {
    use fvoci_model::DueReminderKind;

    let test = common::setup().await;
    let user = common::user(&test, "assignee").await;
    // A date: reminded on its due day only (it was made that day), it is done with.
    let dated = assigned_due_card(&test, &user, "2026-05-10").await;
    // A time: 2026-05-10 09:00 UTC.
    let first_time: i64 = 1_778_403_600_000;
    let mut timed_due = BlockPatch::default();
    timed_due
        .property_changes
        .updated
        .insert(DUE.to_owned(), json!({"from": first_time}));
    let timed = assigned_due_card(&test, &user, "2026-05-10").await;
    set(&test, &timed, &timed_due, &user).await;

    let system = test.system();
    let candidates = async || {
        let mut found: Vec<String> = system
            .due_soon_card_candidates(Some("2026-05-09"), "2026-05-12", None, 50)
            .await
            .expect("candidates")
            .into_iter()
            .map(|candidate| candidate.card_id)
            .collect();
        found.sort();
        found
    };
    let mut both = vec![dated.id.clone(), timed.id.clone()];
    both.sort();
    assert_eq!(candidates().await, both);
    let listed = system
        .due_soon_card_candidates(Some("2026-05-09"), "2026-05-12", None, 50)
        .await
        .expect("candidates");
    for candidate in &listed {
        for (kind, at) in [
            (DueReminderKind::DayBefore, 1_000),
            (DueReminderKind::DueDay, 2_000),
        ] {
            if candidate.card_id == dated.id && kind == DueReminderKind::DayBefore {
                continue;
            }
            assert_eq!(
                system
                    .notify_due_soon_card(candidate, "2026-05-10", kind, at, 100, None)
                    .await
                    .expect("reminded"),
                Some(false)
            );
        }
    }
    assert_eq!(candidates().await, Vec::<String>::new(), "both reminded");

    // Advanced a day, as a card that repeats in place: its next due time is a
    // candidate again, though the day before it was reminded of its due day.
    let mut next_due = BlockPatch::default();
    next_due
        .property_changes
        .updated
        .insert(DUE.to_owned(), json!({"from": first_time + 86_400_000}));
    set(&test, &timed, &next_due, &user).await;
    assert_eq!(candidates().await, vec![timed.id.clone()]);

    // The records older than what is kept go; the card due on a date that was reminded
    // is a candidate again, whose reminders the sweep then records anew.
    assert_eq!(
        system
            .forget_due_reminders_sent_before(1_500)
            .await
            .expect("forgotten"),
        1,
        "the reminder of the day before the time"
    );
    assert_eq!(candidates().await, vec![timed.id.clone()]);
    assert_eq!(
        system
            .forget_due_reminders_sent_before(2_500)
            .await
            .expect("forgotten"),
        2
    );
    assert_eq!(candidates().await, both);
    test.teardown().await;
}

/// `due_reminder_sent` records `(day_before, due_day)` independently, prevents duplicates,
/// re-checks eligibility atomically against TOCTOU due-date changes or completion, and
/// keeps `claim_due_reminder` idempotent for future reminder targets.
#[tokio::test]
async fn due_reminder_sent_deduplicates_and_guards_toctou() {
    use fvoci_model::{DueReminderKind, NotificationFilter, NotificationKind};
    use fvoci_store::{DueSoonCardCandidate, Making, NotificationReader};

    let test = common::setup().await;
    let user = common::user(&test, "assignee").await;
    let item = assigned_due_card(&test, &user, "2026-05-10").await;

    let system = test.system();
    let found = system
        .due_soon_card_candidates(Some("2026-05-08"), "2026-05-12", None, 50)
        .await
        .expect("candidates");
    assert_eq!(found.len(), 1);
    let candidate: DueSoonCardCandidate = found[0].clone();

    // D-1 and D-0 fire once each, then deduplicate and skip from candidate scan.
    for (kind, t1, t2) in [
        (DueReminderKind::DayBefore, 1_000, 2_000),
        (DueReminderKind::DueDay, 3_000, 4_000),
    ] {
        assert_eq!(
            system
                .notify_due_soon_card(&candidate, "2026-05-10", kind, t1, 100, None)
                .await
                .expect("first"),
            Some(false)
        );
        assert_eq!(
            system
                .notify_due_soon_card(&candidate, "2026-05-10", kind, t2, 100, None)
                .await
                .expect("dup"),
            None
        );
    }
    assert_eq!(
        system
            .due_soon_card_candidates(Some("2026-05-08"), "2026-05-12", None, 50)
            .await
            .expect("remaining"),
        []
    );

    let reader = NotificationReader {
        user_id: &user,
        making: Making::with_password(),
    };
    let page = Paging {
        page: 0,
        per_page: std::num::NonZeroU32::new(10).expect("page"),
    };
    let listed = system
        .notifications_found(reader, NotificationFilter::default(), page)
        .await
        .expect("notifications");
    let kinds: Vec<NotificationKind> = listed.iter().map(|n| n.kind).collect();
    assert!(kinds.contains(&NotificationKind::DueSoon));
    assert!(kinds.contains(&NotificationKind::DueToday));

    let mut moved = BlockPatch::default();
    moved
        .property_changes
        .updated
        .insert(DUE.to_owned(), json!({"from": "2026-05-15"}));
    set(&test, &item, &moved, &user).await;
    assert!(
        system
            .due_reminder_mail_titles(&candidate)
            .await
            .expect("eligibility")
            .is_none()
    );
    let stale = system.notify_due_soon_card(
        &candidate,
        "2026-05-15",
        DueReminderKind::DayBefore,
        5_000,
        100,
        None,
    );
    assert_eq!(stale.await.expect("stale candidate rejected"), None);

    let lodging_id = new_id();
    for (time, expected) in [(6_000, true), (7_000, false)] {
        assert_eq!(
            test.claim_due_reminder(
                &candidate.org_id,
                &user,
                &lodging_id,
                "2026-06-01",
                DueReminderKind::DayBefore,
                time
            )
            .await
            .expect("claim"),
            expected
        );
    }
    test.teardown().await;
}
