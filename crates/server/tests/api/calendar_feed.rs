//! HTTP API integration tests for personal `.ics` calendar subscription feeds:
//! management CRUD, token rotation & revocation, SHA-256-only DB storage, RFC 5545
//! format/folding/CRLF-injection safety, permission revocation, and 0% personal diary
//! exposure.

use fvoci_model::IssuedCalendarFeed;
use fvoci_store::testing::time_sql;
use serde_json::{Value, json};

use crate::common::{Client, ROOT_WORKSPACE_ID, ROOT_WS, Setup, TEST_WS, TestServer};
use crate::diaries::{a_diary, write_body, written};
use crate::fake_oidc::FakeProvider;
use crate::oidc::{org_of, server_for, set_provider};
use crate::own_space::own_workspace;
use crate::sso::admin_through_provider;
use crate::steps::Steps;

const DIARY_SENTINEL: &str = "PRIVATE-DIARY-SECRET-0x9f8e7d";
const SCORE_SENTINEL: &str = "PRIVATE-EXAM-SCORE-NOTE-0x4b2a";
const DAY: i64 = 86_400_000;

fn now() -> i64 {
    fvoci_server::auth::now_millis()
}

/// The day `days` after today, of UTC.
fn day_in(days: i64) -> String {
    let today = fvoci_model::utc_date(now()).expect("today");
    fvoci_model::add_days(&today, days).expect("a day")
}

/// Issues the feed of `who`, whose route, as anybody reads it, is `feed` from then on.
async fn issue_feed(steps: &mut Steps, who: &str) -> IssuedCalendarFeed {
    let asked = format!("{who}POST /users/me/calendar-feed {{}} => 201");
    let issued: IssuedCalendarFeed = steps.run(&asked).await.created_json();
    let (_, route) = issued.https_url.split_once("/api/v1").expect("a route");
    let token = route.strip_prefix("/calendar/");
    let token = token.and_then(|rest| rest.strip_suffix(".ics"));
    steps.name_redacted("token", token.expect("calendar URL ends with .ics"));
    steps.name_redacted("feed", route);
    issued
}

fn unfold_ics(ics: &str) -> Vec<String> {
    assert!(ics.ends_with("\r\n"), "ICS must terminate with CRLF");
    let stripped = ics.replace("\r\n", "");
    assert!(
        !stripped.contains('\r') && !stripped.contains('\n'),
        "ICS must never contain bare CR or LF"
    );
    for line in ics.split("\r\n") {
        assert!(
            line.len() <= 75,
            "RFC 5545 line exceeds 75 octets ({} bytes): {line:?}",
            line.len()
        );
    }
    ics.replace("\r\n ", "")
        .split("\r\n")
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect()
}

/// The unfolded lines of the feed.
async fn lines_of_the_feed(steps: &mut Steps) -> Vec<String> {
    unfold_ics(&steps.run("nobody: BARE {feed} => 200").await.text())
}

pub(crate) async fn due_board(client: &Client, ws: &str, visibility: &str, title: &str) -> String {
    let board = json!({
        "visibility": visibility, "title": title, "dueDatePropertyId": "due",
        "cardProperties": [
            {"id": "assignee", "name": "Assignee", "type": "person", "options": []},
            {"id": "due", "name": "Due", "type": "date", "options": []},
            {"id": "status", "name": "Status", "type": "select", "options": [
                {"id": "todo", "label": "Todo", "color": "default"},
                {"id": "done", "label": "Done", "color": "green"}
            ]}
        ],
        "doneWhen": {"propertyId": "status", "optionIds": ["done"]}
    });
    made(client, &format!("{ws}/boards"), &board).await
}

/// Makes `new` at `path`, and answers its identifier.
async fn made(client: &Client, path: &str, new: &Value) -> String {
    let made: Value = client.post(path, new).await.created_json();
    made["id"].as_str().expect("an id").to_owned()
}

pub(crate) async fn create_card(
    client: &Client,
    ws: &str,
    board_id: &str,
    title: &str,
    assignee_id: &str,
    due_value: Value,
    status_id: &str,
) -> String {
    let properties = json!({"assignee": assignee_id, "due": due_value, "status": status_id});
    let card = json!({"title": title, "properties": properties});
    made(client, &format!("{ws}/boards/{board_id}/cards"), &card).await
}

pub(crate) async fn seed_course_with_events(client: &Client, ws: &str, today_str: &str) {
    let mut steps = Steps::asked_by(client);
    let day = |days: i64| fvoci_model::add_days(today_str, days).expect("a day");
    for (name, value) in [
        ("space", ws.to_owned()),
        ("starts", (now() + 2 * DAY).to_string()),
        ("exam-day", day(7)),
        ("review-day", day(4)),
        ("score-note", SCORE_SENTINEL.to_owned()),
    ] {
        steps.name(name, value);
    }
    let asked = r#"
POST {space}/courses {"visibility": "private", "title": "Algorithms"} => 201 | c=/id
POST {space}/courses/{c}/units {"kind": "unit", "title": "Dynamic Programming"} => 201 | u=/id
POST {space}/courses/{c}/meetings {"title": "Weekly Study", "startsAt": {starts},
  "location": "Room 301; Wing B, Floor 3\\West",
  "notes": "Agenda; item 1, item 2\nATTACH:https://evil.example"} => 201
POST {space}/courses/{c}/exams {"title": "Final Exam", "examDate": "{exam-day}", "maxScore": 100.0,
  "description": "Comprehensive exam"} => 201 | exam=/id
PUT {space}/courses/{c}/exams/{exam}/my-score {"score": 95.0, "note": "{score-note}"} => 200
POST {space}/courses/{c}/units/{u}/reviews {"scheduledDate": "{review-day}", "intervalDays": 7} => 201"#;
    steps.run(asked).await;
}

#[tokio::test]
async fn calendar_feed_token_lifecycle_sha256_storage_rotation_and_revocation() {
    let th = Setup::local_mode().start().await.init_basic().await;
    let mut steps = Steps::of(&th);
    let asked = r#"
nobody: GET /users/me/calendar-feed => 401
nobody: POST /users/me/calendar-feed {} => 401
nobody: DELETE /users/me/calendar-feed => 401
GET /users/me/calendar-feed => 200 | is {"active": false}"#;
    steps.run(asked).await;
    let issued = issue_feed(&mut steps, "").await;
    assert!(issued.active, "newly issued feed must be active");
    let server_url = th.app.settings().server_url().as_str();
    assert!(
        issued.https_url.starts_with(server_url),
        "httpsUrl must use configured server_url"
    );
    assert!(
        issued.webcal_url.starts_with("webcal://"),
        "webcalUrl must use webcal:// scheme"
    );
    assert!(
        issued.webcal_url.ends_with(steps.named("feed")),
        "webcalUrl must share feed path with httpsUrl"
    );
    let token = steps.named("token").to_owned();
    assert_eq!(token.len(), 43, "256-bit base64url token");

    // DB stores ONLY the SHA-256 hex digest, never the plaintext token.
    let hashes = "SELECT token_hash FROM calendar_feed_tokens";
    let stored_hashes = th.app.store().texts_unchecked(hashes).await;
    let digest = fvoci_model::sha256_hex(token.as_bytes());
    assert!(
        stored_hashes.expect("read token_hash") == [digest],
        "the digest of the token alone is stored"
    );

    // The status never tells the token or the URLs again. The feed is read without a session,
    // under its whole name alone, and asked for as a calendar asks: by a plain GET.
    steps.name_redacted("old", steps.named("feed").to_owned());
    steps.name("made", issued.created_at.to_string());
    let asked = r"
GET /users/me/calendar-feed => 200 | without {token} | without webcal://
  | /createdAt is {made} | /lastUsedAt is null
nobody: BARE /calendar/{token} => 404
nobody: BARE {feed} => 200";
    let read = steps.run(asked).await;
    assert_eq!(read.header("content-type"), "text/calendar; charset=utf-8");
    assert_eq!(read.header("cache-control"), "private, no-store");
    let lines = unfold_ics(&read.text());
    assert_eq!(lines.first().map(String::as_str), Some("BEGIN:VCALENDAR"));
    assert_eq!(lines.last().map(String::as_str), Some("END:VCALENDAR"));
    steps
        .run("GET /users/me/calendar-feed => 200 | /lastUsedAt number")
        .await;

    // Another one takes the place of the first, until it is revoked.
    let rotated = issue_feed(&mut steps, "").await;
    assert!(rotated.https_url != issued.https_url, "another URL");
    let asked = r#"
nobody: BARE {old} => 404
nobody: BARE {feed} => 200
nobody: BARE /calendar/not-a-valid-token.ics => 404
DELETE /users/me/calendar-feed => 204
nobody: BARE {feed} => 404
GET /users/me/calendar-feed => 200 | is {"active": false}"#;
    steps.run(asked).await;
    th.teardown().await;
}

#[tokio::test]
async fn calendar_feed_includes_cards_courses_reviews_blocks_crlf_and_excludes_diaries() {
    let th = Setup::local_mode().start().await.init_basic().await;
    let mut steps = Steps::of(&th);
    let me = th.client.me().await.id;
    let board = due_board(&th.client, TEST_WS, "open", "Project;Alpha,Beta\\2026").await;
    let (today, due_day) = (day_in(0), day_in(3));
    for (title, due, status) in [
        (
            "Ship v1\r\nBEGIN:VEVENT\r\nSUMMARY:Injected;card,hack\\x",
            json!(due_day),
            "todo",
        ),
        (
            "Timed Deadline 한글테스트🎉",
            json!(now() + 5 * DAY),
            "todo",
        ),
        ("Completed Card Should Hide", json!(due_day), "done"),
    ] {
        let due = json!({"from": due});
        create_card(&th.client, TEST_WS, &board, title, &me, due, status).await;
    }
    seed_course_with_events(&th.client, TEST_WS, &today).await;

    // Personal Diary with today's entry — MUST have 0% exposure!
    let own_ws = format!("/w/{}", own_workspace(&th.client).await.id);
    let diary_path = a_diary(&th.client, &own_ws).await;
    let entry = json!({"date": today, "place": DIARY_SENTINEL});
    let entry = written(&th.client, &diary_path, &entry).await;
    let path = format!(
        "{diary_path}/entries/{}",
        entry["id"].as_str().expect("entry id")
    );
    write_body(&th.client, &path, &entry, DIARY_SENTINEL).await;

    issue_feed(&mut steps, "").await;
    let lines = lines_of_the_feed(&mut steps).await;
    let events = lines.iter().filter(|line| *line == "BEGIN:VEVENT");
    assert_eq!(events.count(), 5, "expected 5 events: {lines:?}");
    for part in [
        "Timed Deadline 한글테스트🎉",
        "Weekly Study",
        "Final Exam",
        "Review: Dynamic Programming",
    ] {
        let told = lines.iter().any(|line| line.contains(part));
        assert!(told, "{part}: {lines:?}");
    }
    for line in [
        r"LOCATION:Room 301\; Wing B\, Floor 3\\West",
        r"SUMMARY:Ship v1\nBEGIN:VEVENT\nSUMMARY:Injected\;card\,hack\\x",
    ] {
        assert!(lines.iter().any(|told| told == line), "{line}: {lines:?}");
    }
    assert!(!lines.iter().any(|l| l.starts_with("ATTACH:")));
    steps.name("diary", DIARY_SENTINEL);
    steps.name("score", SCORE_SENTINEL);
    let kept = "nobody: BARE {feed} => 200 | without {diary} | without {score} \
        | without Completed Card Should Hide";
    steps.run(kept).await;
    let hidden = [DIARY_SENTINEL, SCORE_SENTINEL, "Completed Card"];
    let told = hidden.map(|words| lines.iter().any(|line| line.contains(words)));
    assert_eq!(told, [false; 3], "of the diary, the score and what is done");
    th.teardown().await;
}

#[tokio::test]
async fn calendar_feed_enforces_live_permission_revocation_and_user_isolation() {
    let th = Setup::local_mode().start().await.init_basic().await;
    let mut steps = Steps::of(&th);
    steps.identify("member").await;
    let bob = steps.named("member");
    let board = due_board(&th.client, TEST_WS, "private", "Private Roadmap").await;
    let (title, due) = ("Bob Secret Task", json!({"from": day_in(2)}));
    create_card(&th.client, TEST_WS, &board, title, bob, due, "todo").await;
    steps.name("board", board);
    steps.name("starts", (now() + DAY).to_string());
    let asked = r#"
POST {ws}/containers/{board}/members {"containerId": "{board}", "userId": "{member}", "role": "editor"} => 200
POST {ws}/courses {"visibility": "private", "title": "Private Seminar"} => 201 | c=/id
POST {ws}/containers/{c}/members {"containerId": "{c}", "userId": "{member}", "role": "viewer"} => 200
POST {ws}/courses/{c}/meetings {"title": "Seminar Kickoff", "startsAt": {starts}, "location": "", "notes": ""} => 201"#;
    steps.run(asked).await;
    issue_feed(&mut steps, "member: ").await;
    let asked = r"
nobody: BARE {feed} => 200 | with Bob Secret Task | with Seminar Kickoff
# Revoke Bob's access to both private containers -> items disappear on next poll.
DELETE {ws}/containers/{board}/members/{member} => 204
DELETE {ws}/containers/{c}/members/{member} => 204
nobody: BARE {feed} => 200 | with VCALENDAR | without Bob Secret Task | without Seminar Kickoff";
    steps.run(asked).await;
    th.teardown().await;
}

#[tokio::test]
async fn calendar_feed_excludes_personal_space_including_under_sso_only_session() {
    let fake = FakeProvider::start().await;
    let th = server_for(&fake).await;
    let org_id = org_of(&th).await;
    set_provider(&th, &org_id, &fake).await;
    let mut steps = Steps::of(&th);
    let me = th.client.me().await.id;
    // A card of a shared workspace, and one with a course meeting of the personal space.
    let own_ws = format!("/w/{}", own_workspace(&th.client).await.id);
    for (ws, visibility, title) in [
        (ROOT_WS, "open", "Shared Visible Card"),
        (&own_ws, "private", "Personal Secret Card"),
    ] {
        let board = due_board(&th.client, ws, visibility, "Board").await;
        let due = json!({"from": day_in(3)});
        create_card(&th.client, ws, &board, title, &me, due, "todo").await;
    }
    steps.name("own", own_ws);
    steps.name("starts", (now() + DAY).to_string());
    let asked = r#"
POST {own}/courses {"visibility": "private", "title": "Personal Course"} => 201 | c=/id
POST {own}/courses/{c}/meetings {"title": "Personal Secret Meeting", "startsAt": {starts}, "location": "", "notes": ""}
  => 201"#;
    steps.run(asked).await;
    // SSO-only session is blocked from personal space (401 password_sign_in_required),
    // yet can still mint a calendar feed — which MUST exclude all personal-space items.
    let by_provider = admin_through_provider(&th, &fake, &org_id).await;
    steps.person("by provider", &by_provider);
    steps
        .run("by provider: GET {own}/boards => 401 | because password_sign_in_required")
        .await;
    issue_feed(&mut steps, "by provider: ").await;
    let asked = r"
nobody: BARE {feed} => 200 | with Shared Visible Card | without Personal Secret Card
  | without Personal Secret Meeting";
    steps.run(asked).await;
    th.teardown().await;
    fake.stop();
}

/// Sets members of the first user's row, as the system does.
async fn set_the_user(th: &TestServer, me: &str, members: &str) {
    let set = format!("UPDATE users SET {members} WHERE id = '{me}'");
    let set = th.app.store().system().execute_unchecked(&set).await;
    set.expect("the user is set");
}

#[tokio::test]
async fn calendar_feed_returns_404_on_invalid_utf8_and_enforces_account_and_pat_guards() {
    let th = Setup::local_mode().start().await.init_basic().await;
    let mut steps = Steps::of(&th);
    let me = th.client.me().await.id;
    steps.name("root-workspace", ROOT_WORKSPACE_ID);
    // Personal API tokens are forbidden on account-level calendar feed management routes.
    let asked = r#"
nobody: BARE /calendar/%FF.ics => 404
POST /users/me/api-tokens {"name": "agent", "scope": "write", "workspaceIds": ["{root-workspace}"]} => 201
  | agents=/token"#;
    steps.run(asked).await;
    let agent = th.client_with_token(steps.named("agents"));
    steps.person("agent", &agent);
    issue_feed(&mut steps, "").await;
    let asked = r"
agent: GET /users/me/calendar-feed => 403 | because token_forbidden_endpoint
agent: POST /users/me/calendar-feed {} => 403 | because token_forbidden_endpoint
agent: DELETE /users/me/calendar-feed => 403 | because token_forbidden_endpoint
nobody: BARE {feed} => 200";
    steps.run(asked).await;
    // processing_suspended_at blocks both management API (403) and live .ics feed (404).
    let at = time_sql(now());
    let suspended =
        format!("processing_suspended_at = {at}, processing_suspended_reason = 'audit'");
    set_the_user(&th, &me, &suspended).await;
    let asked = r"
GET /users/me/calendar-feed => 403 | because processing_suspended
POST /users/me/calendar-feed {} => 403 | because processing_suspended
DELETE /users/me/calendar-feed => 403 | because processing_suspended
nobody: BARE {feed} => 404";
    steps.run(asked).await;
    // Soft-deleted and erased accounts also return 404 on live .ics fetches.
    for members in [
        format!(
            "processing_suspended_at = NULL, processing_suspended_reason = NULL, deleted_at = {at}"
        ),
        format!("erase_started_at = {at}, erased_at = {at}"),
    ] {
        set_the_user(&th, &me, &members).await;
        steps.run("nobody: BARE {feed} => 404").await;
    }
    th.teardown().await;
}

#[tokio::test]
async fn calendar_feed_excludes_trashed_cards_trashed_containers_and_removed_members() {
    let th = Setup::local_mode().start().await.init_basic().await;
    let mut steps = Steps::of(&th);
    steps.identify("member").await;
    steps.name("org", org_of(&th).await);
    for (name, ws) in [("one", ROOT_WS), ("two", ROOT_WS), ("three", TEST_WS)] {
        let board = due_board(&th.client, ws, "open", name).await;
        steps.name(name, board);
    }
    for (name, ws, board, title) in [
        ("trashed", ROOT_WS, "one", "Card To Trash"),
        ("on-two", ROOT_WS, "two", "Card On Trashed Board"),
        ("on-one", ROOT_WS, "one", "Card Before Workspace Removal"),
        ("on-three", TEST_WS, "three", "Card Before Org Removal"),
    ] {
        let (board, bob) = (steps.named(board), steps.named("member"));
        let due = json!({"from": day_in(2)});
        let card = create_card(&th.client, ws, board, title, bob, due, "todo").await;
        steps.name(name, card);
    }
    issue_feed(&mut steps, "member: ").await;
    let asked = r#"
nobody: BARE {feed} => 200 | with Card To Trash | with Card On Trashed Board | with Card Before Workspace Removal
  | with Card Before Org Removal
# A card and a board in the trash are out of it at once, then what is of a workspace and of
# the organization Bob is removed from.
POST {root}/boards/{one}/cards/batch-delete {"cardIds": ["{trashed}"]} => 204
nobody: BARE {feed} => 200 | without Card To Trash
DELETE {root}/containers/{two} => 204
nobody: BARE {feed} => 200 | without Card On Trashed Board
DELETE {root}/members/{member} => 204
nobody: BARE {feed} => 200 | without Card Before Workspace Removal | with Card Before Org Removal
DELETE /org/{org}/members/{member} => 204
nobody: BARE {feed} => 200 | without Card Before Org Removal"#;
    steps.run(asked).await;
    th.teardown().await;
}

/// The first Monday after the day `day` (`YYYY-MM-DD`), as a day of the same form.
fn monday_after(day: &str) -> String {
    day.parse::<jiff::civil::Date>()
        .expect("a date")
        .nth_weekday(1, jiff::civil::Weekday::Monday)
        .expect("a Monday")
        .to_string()
}

#[tokio::test]
async fn calendar_feed_emits_rrule_for_due_anchored_recurring_cards_due_on_a_date_only() {
    let th = Setup::local_mode().start().await.init_basic().await;
    let mut steps = Steps::of(&th);
    let board = due_board(&th.client, ROOT_WS, "private", "Recurring Feed").await;
    let until = day_in(30);
    let expected_until = until.replace('-', "");
    for (name, value) in [
        ("board", board),
        ("me", th.client.me().await.id),
        // On one of its weekdays: a rule on weekdays from any other day is left out.
        ("due", monday_after(&day_in(3))),
        ("until", until),
        ("at", (now() + 3 * DAY).to_string()),
        ("todo", r#""assignee": "{me}", "status": "todo""#.to_owned()),
    ] {
        steps.name(name, value);
    }
    steps.name("todo", steps.filled(steps.named("todo")));
    // One that is due at a time keeps its wall-clock time and weekday where it is completed,
    // which no rule from its UTC `DTSTART` keeps: its event is its next due point alone.
    let asked = r#"
POST {root}/boards/{board}/cards {"title": "Standup Due Anchored", "properties": {{todo}, "due": {"from": "{due}"}},
  "recurrence": {"every": 2, "unit": "week", "anchor": "due", "byWeekday": ["mon", "wed"], "until": "{until}"}} => 201
POST {root}/boards/{board}/cards {"title": "Chore Done Anchored", "properties": {{todo}, "due": {"from": "{due}"}},
  "recurrence": {"every": 1, "unit": "week", "anchor": "done"}} => 201
POST {root}/boards/{board}/cards {"title": "Timed Weekly", "properties": {{todo}, "due": {"from": {at}}},
  "recurrence": {"every": 1, "unit": "week", "anchor": "due", "byWeekday": ["mon"]}} => 201"#;
    steps.run(asked).await;
    issue_feed(&mut steps, "").await;
    let lines = lines_of_the_feed(&mut steps).await;
    assert!(
        lines.iter().any(|line| line == "SUMMARY:Timed Weekly"),
        "the timed card is in the feed: {lines:?}"
    );
    let rules = lines.iter().filter(|line| line.starts_with("RRULE:"));
    let expected =
        format!("RRULE:FREQ=WEEKLY;INTERVAL=2;BYDAY=MO,WE;WKST=MO;UNTIL={expected_until}");
    assert_eq!(
        rules.collect::<Vec<_>>(),
        [&expected],
        "only the due-anchored card due on a date should emit RRULE: {lines:?}"
    );
    th.teardown().await;
}

/// The `RRULE` of each card of the feed by its title, `None` for an event without one.
fn rules_by_summary(lines: &[String]) -> std::collections::BTreeMap<String, Option<String>> {
    let mut rules = std::collections::BTreeMap::new();
    let (mut summary, mut rule) = (None, None);
    for line in lines {
        if line == "BEGIN:VEVENT" {
            (summary, rule) = (None, None);
        } else if let Some(title) = line.strip_prefix("SUMMARY:") {
            summary = Some(title.to_owned());
        } else if let Some(value) = line.strip_prefix("RRULE:") {
            rule = Some(value.to_owned());
        } else if line == "END:VEVENT"
            && let Some(title) = summary.take()
        {
            rules.insert(title, rule.take());
        }
    }
    rules
}

/// A card due on a range of dates repeats in the feed by the rule of its deadlines (the
/// range's last days), or by none where no rule counted from its last day gives them: a
/// rule of Mondays for a card whose deadlines are Wednesdays would put every one of them
/// on the wrong day.
#[tokio::test]
async fn calendar_feed_gives_a_ranged_card_the_rule_of_its_deadlines_or_none() {
    use jiff::civil::{Date, Weekday};

    let th = Setup::local_mode().start().await.init_basic().await;
    let mut steps = Steps::of(&th);
    let me = th.client.me().await.id;
    let board_id = due_board(&th.client, ROOT_WS, "private", "Ranged Feed").await;
    let today: Date = day_in(0).parse().expect("a date");
    let day = |date: Date, days: i64| {
        let later = date.checked_add(jiff::Span::new().days(days));
        later.expect("a day")
    };
    let on = |weekday| day(today, 7).nth_weekday(1, weekday).expect("a weekday");
    let (monday, friday) = (on(Weekday::Monday), on(Weekday::Friday));
    let month = day(today, 40).first_of_month();
    let mondays = json!({"every": 1, "unit": "week", "anchor": "due", "byWeekday": ["mon"]});
    let fridays = json!({"every": 2, "unit": "week", "anchor": "due", "byWeekday": ["fri"]});
    let monthly = json!({"every": 1, "unit": "month", "anchor": "due"});
    let weekly = json!({"every": 1, "unit": "week", "anchor": "due"});
    // Due from the first day on, over so many more, and the rule it repeats by.
    let cases = [
        ("Monday rule Mon-Wed", &mondays, monday, 2, None),
        ("Friday fortnight Fri-Mon", &fridays, friday, 3, None),
        (
            "Monthly across a month's end",
            &monthly,
            day(month, 24),
            9,
            None,
        ),
        (
            "Monthly within a month",
            &monthly,
            day(month, 9),
            2,
            Some("FREQ=MONTHLY"),
        ),
        ("Weekly Mon-Wed", &weekly, monday, 2, Some("FREQ=WEEKLY")),
        (
            "Monday rule one Monday",
            &mondays,
            monday,
            0,
            Some("FREQ=WEEKLY;BYDAY=MO"),
        ),
    ];
    for (title, recurrence, first, more, _) in &cases {
        let mut due = json!({"from": first.to_string()});
        if *more > 0 {
            due["to"] = json!(day(*first, *more).to_string());
        }
        let properties = json!({"assignee": me, "due": due, "status": "todo"});
        let card = json!({"title": title, "properties": properties, "recurrence": recurrence});
        made(
            &th.client,
            &format!("{ROOT_WS}/boards/{board_id}/cards"),
            &card,
        )
        .await;
    }
    issue_feed(&mut steps, "").await;
    let lines = lines_of_the_feed(&mut steps).await;
    let rules = rules_by_summary(&lines);
    for (title, _, first, more, expected) in &cases {
        let last = day(*first, *more);
        assert_eq!(
            rules.get(*title),
            Some(&expected.map(str::to_owned)),
            "{title} (due until {last}): {lines:?}"
        );
        let start = format!("DTSTART;VALUE=DATE:{}", last.strftime("%Y%m%d"));
        assert!(
            lines.contains(&start),
            "{title} starts on its deadline {last}: {lines:?}"
        );
    }
    th.teardown().await;
}
