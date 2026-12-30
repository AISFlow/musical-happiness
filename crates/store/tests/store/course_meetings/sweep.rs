//! The sweep of upcoming meetings in batches: each member of each meeting is told once,
//! whatever a statement binds, within the meeting's organization, and left their newest.

use std::collections::BTreeSet;
use std::time::Duration;

use fvoci_model::ContainerRole;
use fvoci_store::Store;
use fvoci_store::testing::time_sql;
use sqlx::Connection as _;

use super::{create_course, enroll, new_meeting};
use crate::account_erasure::T0;
use crate::common::{self, TestStore};

const DAY: i64 = 24 * 60 * 60 * 1000;

/// Courses of the test's workspace with meetings that start within a day of [`T0`].
struct Scene {
    test: TestStore,
    /// Each of those meetings, with the members of its course.
    due: Vec<(String, BTreeSet<String>)>,
}

/// Three courses of one admin: Ann, Bob and Cid are in the first, which has three
/// meetings within the day and one after it; Cid and Dan in the second, which has two;
/// nobody else in the third, which has one.
async fn scene() -> Scene {
    let test = common::setup().await;
    let mut people = Vec::new();
    for name in ["admin", "ann", "bob", "cid", "dan"] {
        let user_id = common::user(&test, name).await;
        common::works_in(&test, &test.workspace_id, &user_id).await;
        people.push(user_id);
    }
    let [admin, ann, bob, cid, dan] = &people[..] else {
        unreachable!("five people were made");
    };
    let mut due = Vec::new();
    for (enrolled, meetings) in [(vec![ann, bob, cid], 3), (vec![cid, dan], 2), (vec![], 1)] {
        let course = create_course(&test, &test.workspace_id, admin).await;
        for user_id in &enrolled {
            enroll(&test, &course, user_id, ContainerRole::Viewer).await;
        }
        let members: BTreeSet<String> = enrolled.into_iter().chain([admin]).cloned().collect();
        for nth in 0..meetings {
            let soon = new_meeting("Soon", T0 + 3_600_000 + nth);
            let meeting = test.create_course_meeting(&course, &soon).await;
            due.push((meeting.expect("a meeting").id, members.clone()));
        }
        if meetings == 3 {
            let later = new_meeting("Later", T0 + DAY + 60_000);
            let later = test.create_course_meeting(&course, &later).await;
            later.expect("a meeting after the day");
        }
    }
    Scene { test, due }
}

/// The notifications of upcoming meetings, the first made first: `meeting|recipient`.
async fn told(store: &Store) -> Vec<String> {
    let lines = store.texts_unchecked(
        "SELECT block_id::text || '|' || recipient_id::text FROM notifications \
         WHERE kind = 'meeting_upcoming' ORDER BY id",
    );
    lines.await.expect("the notifications are read")
}

/// How many statements made the notifications there are: the rows a statement makes
/// carry its number in its transaction (`cmin`), and those of another carry another.
async fn statements_that_told(store: &Store) -> String {
    let counted = store.texts_unchecked(
        "SELECT count(DISTINCT xmin::text || '/' || cmin::text)::text FROM notifications",
    );
    counted.await.expect("counted").remove(0)
}

/// `meeting|recipient` for each member of each meeting of `due`.
fn every_member_of(due: &[(String, BTreeSet<String>)]) -> BTreeSet<String> {
    due.iter()
        .flat_map(|(meeting, members)| members.iter().map(move |user| format!("{meeting}|{user}")))
        .collect()
}

/// Six meetings of three courses, nineteen notifications, two rows a statement: every
/// member of every meeting is told once, a meeting after another and its members in the
/// order of their identifiers, each row as one notification was made, and a second sweep
/// makes nothing.
#[tokio::test]
async fn a_sweep_in_small_batches_tells_each_member_of_each_meeting_once_in_their_order() {
    let Scene { test, due } = scene().await;
    let system = test.system();
    let sent = system.notify_upcoming_meetings_in_batches_of(2, T0, DAY);
    let sent = sent.await.expect("a sweep");
    let lines = told(&system).await;
    assert_eq!(lines.len(), 19, "{lines:?}");
    let once: BTreeSet<String> = lines.iter().cloned().collect();
    assert_eq!(once, every_member_of(&due));

    let mut runs: Vec<(&str, Vec<&str>)> = Vec::new();
    for line in &lines {
        let (meeting, recipient) = line.split_once('|').expect("a meeting and a recipient");
        match runs.last_mut() {
            Some((last, recipients)) if *last == meeting => recipients.push(recipient),
            _ => runs.push((meeting, vec![recipient])),
        }
    }
    assert_eq!(runs.len(), due.len(), "a meeting's are made together");
    for (meeting, recipients) in &runs {
        assert!(recipients.is_sorted(), "{meeting}: {recipients:?}");
    }
    let in_rows: Vec<&str> = runs.iter().flat_map(|(_, of)| of.iter().copied()).collect();
    let answered: Vec<&str> = sent.iter().map(|told| told.recipient_id.as_str()).collect();
    assert_eq!(answered, in_rows, "answered in the order they were made");
    assert!(sent.iter().all(|told| told.org_id == test.org_id));

    let at = time_sql(T0);
    let as_one_is_made = format!(
        "SELECT count(*)::text FROM notifications AS n WHERE n.kind = 'meeting_upcoming' \
         AND n.org_id = '{}' AND n.source_id = n.block_id AND n.actor_id IS NULL \
         AND n.made_by IS NULL AND n.times = 1 AND n.doers = '[]' AND n.counted = '[]' \
         AND n.read_at IS NULL AND n.archived_at IS NULL AND n.created_at = {at} \
         AND n.updated_at = {at} AND n.container_id = (SELECT m.container_id \
         FROM course_meetings AS m WHERE m.id = n.block_id AND m.notified_at = {at})",
        test.org_id
    );
    let whole = system.texts_unchecked(&as_one_is_made).await;
    assert_eq!(whole.expect("counted"), ["19"]);

    let again = system.notify_upcoming_meetings(T0, DAY).await;
    assert_eq!(again.expect("a second sweep").len(), 0, "told once");
    let again = system.notify_upcoming_meetings_in_batches_of(2, T0, DAY);
    assert_eq!(again.await.expect("a third sweep").len(), 0, "told once");
    assert_eq!(
        told(&system).await,
        lines,
        "a sweep of nothing new makes nothing"
    );
    test.teardown().await;
}

/// The sweep a server runs, whose statements bind three hundred rows, tells whom a sweep
/// of one row a statement told: in one statement that makes the nineteen notifications,
/// where the other takes nineteen.
#[tokio::test]
async fn a_sweep_tells_the_same_in_one_batch_as_in_many() {
    let Scene { test, due } = scene().await;
    let system = test.system();
    let sent = system.notify_upcoming_meetings_in_batches_of(1, T0, DAY);
    assert_eq!(sent.await.expect("a sweep").len(), 19);
    let in_rows = statements_that_told(&system).await;
    assert_eq!(in_rows, "19", "a statement a row");
    let mut in_many = told(&system).await;
    in_many.sort();
    for undo in [
        "DELETE FROM notifications",
        "UPDATE course_meetings SET notified_at = NULL",
    ] {
        system.execute_unchecked(undo).await.expect("undone");
    }

    let sent = system.notify_upcoming_meetings(T0, DAY).await;
    assert_eq!(sent.expect("a sweep").len(), 19);
    let in_a_batch = statements_that_told(&system).await;
    assert_eq!(in_a_batch, "1", "a statement for all");
    let mut in_one = told(&system).await;
    in_one.sort();
    assert_eq!(in_one, in_many);
    assert_eq!(in_one.len(), every_member_of(&due).len());
    test.teardown().await;
}

/// A member who leaves the course while a sweep runs is told nothing by the statements
/// that begin after: each asks, as it writes, who is a member then. The first statement
/// that tells, of the two members of a meeting, waits for the row of the organization
/// its notifications name, which the test holds; Bob leaves, and it goes on as it
/// began. The next, of the other meeting, tells the admin alone, though the sweep read
/// Bob as a member, and the sweep answers with the three it told.
#[tokio::test]
async fn a_member_who_leaves_while_a_sweep_runs_is_told_nothing_after() {
    let test = common::setup().await;
    let admin = common::user(&test, "admin").await;
    let bob = common::user(&test, "bob").await;
    for user_id in [&admin, &bob] {
        common::works_in(&test, &test.workspace_id, user_id).await;
    }
    let course = create_course(&test, &test.workspace_id, &admin).await;
    enroll(&test, &course, &bob, ContainerRole::Viewer).await;
    for nth in 0..2 {
        let soon = new_meeting("Soon", T0 + 1000 + nth);
        let made = test.create_course_meeting(&course, &soon).await;
        made.expect("a meeting");
    }
    let mut gate = common::connect_past_the_store(&test.database_connection()).await;
    let hold = format!(
        "BEGIN; SELECT 1 FROM organizations WHERE id = '{}' FOR UPDATE",
        test.org_id
    );
    let closed = sqlx::raw_sql(sqlx::AssertSqlSafe(hold)).execute(&mut gate);
    closed.await.expect("the organization is held");

    let system = test.system();
    let sweep = system.notify_upcoming_meetings_in_batches_of(2, T0, DAY);
    let leaves = async {
        let waiting = "SELECT count(*) FROM pg_stat_activity \
                       WHERE datname = current_database() AND wait_event_type = 'Lock'";
        let waits = async {
            while sqlx::query_scalar::<_, i64>(waiting)
                .fetch_one(&mut gate)
                .await
                .expect("asked")
                == 0
            {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        };
        let waited = tokio::time::timeout(Duration::from_secs(10), waits).await;
        waited.expect("the sweep waits for the organization");
        let leave = format!(
            "DELETE FROM container_members WHERE container_id = '{course}' \
             AND user_id = '{bob}'; COMMIT"
        );
        let left = sqlx::raw_sql(sqlx::AssertSqlSafe(leave)).execute(&mut gate);
        left.await.expect("Bob leaves");
    };
    let (sent, ()) = tokio::join!(sweep, leaves);
    let sent = sent.expect("a sweep");
    gate.close().await.expect("the connection closes");

    let lines = told(&system).await;
    let of = |user_id: &str| lines.iter().filter(|line| line.ends_with(user_id)).count();
    assert_eq!((of(&admin), of(&bob)), (2, 1), "{lines:?}");
    let answered: Vec<&str> = sent.iter().map(|told| told.recipient_id.as_str()).collect();
    let to = |user_id: &str| answered.iter().filter(|told| **told == user_id).count();
    assert_eq!((to(&admin), to(&bob)), (2, 1), "{sent:?}");
    test.teardown().await;
}

/// Two organizations, each with a course and a meeting, and one person in both courses.
/// A handle of one claims and tells its own meeting alone; the sweep of every
/// organization then tells the other's, to its members alone and as a row of it. Who is
/// enrolled in a course without working in its workspace is told nothing. A meeting more
/// of each is then claimed by one sweep of every organization, which reads the members
/// of both courses in one statement and tells them in one: each within their own.
#[tokio::test]
async fn a_sweep_tells_a_meeting_to_the_members_of_its_own_organization_alone() {
    let test = common::setup().await;
    let system = test.system();
    let (other_org, other_workspace) = common::organization(&system, "other").await;
    let other = system.for_org(&other_org).expect("an identifier");
    let ann = common::user(&test, "ann").await;
    let both = common::user(&test, "both").await;
    let bob = common::user(&other, "bob").await;
    for user_id in [&ann, &both] {
        common::works_in(&test, &test.workspace_id, user_id).await;
    }
    for user_id in [&bob, &both] {
        common::works_in(&other, &other_workspace, user_id).await;
    }
    let here = create_course(&test, &test.workspace_id, &ann).await;
    let there = create_course(&other, &other_workspace, &bob).await;
    enroll(&test, &here, &both, ContainerRole::Viewer).await;
    enroll(&other, &there, &both, ContainerRole::Viewer).await;
    // Bob works in the other organization alone.
    enroll(&test, &here, &bob, ContainerRole::Viewer).await;
    let soon = new_meeting("Soon", T0 + 1000);
    let mine = test.create_course_meeting(&here, &soon).await;
    let mine = mine.expect("a meeting here").id;
    let theirs = other.create_course_meeting(&there, &soon).await;
    let theirs = theirs.expect("a meeting there").id;

    let sent = test.notify_upcoming_meetings_in_batches_of(1, T0, DAY);
    let sent = sent.await.expect("the sweep of one organization");
    assert!(sent.iter().all(|told| told.org_id == test.org_id));
    let unclaimed = other.list_course_meetings(&there).await.expect("listed");
    assert_eq!(unclaimed[0].notified_at, None, "another's meeting is left");

    let sent = system.notify_upcoming_meetings(T0, DAY).await;
    let sent = sent.expect("the sweep of every organization");
    assert!(sent.iter().all(|told| told.org_id == other_org), "{sent:?}");
    let rows = "SELECT org_id::text || '|' || block_id::text || '|' || recipient_id::text \
                FROM notifications ORDER BY 1";
    let mut expected = vec![
        format!("{}|{mine}|{ann}", test.org_id),
        format!("{}|{mine}|{both}", test.org_id),
        format!("{other_org}|{theirs}|{bob}"),
        format!("{other_org}|{theirs}|{both}"),
    ];
    expected.sort();
    let lines = system.texts_unchecked(rows).await;
    assert_eq!(lines.expect("read"), expected);

    let later = new_meeting("Later", T0 + 2000);
    let mine = test.create_course_meeting(&here, &later).await;
    let mine = mine.expect("a meeting here").id;
    let theirs = other.create_course_meeting(&there, &later).await;
    let theirs = theirs.expect("a meeting there").id;
    let sent = system.notify_upcoming_meetings(T0, DAY).await;
    let sent = sent.expect("a sweep of two organizations");
    let mut answered: Vec<String> = sent
        .iter()
        .map(|told| format!("{}|{}", told.org_id, told.recipient_id))
        .collect();
    answered.sort();
    let mut of_both = vec![
        format!("{}|{ann}", test.org_id),
        format!("{}|{both}", test.org_id),
        format!("{other_org}|{bob}"),
        format!("{other_org}|{both}"),
    ];
    of_both.sort();
    assert_eq!(answered, of_both);
    expected.extend([
        format!("{}|{mine}|{ann}", test.org_id),
        format!("{}|{mine}|{both}", test.org_id),
        format!("{other_org}|{theirs}|{bob}"),
        format!("{other_org}|{theirs}|{both}"),
    ]);
    expected.sort();
    let lines = system.texts_unchecked(rows).await;
    assert_eq!(lines.expect("read"), expected);
    let in_one = format!(
        "SELECT count(DISTINCT xmin::text || '/' || cmin::text)::text FROM notifications \
         WHERE block_id IN ('{mine}', '{theirs}')"
    );
    let in_one = system.texts_unchecked(&in_one).await;
    assert_eq!(in_one.expect("counted"), ["1"], "one statement of both");
    test.teardown().await;
}

/// How many notifications the person has, as `read|mentions|of meetings|all`.
async fn inbox(test: &TestStore, user_id: &str) -> String {
    let query = format!(
        "SELECT count(*) FILTER (WHERE read_at IS NOT NULL) || '|' \
         || count(*) FILTER (WHERE kind = 'mention') || '|' \
         || count(*) FILTER (WHERE kind = 'meeting_upcoming') || '|' || count(*) \
         FROM notifications WHERE recipient_id = '{user_id}'"
    );
    let counted = test.texts_unchecked(&query).await;
    counted.expect("counted").remove(0)
}

/// A person who has ten thousand notifications, three of them read, is told of two
/// meetings and then of two more: each time the oldest go, those that were read first,
/// and never one of the meetings. Who has few keeps all.
#[tokio::test]
async fn a_sweep_leaves_each_person_it_tells_their_newest_ten_thousand() {
    let test = common::setup().await;
    let admin = common::user(&test, "admin").await;
    let full = common::user(&test, "full").await;
    for user_id in [&admin, &full] {
        common::works_in(&test, &test.workspace_id, user_id).await;
    }
    let course = create_course(&test, &test.workspace_id, &admin).await;
    enroll(&test, &course, &full, ContainerRole::Viewer).await;
    let seed = format!(
        "INSERT INTO notifications (id, org_id, recipient_id, kind, source_id, block_id, \
         container_id, created_at, updated_at, read_at) \
         SELECT gen_random_uuid(), '{}', '{full}', 'mention', gen_random_uuid(), \
         gen_random_uuid(), gen_random_uuid(), at, at, CASE WHEN n <= 3 THEN at END \
         FROM (SELECT n, {} - n * INTERVAL '1 second' AS at \
         FROM generate_series(1, 10000) AS n) AS old",
        test.org_id,
        time_sql(T0)
    );
    let seeded = test.execute_unchecked(&seed).await;
    assert_eq!(seeded.expect("seeded"), 10_000);

    for nth in 0..2 {
        let soon = new_meeting("Soon", T0 + 1000 + nth);
        let made = test.create_course_meeting(&course, &soon).await;
        made.expect("a meeting");
    }
    let sent = test.notify_upcoming_meetings_in_batches_of(1, T0, DAY);
    assert_eq!(sent.await.expect("a sweep").len(), 4);
    assert_eq!(inbox(&test, &full).await, "1|9998|2|10000", "two read went");
    assert_eq!(inbox(&test, &admin).await, "0|0|2|2");

    for nth in 0..2 {
        let soon = new_meeting("Sooner", T0 + 500 + nth);
        let made = test.create_course_meeting(&course, &soon).await;
        made.expect("a meeting");
    }
    let sent = test.notify_upcoming_meetings(T0, DAY).await;
    assert_eq!(sent.expect("a sweep").len(), 4);
    let line = inbox(&test, &full).await;
    assert_eq!(
        line, "0|9996|4|10000",
        "the last read and the oldest unread"
    );
    let oldest = format!(
        "SELECT count(*)::text FROM notifications WHERE recipient_id = '{full}' \
         AND updated_at <= {} - 10000 * INTERVAL '1 second'",
        time_sql(T0)
    );
    let oldest = test.texts_unchecked(&oldest).await;
    assert_eq!(oldest.expect("read"), ["0"], "the oldest went");
    assert_eq!(inbox(&test, &admin).await, "0|0|4|4");

    // Four more than the person may have, and the statements of a sweep that read by
    // the rows there are, asked how they read: none reads a table whole, the second
    // told the two of one more meeting, and the third took the five oldest.
    let at = time_sql(T0);
    let more = format!(
        "INSERT INTO notifications (id, org_id, recipient_id, kind, source_id, block_id, \
         container_id, created_at, updated_at) SELECT gen_random_uuid(), '{}', '{full}', \
         'mention', gen_random_uuid(), gen_random_uuid(), gen_random_uuid(), {at}, {at} \
         FROM generate_series(1, 4)",
        test.org_id
    );
    let seeded = test.execute_unchecked(&more).await;
    assert_eq!(seeded.expect("seeded"), 4);
    let courses = [(test.org_id.clone(), course.clone())];
    let (system, people) = (test.system(), [full.as_str(), admin.as_str()]);
    let plan = system.plan_of_a_meeting_sweep(&courses, &people, 10_000, T0);
    let plan = plan.await.expect("explained").join("\n");
    assert!(!plan.contains("Seq Scan"), "no table read whole:\n{plan}");
    let statements = plan.matches("Planning Time").count();
    assert_eq!(statements, 3, "three statements:\n{plan}");
    assert_eq!(inbox(&test, &full).await, "0|9995|5|10000", "five went");
    assert_eq!(inbox(&test, &admin).await, "0|0|5|5");
    // The five that went are the five oldest: no mention is left as old as the fifth
    // of them, and the one after it is.
    for (seconds, left) in [(9995, "0"), (9994, "1")] {
        let as_old = format!(
            "SELECT count(*)::text FROM notifications WHERE recipient_id = '{full}' \
             AND kind = 'mention' AND updated_at <= {at} - {seconds} * INTERVAL '1 second'"
        );
        let as_old = test.texts_unchecked(&as_old).await;
        assert_eq!(as_old.expect("read"), [left], "{seconds} seconds before");
    }
    test.teardown().await;
}
