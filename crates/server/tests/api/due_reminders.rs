//! Automated `D-1` (`due_soon`) and `D-0` (`due_today`) card due reminders:
//! - In-app notifications and optional SMTP reminder emails for shared organizations
//! - Zero duplicate notifications/emails across repeated sweeps (simulating restarts)
//! - Exact user IANA timezone boundary handling (`Asia/Seoul` vs `America/Los_Angeles`)
//! - Strict privacy & access isolation: 0% external mail for `OrgKind::Personal`,
//!   0% notifications/mail for diaries, completed/trashed/revoked cards, `notifyDue=false`,
//!   PIPA-suspended users, and other organizations.

use std::time::Duration;

use fvoci_model::{Notification, NotificationKind};
use fvoci_store::testing::time_sql;
use serde_json::{Value, json};

use crate::common::{Client, ROOT_WS, Setup, TEST_WS, TestServer};
use crate::diaries::{a_diary, written};
use crate::fake_smtp::FakeSmtp;
use crate::own_space::own_workspace;

async fn create_reminder_board(client: &Client, ws: &str, visibility: &str, title: &str) -> String {
    let made: Value = client
        .post(
            &format!("{ws}/boards"),
            &json!({
                "visibility": visibility,
                "title": title,
                "dueDatePropertyId": "due",
                "doneWhen": {"propertyId": "status", "optionIds": ["done"]},
                "cardProperties": [
                    {"id": "assignee", "name": "Assignee", "type": "person", "options": []},
                    {"id": "due", "name": "Due", "type": "date", "options": []},
                    {"id": "status", "name": "Status", "type": "select", "options": [
                        {"id": "todo", "label": "Todo"},
                        {"id": "done", "label": "Done"}
                    ]}
                ]
            }),
        )
        .await
        .created_json();
    made["id"].as_str().expect("board id").to_owned()
}

async fn create_assigned_card(
    client: &Client,
    ws: &str,
    board_id: &str,
    title: &str,
    assignee_id: &str,
    due_date: &str,
    status: &str,
) -> String {
    let made: Value = client
        .post(
            &format!("{ws}/boards/{board_id}/cards"),
            &json!({
                "title": title,
                "properties": {
                    "assignee": assignee_id,
                    "due": {"from": due_date},
                    "status": status
                }
            }),
        )
        .await
        .created_json();
    made["id"].as_str().expect("card id").to_owned()
}

async fn notification_kinds(client: &Client) -> Vec<(NotificationKind, String)> {
    let list: Vec<Notification> = client.get("/notifications").await.ok_json();
    list.into_iter()
        .filter_map(|n| n.subject.map(|s| (s.kind, s.block_id)))
        .collect()
}

async fn seed_timezone_cards(th: &TestServer) -> (String, String) {
    let u1 = th.client.me().await;
    let u2 = th.client2.me().await;
    th.client
        .patch(
            "/users/me/settings",
            &json!({"timeZone": "Asia/Seoul", "language": "ko"}),
        )
        .await
        .check_ok();
    th.client2
        .patch(
            "/users/me/settings",
            &json!({"timeZone": "America/Los_Angeles", "language": "en"}),
        )
        .await
        .check_ok();

    let board_id = create_reminder_board(&th.client, TEST_WS, "open", "Launch Sprint").await;
    let seoul_card = create_assigned_card(
        &th.client,
        TEST_WS,
        &board_id,
        "Seoul Milestone",
        &u1.id,
        "2026-08-15",
        "todo",
    )
    .await;
    let la_card = create_assigned_card(
        &th.client,
        TEST_WS,
        &board_id,
        "LA Milestone",
        &u2.id,
        "2026-08-15",
        "todo",
    )
    .await;
    create_assigned_card(
        &th.client,
        TEST_WS,
        &board_id,
        "Already Done",
        &u1.id,
        "2026-08-15",
        "done",
    )
    .await;
    (seoul_card, la_card)
}

/// D-1 (`due_soon`) and D-0 (`due_today`) fire once each for an incomplete assigned card,
/// queue SMTP reminder emails on shared organizations, never duplicate across repeated
/// sweeps (restart simulation), and respect user IANA time zones (`Asia/Seoul` vs
/// `America/Los_Angeles`).
#[tokio::test]
async fn due_reminders_fire_d1_and_due_day_by_timezone_with_mail_and_zero_duplicates() {
    let smtp = FakeSmtp::start_on(0).await;
    let th = Setup::native()
        .smtp(smtp.settings())
        .start()
        .await
        .init_basic()
        .await;
    let (seoul_card, la_card) = seed_timezone_cards(&th).await;

    // 2026-08-13 16:00 UTC -> 2026-08-14 01:00 KST (D-1), 2026-08-13 09:00 PDT (D-2).
    let t_seoul_d1: i64 = 1_786_636_800_000;
    assert_eq!(
        th.app.notify_due_reminders(t_seoul_d1).await.expect("s1"),
        1
    );
    assert_eq!(
        th.app
            .notify_due_reminders(t_seoul_d1 + 900_000)
            .await
            .expect("s1 repeat"),
        0
    );
    assert_eq!(
        notification_kinds(&th.client).await,
        vec![(NotificationKind::DueSoon, seoul_card.clone())]
    );
    assert_eq!(notification_kinds(&th.client2).await, []);

    let msgs_1 = smtp.received(1).await;
    assert!(th.app.finish_background(Duration::from_secs(5)).await);
    assert_eq!(smtp.messages().await.len(), 1);
    assert_eq!(msgs_1[0].recipient, "user1@sample.com");
    assert!(msgs_1[0].decoded.contains("내일 마감: Seoul Milestone"));

    // 2026-08-14 16:00 UTC -> KST D-0, PDT D-1.
    let t_seoul_d0_la_d1 = t_seoul_d1 + 86_400_000;
    assert_eq!(
        th.app
            .notify_due_reminders(t_seoul_d0_la_d1)
            .await
            .expect("s2"),
        2
    );
    assert_eq!(
        th.app
            .notify_due_reminders(t_seoul_d0_la_d1 + 900_000)
            .await
            .expect("s2 repeat"),
        0
    );
    assert_eq!(notification_kinds(&th.client).await.len(), 2);
    assert_eq!(
        notification_kinds(&th.client2).await,
        vec![(NotificationKind::DueSoon, la_card.clone())]
    );
    let msgs_3 = smtp.received(3).await;
    assert!(th.app.finish_background(Duration::from_secs(5)).await);
    assert!(msgs_3.iter().any(|m| {
        m.recipient == "user1@sample.com" && m.decoded.contains("오늘 마감: Seoul Milestone")
    }));
    assert!(msgs_3.iter().any(|m| {
        m.recipient == "user2@sample.com" && m.decoded.contains("Due tomorrow: LA Milestone")
    }));

    // 2026-08-15 16:00 UTC -> KST overdue (none), PDT D-0.
    assert_eq!(
        th.app
            .notify_due_reminders(t_seoul_d0_la_d1 + 86_400_000)
            .await
            .expect("s3"),
        1
    );
    let msgs_4 = smtp.received(4).await;
    assert!(th.app.finish_background(Duration::from_secs(5)).await);
    assert_eq!(smtp.messages().await.len(), 4);
    assert!(msgs_4.iter().any(|m| {
        m.recipient == "user2@sample.com" && m.decoded.contains("Due today: LA Milestone")
    }));
    th.teardown().await;
}

async fn seed_excluded_shared_cards(
    th: &TestServer,
    u1_id: &str,
    u2_id: &str,
    opted_out: &Client,
    suspended_id: &str,
    due_day: &str,
) {
    let shared_board = create_reminder_board(&th.client, ROOT_WS, "open", "Shared Board").await;
    let trashed_card = create_assigned_card(
        &th.client,
        ROOT_WS,
        &shared_board,
        "Trashed Card",
        u1_id,
        due_day,
        "todo",
    )
    .await;
    th.client
        .post(
            &format!("{ROOT_WS}/boards/{shared_board}/cards/batch-delete"),
            &json!({"cardIds": [trashed_card]}),
        )
        .await
        .check_no_content();

    let doomed_board = create_reminder_board(&th.client, ROOT_WS, "open", "Trashed Board").await;
    create_assigned_card(
        &th.client,
        ROOT_WS,
        &doomed_board,
        "Card On Trashed Board",
        u1_id,
        due_day,
        "todo",
    )
    .await;
    th.client
        .delete(&format!("{ROOT_WS}/containers/{doomed_board}"))
        .await
        .check_no_content();

    let private_board = create_reminder_board(&th.client, ROOT_WS, "private", "Secret Board").await;
    th.client
        .post(
            &format!("{ROOT_WS}/containers/{private_board}/members"),
            &json!({"userId": u2_id, "role": "editor"}),
        )
        .await
        .check_ok();
    create_assigned_card(
        &th.client,
        ROOT_WS,
        &private_board,
        "Revoked Board Card",
        u2_id,
        due_day,
        "todo",
    )
    .await;
    th.client
        .delete(&format!(
            "{ROOT_WS}/containers/{private_board}/members/{u2_id}"
        ))
        .await
        .check_no_content();

    opted_out
        .patch("/users/me/settings", &json!({"notifyDue": false}))
        .await
        .check_ok();
    create_assigned_card(
        &th.client,
        ROOT_WS,
        &shared_board,
        "Opted Out Card",
        &opted_out.me().await.id,
        due_day,
        "todo",
    )
    .await;
    create_assigned_card(
        &th.client,
        ROOT_WS,
        &shared_board,
        "Suspended User Card",
        suspended_id,
        due_day,
        "todo",
    )
    .await;
}

/// Strict privacy & revocation boundaries:
/// - Personal space cards create in-app reminders and NEVER send external emails.
/// - Diaries produce 0 notifications and 0 emails.
/// - Trashed cards, trashed boards, private boards with revoked membership,
///   users with `notifyDue = false`, and PIPA-suspended users produce 0 reminders.
#[tokio::test]
async fn due_reminders_block_personal_mail_diaries_trashed_revoked_opted_out_and_suspended() {
    let smtp = FakeSmtp::start_on(0).await;
    let th = Setup::native()
        .smtp(smtp.settings())
        .start()
        .await
        .init_basic()
        .await;
    let u1 = th.client.me().await;
    let u2 = th.client2.me().await;
    let opted_out = th.add_user("optedout").await;
    let suspended = th.add_user("suspended_due").await;
    let suspended_me = suspended.me().await;

    let noon_utc: i64 = 1_789_041_600_000;
    let due_day = "2026-09-10";

    let own = own_workspace(&th.client).await;
    let own_ws = format!("/w/{}", own.id);
    let own_board = create_reminder_board(&th.client, &own_ws, "private", "Personal Tasks").await;
    let own_card = create_assigned_card(
        &th.client,
        &own_ws,
        &own_board,
        "PRIVATE-PERSONAL-CARD",
        &u1.id,
        due_day,
        "todo",
    )
    .await;
    let diary_path = a_diary(&th.client, &own_ws).await;
    written(&th.client, &diary_path, &json!({"date": due_day})).await;

    seed_excluded_shared_cards(&th, &u1.id, &u2.id, &opted_out, &suspended_me.id, due_day).await;

    let now_sql = time_sql(noon_utc);
    th.app
        .store()
        .system()
        .execute_unchecked(&format!(
            "UPDATE users SET processing_suspended_at = {now_sql}, \
             processing_suspended_reason = 'pipa' WHERE id = '{}'",
            suspended_me.id
        ))
        .await
        .expect("suspend user");

    assert_eq!(
        th.app.notify_due_reminders(noon_utc).await.expect("sweep"),
        1
    );
    assert!(th.app.finish_background(Duration::from_secs(5)).await);
    assert!(
        smtp.messages().await.is_empty(),
        "personal space, diary, trashed, revoked, opted-out, and suspended cards must emit 0 emails"
    );
    assert_eq!(
        notification_kinds(&th.client).await,
        vec![(NotificationKind::DueToday, own_card)]
    );
    assert_eq!(notification_kinds(&th.client2).await, []);
    assert_eq!(notification_kinds(&opted_out).await, []);
    th.teardown().await;
}

/// More candidates sort before a card due today than the sweep's old limit read: two
/// thousand cards due the day before, overdue for their assignee, which no reminder
/// ever records. The card due today is still reminded of in the first sweep.
#[tokio::test]
async fn a_card_due_today_is_reminded_of_behind_two_thousand_overdue_cards() {
    let th = Setup::native().start().await.init_basic().await;
    let me = th.client.me().await;
    let board_id = create_reminder_board(&th.client, ROOT_WS, "open", "Backlog").await;
    // 2026-09-10 12:00 UTC.
    let noon_utc: i64 = 1_789_041_600_000;
    let org_id = th
        .app
        .store()
        .system()
        .texts_unchecked(&format!(
            "SELECT CAST(w.org_id AS TEXT) FROM containers AS c \
             JOIN workspaces AS w ON w.id = c.workspace_id WHERE c.id = '{board_id}'"
        ))
        .await
        .expect("the board's organization")
        .pop()
        .expect("one");
    let mut overdue: Vec<fvoci_model::Block> = (0..2_000)
        .map(|n| {
            let mut card = fvoci_model::Block {
                id: fvoci_model::new_id(),
                container_id: board_id.clone(),
                block_type: fvoci_model::BlockType::Card,
                title: format!("Overdue {n}"),
                ..fvoci_model::Block::default()
            };
            card.fields.insert(
                "properties".to_owned(),
                json!({"assignee": me.id, "due": {"from": "2026-09-09"}, "status": "todo"}),
            );
            card
        })
        .collect();
    th.app
        .store()
        .for_org(&org_id)
        .expect("the organization")
        .insert_blocks(&mut overdue, &me.id)
        .await
        .expect("the overdue cards are stored");
    let today = create_assigned_card(
        &th.client,
        ROOT_WS,
        &board_id,
        "Due Today",
        &me.id,
        "2026-09-10",
        "todo",
    )
    .await;

    assert_eq!(
        th.app.notify_due_reminders(noon_utc).await.expect("sweep"),
        1
    );
    assert_eq!(
        notification_kinds(&th.client).await,
        vec![(NotificationKind::DueToday, today)]
    );
    th.teardown().await;
}

/// A reminder's mail waits for its turn while the mail before it is sent: an assignee
/// who turns due-date reminders off meanwhile, or loses the board, is sent nothing,
/// not even the first attempt.
#[tokio::test]
async fn a_reminder_mail_waiting_for_its_turn_is_withdrawn_when_its_assignee_no_longer_takes_it() {
    let smtp = FakeSmtp::start_on(0).await;
    let th = Setup::native()
        .smtp(smtp.settings())
        .start()
        .await
        .init_basic()
        .await;
    let u1 = th.client.me().await;
    let u2 = th.client2.me().await;
    let leaving = th.add_user("leaving").await;
    let leaving_me = leaving.me().await;
    // 2026-09-10 12:00 UTC.
    let noon_utc: i64 = 1_789_041_600_000;
    let due_day = "2026-09-10";

    // The reminders to the first user take every sending reminders may take, and are
    // held there.
    smtp.hold("user1@sample.com");
    let open_board = create_reminder_board(&th.client, ROOT_WS, "open", "Open Board").await;
    for n in 0..3 {
        create_assigned_card(
            &th.client,
            ROOT_WS,
            &open_board,
            &format!("Held {n}"),
            &u1.id,
            due_day,
            "todo",
        )
        .await;
    }
    assert_eq!(
        th.app.notify_due_reminders(noon_utc).await.expect("sweep"),
        3
    );
    smtp.attempted(3).await;

    let private_board =
        create_reminder_board(&th.client, ROOT_WS, "private", "Private Board").await;
    th.client
        .post(
            &format!("{ROOT_WS}/containers/{private_board}/members"),
            &json!({"userId": leaving_me.id, "role": "editor"}),
        )
        .await
        .check_ok();
    create_assigned_card(
        &th.client,
        ROOT_WS,
        &open_board,
        "Turned Off",
        &u2.id,
        due_day,
        "todo",
    )
    .await;
    create_assigned_card(
        &th.client,
        ROOT_WS,
        &private_board,
        "Left Behind",
        &leaving_me.id,
        due_day,
        "todo",
    )
    .await;
    assert_eq!(
        th.app
            .notify_due_reminders(noon_utc + 60_000)
            .await
            .expect("sweep"),
        2,
        "told in the app before"
    );
    // While their mail waits: one turns the reminders off, the other leaves the board.
    th.client2
        .patch("/users/me/settings", &json!({"notifyDue": false}))
        .await
        .check_ok();
    th.client
        .delete(&format!(
            "{ROOT_WS}/containers/{private_board}/members/{}",
            leaving_me.id
        ))
        .await
        .check_no_content();
    smtp.release();
    assert!(th.app.finish_background(Duration::from_secs(10)).await);

    let recipients: Vec<String> = smtp
        .messages()
        .await
        .into_iter()
        .map(|message| message.recipient)
        .collect();
    assert_eq!(recipients, vec!["user1@sample.com"; 3]);
    assert_eq!(smtp.attempts(), 3, "nothing else was attempted");
    th.teardown().await;
}

/// Cards reminded of before take none of the hour's mail when a sweep reads them again:
/// sixty cards due tomorrow, reminded of the day before already, sort before a card
/// assigned since, whose reminder is mailed.
#[tokio::test]
async fn reminders_made_before_take_none_of_the_hours_mail() {
    let smtp = FakeSmtp::start_on(0).await;
    let th = Setup::native()
        .smtp(smtp.settings())
        .start()
        .await
        .init_basic()
        .await;
    let me = th.client.me().await;
    let board_id = create_reminder_board(&th.client, ROOT_WS, "open", "Backlog").await;
    // 2026-09-10 12:00 UTC.
    let noon_utc: i64 = 1_789_041_600_000;
    let tomorrow = "2026-09-11";
    let org_id = th
        .app
        .store()
        .system()
        .texts_unchecked(&format!(
            "SELECT CAST(w.org_id AS TEXT) FROM containers AS c \
             JOIN workspaces AS w ON w.id = c.workspace_id WHERE c.id = '{board_id}'"
        ))
        .await
        .expect("the board's organization")
        .pop()
        .expect("one");
    let mut reminded: Vec<fvoci_model::Block> = (0..60)
        .map(|n| {
            let mut card = fvoci_model::Block {
                id: fvoci_model::new_id(),
                container_id: board_id.clone(),
                block_type: fvoci_model::BlockType::Card,
                title: format!("Reminded {n}"),
                ..fvoci_model::Block::default()
            };
            card.fields.insert(
                "properties".to_owned(),
                json!({"assignee": me.id, "due": {"from": tomorrow}, "status": "todo"}),
            );
            card
        })
        .collect();
    let org = th.app.store().for_org(&org_id).expect("the organization");
    org.insert_blocks(&mut reminded, &me.id)
        .await
        .expect("the cards are stored");
    // Reminded of the day before, in an hour before this one.
    org.execute_unchecked(&format!(
        "INSERT INTO due_reminder_sent (org_id, user_id, block_id, due_date, kind, sent_at) \
         SELECT '{org_id}', '{me}', id, '{tomorrow}', 'day_before', {before} FROM blocks \
         WHERE container_id = '{board_id}'",
        me = me.id,
        before = time_sql(noon_utc - 7_200_000),
    ))
    .await
    .expect("the reminders made before");
    create_assigned_card(
        &th.client,
        ROOT_WS,
        &board_id,
        "Assigned Since",
        &me.id,
        tomorrow,
        "todo",
    )
    .await;

    assert_eq!(
        th.app.notify_due_reminders(noon_utc).await.expect("sweep"),
        1
    );
    let queued = th
        .app
        .store()
        .texts_unchecked("SELECT recipient FROM mail_outbox WHERE kind = 'due_reminder'")
        .await
        .expect("the outbox is read");
    assert_eq!(
        queued,
        ["user1@sample.com"],
        "the new card's reminder is mailed"
    );
    let mailed = smtp.received(1).await;
    assert!(
        mailed[0].decoded.contains("Assigned Since"),
        "{}",
        mailed[0].decoded
    );
    th.teardown().await;
    smtp.stop().await;
}

/// A reminder whose message the organization's plan holds (`over_quota`) is counted so
/// and gives its assignee's hour back: held all the hour, the plan raised, the next
/// reminder is mailed.
#[tokio::test]
async fn a_reminder_the_plan_holds_gives_the_hour_back() {
    let smtp = FakeSmtp::start_on(0).await;
    let th = Setup::native()
        .smtp(smtp.settings())
        .metrics_at("127.0.0.1:0")
        .configure(crate::plans::on)
        .start()
        .await
        .init_basic()
        .await;
    crate::plans::set_plan(&th, "workspace_mail_per_month", "0").await;
    let me = th.client.me().await;
    let noon_utc: i64 = 1_789_041_600_000;
    let due_day = "2026-09-10";
    let board = create_reminder_board(&th.client, ROOT_WS, "open", "Held Board").await;
    // As many as an assignee is mailed in an hour.
    for n in 0..60 {
        let title = format!("Held {n}");
        create_assigned_card(&th.client, ROOT_WS, &board, &title, &me.id, due_day, "todo").await;
    }
    assert_eq!(
        th.app.notify_due_reminders(noon_utc).await.expect("sweep"),
        60
    );
    let held = th
        .app
        .store()
        .texts_unchecked("SELECT count(*)::text FROM mail_outbox WHERE outcome = 'over_quota'")
        .await
        .expect("the outbox is read");
    assert_eq!(held, ["60"], "the plan holds every one");
    let labels = [("kind", "due_reminder"), ("outcome", "over_quota")];
    let counted = crate::metrics::scrape(&th).await;
    let counted = crate::metrics::sample(&counted, "fvoci_mail_outcomes_total", &labels);
    assert_eq!(counted, Some(60.0), "each is counted as held");

    crate::plans::set_plan(&th, "workspace_mail_per_month", "1000").await;
    create_assigned_card(
        &th.client, ROOT_WS, &board, "Mailed", &me.id, due_day, "todo",
    )
    .await;
    assert_eq!(
        th.app
            .notify_due_reminders(noon_utc + 60_000)
            .await
            .expect("sweep"),
        1
    );
    let mailed = smtp.received(1).await;
    assert_eq!(mailed[0].recipient, "user1@sample.com");
    th.teardown().await;
    smtp.stop().await;
}

/// When a recipient changes their time zone while a queued due reminder waits, so the
/// card is no longer due tomorrow/today in their current time zone, the reminder is
/// withdrawn instead of sent stale.
#[tokio::test]
async fn queued_due_reminder_is_withdrawn_if_recipient_time_zone_moves_past_window() {
    let smtp = FakeSmtp::start_on(0).await;
    let th = Setup::native()
        .smtp(smtp.settings())
        .configure(|config| config.smtp.mail_drain_concurrency = 3)
        .start()
        .await
        .init_basic()
        .await;
    let me = th.client.me().await;
    // At 2026-08-14T16:00Z, Asia/Seoul (UTC+9) is 2026-08-15 01:00 (D-0 for 2026-08-15),
    // while Pacific/Honolulu (UTC-10) is 2026-08-14 06:00 (D-1, not D-0).
    th.client
        .patch(
            "/users/me/settings",
            &json!({"timeZone": "Asia/Seoul", "language": "en"}),
        )
        .await
        .check_ok();
    let board_id = create_reminder_board(&th.client, ROOT_WS, "open", "TZ Board").await;
    create_assigned_card(
        &th.client,
        ROOT_WS,
        &board_id,
        "Shifted Card",
        &me.id,
        "2026-08-15",
        "todo",
    )
    .await;
    // Occupy both non-recovery drain permits (`mail_drain_concurrency - 1 = 2`) with held
    // invitations so the due reminder waits unclaimed while the recipient changes TZ.
    let inv_path = format!("{ROOT_WS}/invitations");
    let link: fvoci_model::Invitation = th
        .client
        .post(&inv_path, &json!({"role": "member"}))
        .await
        .created_json();
    smtp.hold("@held.test");
    th.client
        .post(
            &format!("{inv_path}/mail"),
            &json!({
                "token": link.token.expect("token"),
                "recipients": ["h1@held.test", "h2@held.test"],
            }),
        )
        .await
        .check_no_content();
    smtp.attempted(2).await;

    let seoul_due_day: i64 = 1_786_723_200_000; // 2026-08-14T16:00:00Z
    assert_eq!(
        th.app
            .notify_due_reminders(seoul_due_day)
            .await
            .expect("sweep"),
        1
    );
    th.client
        .patch(
            "/users/me/settings",
            &json!({"timeZone": "Pacific/Honolulu"}),
        )
        .await
        .check_ok();
    smtp.release();
    assert!(th.app.finish_background(Duration::from_secs(10)).await);
    let rows = th
        .app
        .store()
        .texts_unchecked(
            "SELECT concat_ws(' ', kind, coalesce(outcome, 'waits')) \
             FROM mail_outbox WHERE kind = 'due_reminder'",
        )
        .await
        .expect("outbox");
    assert_eq!(rows, ["due_reminder withdrawn"]);
    assert!(
        !smtp
            .messages()
            .await
            .iter()
            .any(|m| m.recipient == "user1@sample.com"),
        "stale reminder must not be sent"
    );
    th.teardown().await;
    smtp.stop().await;
}
