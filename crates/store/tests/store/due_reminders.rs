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

/// Seeds an admin with `max_notifications` existing notifications, a board form at 9/10
/// monthly submissions, and `rounds` due cards ready to remind for `cap_alert_and_due_reminder`.
async fn seed_cap_alert_race(
    test: &TestStore,
    admin: &str,
    at: i64,
    max_notifications: i64,
    rounds: usize,
) -> (
    String,
    String,
    Vec<(String, fvoci_store::DueSoonCardCandidate)>,
) {
    use fvoci_model::{EntitlementMode, PeriodYm};

    use crate::board_forms::{board, form, token};

    test.set_entitlement_mode(EntitlementMode::On);
    let org_id = &test.org_id;
    let period = PeriodYm::of_millis(at).expect("period");
    for sql in [
        format!(
            "UPDATE org_entitlements SET form_submissions_per_month = 10, \
             workspace_mail_per_month = 200 WHERE org_id = '{org_id}'"
        ),
        format!(
            "INSERT INTO org_usage (org_id, period_ym, form_submissions, workspace_mail) \
             VALUES ('{org_id}', '{period}', 9, 0)"
        ),
    ] {
        test.system()
            .execute_unchecked(&sql)
            .await
            .expect("plan and usage seeded");
    }

    let form_board = board(test, admin).await;
    let made_form = test
        .create_board_form(&form(&form_board, admin, &token('d')))
        .await
        .expect("form created");

    let mut candidates = Vec::with_capacity(rounds);
    for round in 0..rounds {
        let day = format!("2026-06-{:02}", round + 1);
        let card = assigned_due_card(test, admin, &day).await;
        let found = test
            .system()
            .due_soon_card_candidates(Some(&day), &day, None, 50)
            .await
            .expect("candidates")
            .into_iter()
            .find(|c| c.card_id == card.id)
            .expect("candidate for card");
        candidates.push((day, found));
    }

    // Fill the admin's inbox to `max_notifications` so every alert and reminder invokes
    // `keep_newest` and deletes the oldest notification row.
    for idx in 0..max_notifications {
        let nid = new_id();
        let ts = at - (max_notifications - idx) * 1_000;
        test.system()
            .execute_unchecked(&format!(
                "INSERT INTO notifications (recipient_id, id, org_id, kind, source_id, \
                 block_id, container_id, actor_id, made_by, created_at, updated_at, times, \
                 doers, counted, read_at) VALUES ('{admin}', '{nid}', '{org_id}', 'due_today', \
                 '{nid}', '{nid}', '{form_board}', NULL, NULL, to_timestamp({ts} / 1000.0), \
                 to_timestamp({ts} / 1000.0), 1, '[]', '[]', NULL)"
            ))
            .await
            .expect("seed notification");
    }

    (made_form.id, form_board, candidates)
}

/// A form cap alert and a due reminder with workspace mail for the same admin at the
/// notification ceiling take `org_usage` and `notifications` in the same order, so
/// running them concurrently never deadlocks (`40P01`).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn cap_alert_and_due_reminder_at_max_notifications_do_not_deadlock() {
    use std::sync::Arc;

    use fvoci_model::{DueReminderKind, EntitlementMode, MailKind, PeriodYm};
    use fvoci_store::{FormCard, MailPayload, NewMail};
    use tokio::sync::Barrier;

    use crate::board_forms::{sent, token};

    const AT: i64 = 1_700_000_000_000;
    const MAX_NOTIFICATIONS: i64 = 5;
    const ROUNDS: usize = 20;

    let test = common::setup().await;
    let admin = common::user(&test, "admin").await;
    let org_id = test.org_id.clone();
    let period = PeriodYm::of_millis(AT).expect("period");
    let (form_id, form_board, candidates) =
        seed_cap_alert_race(&test, &admin, AT, MAX_NOTIFICATIONS, ROUNDS).await;

    let system = test.system();
    system.set_entitlement_mode(EntitlementMode::On);
    for (round, (day, candidate)) in candidates.into_iter().enumerate() {
        test.system()
            .execute_unchecked(&format!(
                "UPDATE org_usage SET form_submissions = 9, forms_alerted_at = NULL \
                 WHERE org_id = '{org_id}' AND period_ym = '{period}'"
            ))
            .await
            .expect("reset usage for round");

        let barrier = Arc::new(Barrier::new(2));
        let (b1, b2) = (Arc::clone(&barrier), Arc::clone(&barrier));
        let (store_form, store_rem) = (test.store.clone(), system.clone());
        let (fid, bid) = (form_id.clone(), form_board.clone());
        let (org_for_mail, admin_for_mail) = (org_id.clone(), admin.clone());
        let now = AT + i64::try_from(round).expect("round") * 10;

        let form_task = tokio::spawn(async move {
            b1.wait().await;
            store_form
                .submit_board_form(FormCard {
                    form_id: &fid,
                    container_id: &bid,
                    token: &token('d'),
                    submission: &sent("bug"),
                    card_id: &new_id(),
                    at: now,
                    rolls: std::iter::repeat(0),
                    most_notifications: MAX_NOTIFICATIONS,
                    mail: true,
                })
                .await
        });
        let reminder_task = tokio::spawn(async move {
            let (mail_id, payload) = (new_id(), MailPayload::new("{}".to_owned()));
            let mail = NewMail {
                id: &mail_id,
                kind: MailKind::DueReminder,
                recipient: "admin@example.com",
                user_id: Some(&admin_for_mail),
                org_id: Some(&org_for_mail),
                payload: &payload,
                now,
            };
            b2.wait().await;
            store_rem
                .notify_due_soon_card(
                    &candidate,
                    &day,
                    DueReminderKind::DueDay,
                    now,
                    MAX_NOTIFICATIONS,
                    Some(mail),
                )
                .await
        });

        let (form_res, rem_res) = tokio::join!(form_task, reminder_task);
        let taken = form_res
            .expect("form task joined")
            .unwrap_or_else(|error| panic!("round {round} form failed: {error:?}"));
        let held = rem_res
            .expect("reminder task joined")
            .unwrap_or_else(|error| panic!("round {round} reminder failed: {error:?}"));
        assert!(taken.alerted, "round {round} should alert admins");
        assert_eq!(held, Some(false), "round {round} reminder queued mail");
    }

    let mail_count = test
        .system()
        .texts_unchecked(&format!(
            "SELECT workspace_mail::text FROM org_usage \
             WHERE org_id = '{org_id}' AND period_ym = '{period}'"
        ))
        .await
        .expect("usage read");
    assert_eq!(mail_count, [ROUNDS.to_string()]);
    test.teardown().await;
}
