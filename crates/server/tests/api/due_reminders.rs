//! Automated `D-1` (`due_soon`) and `D-0` (`due_today`) card due reminders:
//! - In-app notifications and optional SMTP reminder emails for shared organizations
//! - Zero duplicate notifications/emails across repeated sweeps (simulating restarts)
//! - Exact user IANA timezone boundary handling (`Asia/Seoul` vs `America/Los_Angeles`)
//! - Strict privacy & access isolation: 0% external mail for `OrgKind::Personal`,
//!   0% notifications/mail for diaries, completed/trashed/revoked cards, `notifyDue=false`,
//!   PIPA-suspended users, and other organizations.

use std::time::Duration;

use fvoci_model::{Block, BlockType, Notification, NotificationKind, new_id};
use fvoci_store::testing::time_sql;
use serde_json::{Value, json};

use crate::common::{Client, ROOT_WS, Setup, TEST_WS, TestServer};
use crate::diaries::{a_diary, written};
use crate::fake_smtp::{FakeSmtp, Received};
use crate::own_space::own_workspace;
use crate::steps::Steps;

/// A server that sends its mail to `smtp`.
async fn mailing(smtp: &FakeSmtp) -> TestServer {
    let setup = Setup::native().smtp(smtp.settings());
    setup.start().await.init_basic().await
}

async fn create_reminder_board(client: &Client, ws: &str, visibility: &str, title: &str) -> String {
    let board = json!({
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
    });
    let made = client.post(&format!("{ws}/boards"), &board).await;
    let made: Value = made.created_json();
    made["id"].as_str().expect("board id").to_owned()
}

/// The path of the cards of a board of the workspace at `ws`.
fn cards_of(ws: &str, board_id: &str) -> String {
    format!("{ws}/boards/{board_id}/cards")
}

/// A card at `cards`, the path of a board's cards, with the title: assigned to a user,
/// due on a day, and of a status, in this order. Its identifier.
async fn create_assigned_card(
    client: &Client,
    cards: &str,
    title: &str,
    [assignee_id, due_date, status]: [&str; 3],
) -> String {
    let card = json!({
        "title": title,
        "properties": {"assignee": assignee_id, "due": {"from": due_date}, "status": status}
    });
    let made: Value = client.post(cards, &card).await.created_json();
    made["id"].as_str().expect("card id").to_owned()
}

/// As [`create_assigned_card`], of a card that is still to do.
async fn todo_card(client: &Client, cards: &str, title: &str, assignee: &str, due: &str) -> String {
    create_assigned_card(client, cards, title, [assignee, due, "todo"]).await
}

async fn notification_kinds(client: &Client) -> Vec<(NotificationKind, String)> {
    let list: Vec<Notification> = client.get("/notifications").await.ok_json();
    let subjects = list.into_iter().filter_map(|n| n.subject);
    subjects.map(|s| (s.kind, s.block_id)).collect()
}

/// How many reminders the sweep at `now` makes.
async fn swept(th: &TestServer, now: i64) -> u64 {
    th.app.notify_due_reminders(now).await.expect("the sweep")
}

/// Whether one of the messages is to the recipient and says the words.
fn mailed(messages: &[Received], recipient: &str, words: &str) -> bool {
    let says = |m: &Received| m.recipient == recipient && m.decoded.contains(words);
    messages.iter().any(says)
}

/// What a statement reads of the outbox, as the server's store reads it.
async fn outbox(th: &TestServer, sql: &str) -> Vec<String> {
    let read = th.app.store().texts_unchecked(sql).await;
    read.expect("the outbox is read")
}

/// The organization of the board, as the store names it.
async fn org_of_board(th: &TestServer, board_id: &str) -> String {
    let org = format!(
        "SELECT CAST(w.org_id AS TEXT) FROM containers AS c \
         JOIN workspaces AS w ON w.id = c.workspace_id WHERE c.id = '{board_id}'"
    );
    let system = th.app.store().system();
    let org = system.texts_unchecked(&org).await;
    org.expect("the board's organization").pop().expect("one")
}

/// So many cards of the board, titled `title` and their number, still to do, assigned
/// to the user and due on the day: to be stored past the routes.
fn many_cards(board_id: &str, title: &str, count: usize, assignee: &str, due: &str) -> Vec<Block> {
    let card = |n: usize| {
        let mut card = Block {
            id: new_id(),
            container_id: board_id.to_owned(),
            block_type: BlockType::Card,
            title: format!("{title} {n}"),
            ..Block::default()
        };
        let properties = json!({"assignee": assignee, "due": {"from": due}, "status": "todo"});
        card.fields.insert("properties".to_owned(), properties);
        card
    };
    (0..count).map(card).collect()
}

async fn seed_timezone_cards(th: &TestServer) -> (String, String) {
    let u1 = th.client.me().await;
    let u2 = th.client2.me().await;
    let asked = r#"
PATCH /users/me/settings {"timeZone": "Asia/Seoul", "language": "ko"} => 200
member: PATCH /users/me/settings {"timeZone": "America/Los_Angeles", "language": "en"} => 200"#;
    Steps::of(th).run(asked).await;

    let (first, day) = (&th.client, "2026-08-15");
    let board_id = create_reminder_board(first, TEST_WS, "open", "Launch Sprint").await;
    let cards = cards_of(TEST_WS, &board_id);
    let seoul_card = todo_card(first, &cards, "Seoul Milestone", &u1.id, day).await;
    let la_card = todo_card(first, &cards, "LA Milestone", &u2.id, day).await;
    create_assigned_card(first, &cards, "Already Done", [&u1.id, day, "done"]).await;
    (seoul_card, la_card)
}

/// D-1 (`due_soon`) and D-0 (`due_today`) fire once each for an incomplete assigned card,
/// queue SMTP reminder emails on shared organizations, never duplicate across repeated
/// sweeps (restart simulation), and respect user IANA time zones (`Asia/Seoul` vs
/// `America/Los_Angeles`).
#[tokio::test]
async fn due_reminders_fire_d1_and_due_day_by_timezone_with_mail_and_zero_duplicates() {
    let smtp = FakeSmtp::start_on(0).await;
    let th = mailing(&smtp).await;
    let (seoul_card, la_card) = seed_timezone_cards(&th).await;
    let (first, member) = (&th.client, &th.client2);
    let soon = |card: &str| vec![(NotificationKind::DueSoon, card.to_owned())];

    // 2026-08-13 16:00 UTC -> 2026-08-14 01:00 KST (D-1), 2026-08-13 09:00 PDT (D-2).
    let t_seoul_d1: i64 = 1_786_636_800_000;
    assert_eq!(swept(&th, t_seoul_d1).await, 1);
    assert_eq!(swept(&th, t_seoul_d1 + 900_000).await, 0);
    assert_eq!(notification_kinds(first).await, soon(&seoul_card));
    assert_eq!(notification_kinds(member).await, []);

    let msgs_1 = smtp.received(1).await;
    assert!(th.app.finish_background(Duration::from_secs(5)).await);
    assert_eq!(smtp.messages().await.len(), 1);
    assert_eq!(msgs_1[0].recipient, "user1@sample.com");
    assert!(msgs_1[0].decoded.contains("내일 마감: Seoul Milestone"));

    // 2026-08-14 16:00 UTC -> KST D-0, PDT D-1.
    let t_seoul_d0_la_d1 = t_seoul_d1 + 86_400_000;
    assert_eq!(swept(&th, t_seoul_d0_la_d1).await, 2);
    assert_eq!(swept(&th, t_seoul_d0_la_d1 + 900_000).await, 0);
    assert_eq!(notification_kinds(first).await.len(), 2);
    assert_eq!(notification_kinds(member).await, soon(&la_card));
    let msgs_3 = smtp.received(3).await;
    assert!(th.app.finish_background(Duration::from_secs(5)).await);
    assert!(mailed(
        &msgs_3,
        "user1@sample.com",
        "오늘 마감: Seoul Milestone"
    ));
    assert!(mailed(
        &msgs_3,
        "user2@sample.com",
        "Due tomorrow: LA Milestone"
    ));

    // 2026-08-15 16:00 UTC -> KST overdue (none), PDT D-0.
    assert_eq!(swept(&th, t_seoul_d0_la_d1 + 86_400_000).await, 1);
    let msgs_4 = smtp.received(4).await;
    assert!(th.app.finish_background(Duration::from_secs(5)).await);
    assert_eq!(smtp.messages().await.len(), 4);
    assert!(mailed(
        &msgs_4,
        "user2@sample.com",
        "Due today: LA Milestone"
    ));
    th.teardown().await;
}

/// The cards of the shared workspace that no reminder is made of, for the first user,
/// the second and a suspended one, in this order, and for one who opted out.
async fn seed_excluded_shared_cards(
    th: &TestServer,
    [u1_id, u2_id, suspended_id]: [&str; 3],
    opted_out: &Client,
    due_day: &str,
) {
    let first = &th.client;
    let mut steps = Steps::of(th);
    steps.person("opted", opted_out).name("u2", u2_id);
    let shared_board = create_reminder_board(first, ROOT_WS, "open", "Shared Board").await;
    let shared = cards_of(ROOT_WS, &shared_board);
    let trashed_card = todo_card(first, &shared, "Trashed Card", u1_id, due_day).await;
    steps.name("shared", &shared);
    steps.name("trashed", trashed_card);
    let asked = r#"POST {shared}/batch-delete {"cardIds": ["{trashed}"]} => 204"#;
    steps.run(asked).await;

    let doomed_board = create_reminder_board(first, ROOT_WS, "open", "Trashed Board").await;
    let doomed = cards_of(ROOT_WS, &doomed_board);
    todo_card(first, &doomed, "Card On Trashed Board", u1_id, due_day).await;
    steps.name("doomed", doomed_board);
    steps.run("DELETE {root}/containers/{doomed} => 204").await;

    let private_board = create_reminder_board(first, ROOT_WS, "private", "Secret Board").await;
    let private = cards_of(ROOT_WS, &private_board);
    steps.name(
        "members",
        format!("{ROOT_WS}/containers/{private_board}/members"),
    );
    let asked = r#"POST {members} {"userId": "{u2}", "role": "editor"} => 200"#;
    steps.run(asked).await;
    todo_card(first, &private, "Revoked Board Card", u2_id, due_day).await;
    let asked = r#"
DELETE {members}/{u2} => 204
opted: PATCH /users/me/settings {"notifyDue": false} => 200"#;
    steps.run(asked).await;
    let opted_out_id = opted_out.me().await.id;
    todo_card(first, &shared, "Opted Out Card", &opted_out_id, due_day).await;
    todo_card(first, &shared, "Suspended User Card", suspended_id, due_day).await;
}

/// Strict privacy & revocation boundaries:
/// - Personal space cards create in-app reminders and NEVER send external emails.
/// - Diaries produce 0 notifications and 0 emails.
/// - Trashed cards, trashed boards, private boards with revoked membership,
///   users with `notifyDue = false`, and PIPA-suspended users produce 0 reminders.
#[tokio::test]
async fn due_reminders_block_personal_mail_diaries_trashed_revoked_opted_out_and_suspended() {
    let smtp = FakeSmtp::start_on(0).await;
    let th = mailing(&smtp).await;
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
    let own_cards = cards_of(&own_ws, &own_board);
    let title = "PRIVATE-PERSONAL-CARD";
    let own_card = todo_card(&th.client, &own_cards, title, &u1.id, due_day).await;
    let diary_path = a_diary(&th.client, &own_ws).await;
    written(&th.client, &diary_path, &json!({"date": due_day})).await;

    let users = [u1.id.as_str(), u2.id.as_str(), suspended_me.id.as_str()];
    seed_excluded_shared_cards(&th, users, &opted_out, due_day).await;

    let now_sql = time_sql(noon_utc);
    let suspend = format!(
        "UPDATE users SET processing_suspended_at = {now_sql}, \
         processing_suspended_reason = 'pipa' WHERE id = '{}'",
        suspended_me.id
    );
    let system = th.app.store().system();
    let suspended = system.execute_unchecked(&suspend).await;
    suspended.expect("suspend user");

    assert_eq!(swept(&th, noon_utc).await, 1);
    assert!(th.app.finish_background(Duration::from_secs(5)).await);
    // Personal space, diary, trashed, revoked, opted-out, and suspended cards must emit
    // 0 emails.
    let mail = smtp.messages().await;
    assert!(mail.is_empty(), "what is excluded must emit 0 emails");
    let today = vec![(NotificationKind::DueToday, own_card)];
    assert_eq!(notification_kinds(&th.client).await, today);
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
    let org_id = org_of_board(&th, &board_id).await;
    let mut overdue = many_cards(&board_id, "Overdue", 2_000, &me.id, "2026-09-09");
    let org = th.app.store().for_org(&org_id).expect("the organization");
    let stored = org.insert_blocks(&mut overdue, &me.id).await;
    stored.expect("the overdue cards are stored");
    let cards = cards_of(ROOT_WS, &board_id);
    let today = todo_card(&th.client, &cards, "Due Today", &me.id, "2026-09-10").await;

    assert_eq!(swept(&th, noon_utc).await, 1);
    let due_today = vec![(NotificationKind::DueToday, today)];
    assert_eq!(notification_kinds(&th.client).await, due_today);
    th.teardown().await;
}

/// A reminder's mail waits for its turn while the mail before it is sent: an assignee
/// who turns due-date reminders off meanwhile, or loses the board, is sent nothing,
/// not even the first attempt.
#[tokio::test]
async fn a_reminder_mail_waiting_for_its_turn_is_withdrawn_when_its_assignee_no_longer_takes_it() {
    let smtp = FakeSmtp::start_on(0).await;
    let th = mailing(&smtp).await;
    let u1 = th.client.me().await;
    let u2 = th.client2.me().await;
    let leaving = th.add_user("leaving").await;
    let leaving_me = leaving.me().await;
    // 2026-09-10 12:00 UTC.
    let noon_utc: i64 = 1_789_041_600_000;
    let (first, due_day) = (&th.client, "2026-09-10");

    // The reminders to the first user take every sending reminders may take, and are
    // held there.
    smtp.hold("user1@sample.com");
    let open_board = create_reminder_board(first, ROOT_WS, "open", "Open Board").await;
    let open = cards_of(ROOT_WS, &open_board);
    for n in 0..3 {
        todo_card(first, &open, &format!("Held {n}"), &u1.id, due_day).await;
    }
    assert_eq!(swept(&th, noon_utc).await, 3);
    smtp.attempted(3).await;

    let private_board = create_reminder_board(first, ROOT_WS, "private", "Private Board").await;
    let private = cards_of(ROOT_WS, &private_board);
    let mut steps = Steps::of(&th);
    steps.name(
        "members",
        format!("{ROOT_WS}/containers/{private_board}/members"),
    );
    steps.name("leaving", &leaving_me.id);
    let asked = r#"POST {members} {"userId": "{leaving}", "role": "editor"} => 200"#;
    steps.run(asked).await;
    todo_card(first, &open, "Turned Off", &u2.id, due_day).await;
    todo_card(first, &private, "Left Behind", &leaving_me.id, due_day).await;
    assert_eq!(
        swept(&th, noon_utc + 60_000).await,
        2,
        "told in the app before"
    );
    // While their mail waits: one turns the reminders off, the other leaves the board.
    let asked = r#"
member: PATCH /users/me/settings {"notifyDue": false} => 200
DELETE {members}/{leaving} => 204"#;
    steps.run(asked).await;
    smtp.release();
    assert!(th.app.finish_background(Duration::from_secs(10)).await);

    let messages = smtp.messages().await.into_iter();
    let recipients: Vec<String> = messages.map(|message| message.recipient).collect();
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
    let th = mailing(&smtp).await;
    let me = th.client.me().await;
    let board_id = create_reminder_board(&th.client, ROOT_WS, "open", "Backlog").await;
    // 2026-09-10 12:00 UTC.
    let noon_utc: i64 = 1_789_041_600_000;
    let tomorrow = "2026-09-11";
    let org_id = org_of_board(&th, &board_id).await;
    let mut reminded = many_cards(&board_id, "Reminded", 60, &me.id, tomorrow);
    let org = th.app.store().for_org(&org_id).expect("the organization");
    let stored = org.insert_blocks(&mut reminded, &me.id).await;
    stored.expect("the cards are stored");
    // Reminded of the day before, in an hour before this one.
    let before = format!(
        "INSERT INTO due_reminder_sent (org_id, user_id, block_id, due_date, kind, sent_at) \
         SELECT '{org_id}', '{me}', id, '{tomorrow}', 'day_before', {before} FROM blocks \
         WHERE container_id = '{board_id}'",
        me = me.id,
        before = time_sql(noon_utc - 7_200_000),
    );
    let before = org.execute_unchecked(&before).await;
    before.expect("the reminders made before");
    let cards = cards_of(ROOT_WS, &board_id);
    todo_card(&th.client, &cards, "Assigned Since", &me.id, tomorrow).await;

    assert_eq!(swept(&th, noon_utc).await, 1);
    let queued = "SELECT recipient FROM mail_outbox WHERE kind = 'due_reminder'";
    let queued = outbox(&th, queued).await;
    // The reminder of the new card is mailed.
    assert_eq!(queued, ["user1@sample.com"], "the new card's reminder");
    let mailed = smtp.received(1).await;
    let said = &mailed[0].decoded;
    assert!(said.contains("Assigned Since"), "{said}");
    th.teardown().await;
    smtp.stop().await;
}

/// A reminder whose message the organization's plan holds (`over_quota`) is counted so
/// and gives its assignee's hour back: held all the hour, the plan raised, the next
/// reminder is mailed.
#[tokio::test]
async fn a_reminder_the_plan_holds_gives_the_hour_back() {
    let smtp = FakeSmtp::start_on(0).await;
    let setup = Setup::native()
        .smtp(smtp.settings())
        .metrics_at("127.0.0.1:0");
    let setup = setup.configure(crate::plans::on);
    let th = setup.start().await.init_basic().await;
    crate::plans::set_plan(&th, "workspace_mail_per_month", "0").await;
    let me = th.client.me().await;
    let noon_utc: i64 = 1_789_041_600_000;
    let due_day = "2026-09-10";
    let board = create_reminder_board(&th.client, ROOT_WS, "open", "Held Board").await;
    let cards = cards_of(ROOT_WS, &board);
    // As many as an assignee is mailed in an hour.
    for n in 0..60 {
        let title = format!("Held {n}");
        todo_card(&th.client, &cards, &title, &me.id, due_day).await;
    }
    assert_eq!(swept(&th, noon_utc).await, 60);
    let held = "SELECT count(*)::text FROM mail_outbox WHERE outcome = 'over_quota'";
    assert_eq!(outbox(&th, held).await, ["60"], "the plan holds every one");
    let labels = [("kind", "due_reminder"), ("outcome", "over_quota")];
    let counted = crate::metrics::scrape(&th).await;
    let counted = crate::metrics::sample(&counted, "fvoci_mail_outcomes_total", &labels);
    assert_eq!(counted, Some(60.0), "each is counted as held");

    crate::plans::set_plan(&th, "workspace_mail_per_month", "1000").await;
    todo_card(&th.client, &cards, "Mailed", &me.id, due_day).await;
    assert_eq!(swept(&th, noon_utc + 60_000).await, 1);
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
    let setup = Setup::native().smtp(smtp.settings());
    let setup = setup.configure(|config| config.smtp.mail_drain_concurrency = 3);
    let th = setup.start().await.init_basic().await;
    let me = th.client.me().await;
    let mut steps = Steps::of(&th);
    // At 2026-08-14T16:00Z, Asia/Seoul (UTC+9) is 2026-08-15 01:00 (D-0 for 2026-08-15),
    // while Pacific/Honolulu (UTC-10) is 2026-08-14 06:00 (D-1, not D-0).
    let asked = r#"PATCH /users/me/settings {"timeZone": "Asia/Seoul", "language": "en"} => 200"#;
    steps.run(asked).await;
    let board_id = create_reminder_board(&th.client, ROOT_WS, "open", "TZ Board").await;
    let cards = cards_of(ROOT_WS, &board_id);
    todo_card(&th.client, &cards, "Shifted Card", &me.id, "2026-08-15").await;
    // Occupy both non-recovery drain permits (`mail_drain_concurrency - 1 = 2`) with held
    // invitations so the due reminder waits unclaimed while the recipient changes TZ.
    let inv_path = format!("{ROOT_WS}/invitations");
    let link = th.client.post(&inv_path, &json!({"role": "member"})).await;
    let link: fvoci_model::Invitation = link.created_json();
    smtp.hold("@held.test");
    let recipients = ["h1@held.test", "h2@held.test"];
    let mail = json!({"token": link.token.expect("token"), "recipients": recipients});
    let sent = th.client.post(&format!("{inv_path}/mail"), &mail).await;
    sent.check_no_content();
    smtp.attempted(2).await;

    let seoul_due_day: i64 = 1_786_723_200_000; // 2026-08-14T16:00:00Z
    assert_eq!(swept(&th, seoul_due_day).await, 1);
    let asked = r#"PATCH /users/me/settings {"timeZone": "Pacific/Honolulu"} => 200"#;
    steps.run(asked).await;
    smtp.release();
    assert!(th.app.finish_background(Duration::from_secs(10)).await);
    let rows = "SELECT concat_ws(' ', kind, coalesce(outcome, 'waits')) \
                FROM mail_outbox WHERE kind = 'due_reminder'";
    assert_eq!(outbox(&th, rows).await, ["due_reminder withdrawn"]);
    let messages = smtp.messages().await;
    let stale = messages.iter().any(|m| m.recipient == "user1@sample.com");
    assert!(!stale, "stale reminder must not be sent");
    th.teardown().await;
    smtp.stop().await;
}
