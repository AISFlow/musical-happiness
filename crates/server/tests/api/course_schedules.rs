//! HTTP API tests for course schedules, unit amounts, time-zone "today" calculation,
//! no-auto-shift overdue semantics, manual shared/personal redistribution, workspace
//! learning today feeds, and full authorization / personal-date isolation (including
//! workspace/org admins, `joinOrgWorkspace`, guests, public links, websockets, webhooks,
//! SSO/password-confirmation walls, and archive round-trip).

use std::time::Duration;

use fvoci_model::{STUDY_DAYS_ALL, STUDY_DAYS_WEEKDAYS, WorkspaceRole};
use serde_json::Value;

use crate::board_broadcasts::WorkspaceSocket;
use crate::common::{Client, PASSWORD, Setup, TEST_WORKSPACE_ID, TestServer};
use crate::fake_oidc::FakeProvider;
use crate::oidc::{org_of, set_provider, with_key_and_private_addresses};
use crate::sso::{Passwords, admin_through_provider, require_sso};
use crate::steps::Steps;
use crate::webhook_sink::{WebhookSink, deliver, hear_everything, with_webhooks};

/// Makes it `iso` for the schedules of the server.
fn it_is(ts: &TestServer, iso: &str) {
    let now: jiff::Timestamp = iso.parse().expect("a time");
    ts.app.set_schedule_now_millis(Some(now.as_millisecond()));
}

/// A server at `iso`, its people, and the course `c` of the first of them, who made it
/// `visibility`. `S` is the path of its schedule, `U` that of its units, and `all-days`
/// and `weekdays` are what a schedule studies on.
async fn with_a_course(ts: &TestServer, iso: &str, visibility: &str) -> Steps {
    it_is(ts, iso);
    let mut steps = Steps::of(ts);
    steps.name("all-days", STUDY_DAYS_ALL.to_string());
    steps.name("weekdays", STUDY_DAYS_WEEKDAYS.to_string());
    steps.name("visibility", visibility);
    let course =
        r#"POST {ws}/courses {"visibility": "{visibility}", "title": "Biology"} => 201 | c=/id"#;
    steps.run(course).await;
    steps.name("C", steps.filled("{ws}/courses/{c}"));
    steps
}

const MORNING: &str = "2026-11-24T10:00:00Z";

async fn a_server() -> TestServer {
    Setup::local_mode().start().await.init_basic().await
}

/// Invalid unit amounts/dates and schedule fields on chapters are rejected with 400.
#[tokio::test]
async fn unit_amount_and_scheduled_date_validation_and_chapter_refusal() {
    let ts = a_server().await;
    let mut steps = with_a_course(&ts, MORNING, "private").await;
    let asked = r#"
POST {C}/units {"kind": "chapter", "title": "Ch 1"} => 201 | chapter=/id
POST {C}/units {"kind": "chapter", "title": "Bad", "amount": 10} => 400
POST {C}/units {"kind": "chapter", "title": "Bad", "amountUnit": "minutes"} => 400
POST {C}/units {"kind": "chapter", "title": "Bad", "scheduledDate": "2026-11-24"} => 400
POST {C}/units {"title": "U", "amount": 0} => 400
POST {C}/units {"title": "U", "amount": -5} => 400
POST {C}/units {"title": "U", "amount": 100001} => 400
POST {C}/units {"title": "U", "amountUnit": "hours"} => 400
POST {C}/units {"title": "U", "scheduledDate": "2026-02-30"} => 400
POST {C}/units {"title": "U", "scheduledDate": "not-a-date"} => 400
PATCH {C}/units/{chapter} {"amount": 15} => 400
PATCH {C}/units/{chapter} {"amount": null} => 400
PATCH {C}/units/{chapter} {"amountUnit": "pages"} => 400
PATCH {C}/units/{chapter} {"amountUnit": null} => 400
PATCH {C}/units/{chapter} {"scheduledDate": "2026-11-24"} => 400
PATCH {C}/units/{chapter} {"scheduledDate": null} => 400"#;
    steps.run(asked).await;
    ts.teardown().await;
}

/// Unit amount, amountUnit, and scheduledDate patch/clear cleanly and round-trip through
/// archive export/import.
#[tokio::test]
async fn unit_amount_and_scheduled_date_patch_clear_and_archive_roundtrip() {
    let ts = a_server().await;
    let mut steps = with_a_course(&ts, MORNING, "private").await;
    let asked = r#"
POST {C}/units {"kind": "chapter", "title": "Ch 1"} => 201 | chapter=/id
POST {C}/units {"parentId": "{chapter}", "title": "Quicksort", "amount": 45, "amountUnit": "minutes",
  "scheduledDate": "2026-11-25"} => 201 | u=/id
  | has {"amount": 45, "amountUnit": "minutes", "scheduledDate": "2026-11-25"}
PATCH {C}/units/{u} {"amount": 12, "amountUnit": "problems", "scheduledDate": null} => 200
  | has {"amount": 12, "amountUnit": "problems", "scheduledDate": null}
PATCH {C}/units/{u} {"scheduledDate": "2026-12-01"} => 200
  | has {"amount": 12, "scheduledDate": "2026-12-01"}
GET {ws}/containers/{c}/archive/export => 200"#;
    let archive = steps.run(asked).await;
    let other = crate::boards::another_workspace(&ts, &ts.client.me().await.id).await;
    let imported = crate::export::import(&ts.client, &other, &archive.body).await;
    imported.check_ok();
    steps.name("other", other);
    let tree = "GET /w/{other}/courses => 200 | imported=/0/id
GET /w/{other}/courses/{imported}/units => 200";
    let tree: Vec<Value> = steps.run(tree).await.ok_json();
    let unit = tree.iter().find(|unit| unit["title"] == "Quicksort");
    let unit = unit.expect("the imported unit");
    let is = [&unit["amount"], &unit["amountUnit"], &unit["scheduledDate"]];
    assert_eq!(
        is.map(Value::to_string),
        ["12", "\"problems\"", "\"2026-12-01\""]
    );
    ts.teardown().await;
}

/// At UTC 16:00, `Asia/Seoul` sees the next calendar day while `America/Los_Angeles` and UTC
/// ("auto") see the same day, changing `today`, `todayCount`, `overdueCount`, and
/// `getWorkspaceLearningToday` accordingly.
#[tokio::test]
async fn timezone_controls_today_and_overdue_for_seoul_vs_los_angeles_at_utc_16_00() {
    let ts = a_server().await;
    let mut steps = with_a_course(&ts, "2026-11-24T16:00:00Z", "open").await;
    let asked = r#"
PATCH /users/me/settings {"timeZone": "Asia/Seoul"} => 200
member: PATCH /users/me/settings {"timeZone": "America/Los_Angeles"} => 200
member: POST {ws}/containers/{c}/join {} => 200
POST {C}/units {"title": "Nov 24 unit", "scheduledDate": "2026-11-24"} => 201 | nov24=/id
POST {C}/units {"title": "Nov 25 unit", "scheduledDate": "2026-11-25"} => 201 | nov25=/id
GET {C}/schedule => 200 | has {"today": "2026-11-25", "overdueCount": 1, "todayCount": 1}
  | /units/*/overdue is [true, false]
member: GET {C}/schedule => 200 | has {"today": "2026-11-24", "overdueCount": 0, "todayCount": 1}
  | /units/0/overdue is false
GET {ws}/learning/today => 200 | /today is "2026-11-25" | /overdueUnits/*/unitId is ["{nov24}"]
  | /todayUnits/*/unitId is ["{nov25}"]
member: GET {ws}/learning/today => 200 | /today is "2026-11-24" | /overdueUnits is []
  | /todayUnits/*/unitId is ["{nov24}"]"#;
    steps.run(asked).await;
    ts.teardown().await;
}

/// Overdue incomplete units never auto-shift as days pass; only an explicit redistribute
/// updates them (personal redistribution updates only incomplete units in caller's TZ,
/// while shared redistribution updates shared scheduledDate across all live units).
#[tokio::test]
async fn overdue_never_auto_shifts_until_manual_redistribute() {
    let ts = a_server().await;
    let mut steps = with_a_course(&ts, "2026-11-02T09:00:00Z", "private").await;
    let days =
        r#"["2026-11-02", "2026-11-03", "2026-11-04", "2026-11-05", "2026-11-06", "2026-11-09"]"#;
    steps.name("days", days);
    steps
        .run(r#"PATCH /users/me/settings {"timeZone": "UTC"} => 200"#)
        .await;
    for name in ["first", "2", "3", "4", "5", "6"] {
        let unit =
            r#"POST {C}/units {"title": "Unit", "amount": 20, "amountUnit": "minutes"} => 201"#;
        steps.run(&format!("{unit} | {name}=/id")).await;
    }
    let asked = r#"
PUT {C}/schedule {"startDate": "2026-11-02", "targetDate": "2026-11-09", "studyDays": {weekdays},
  "autoAssign": true} => 200 | /units/*/scheduledDate is {days}
PUT {C}/units/{first}/progress {"completed": true} => 200"#;
    steps.run(asked).await;
    it_is(&ts, "2026-11-05T09:00:00Z");
    let within = |dates: &[Value], last: &str| {
        for date in dates {
            let date = date.as_str().expect("a date");
            assert!(("2026-11-05"..=last).contains(&date), "{date}");
        }
    };
    let personal = r#"
GET {C}/schedule => 200 | has {"today": "2026-11-05", "overdueCount": 2, "todayCount": 1}
  | /units/*/effectiveDate is {days}
POST {C}/my-schedule/redistribute {} => 200 | /overdueCount is 0 | /units/0/myPlannedDate is null
  | /units len 6 | /units/*/scheduledDate is {days}"#;
    let personal = steps.run(personal).await.value();
    let units = personal["units"].as_array().expect("units");
    let planned: Vec<Value> = units
        .iter()
        .map(|unit| unit["myPlannedDate"].clone())
        .collect();
    within(&planned[1..], "2026-11-09");
    let shared =
        r#"POST {C}/schedule/redistribute {"targetDate": "2026-11-13"} => 200 | /units len 6"#;
    let shared = steps.run(shared).await.value();
    let units = shared["units"].as_array().expect("units");
    let dates: Vec<Value> = units
        .iter()
        .map(|unit| unit["scheduledDate"].clone())
        .collect();
    within(&dates, "2026-11-13");
    ts.teardown().await;
}

/// Viewers, invited guests, and unjoined readers cannot edit shared schedules or unit
/// amounts; unjoined open readers can view shared schedules but cannot set personal
/// planned dates and do not see unjoined courses in `learning/today`.
#[tokio::test]
async fn non_editors_and_unjoined_readers_permission_matrix() {
    let ts = a_server().await;
    let mut steps = with_a_course(&ts, MORNING, "open").await;
    steps.identify("member").await;
    steps.new_person(&ts, "carol").await;
    steps.new_guest(&ts, "guest").await;
    let asked = r#"
POST {ws}/containers/{c}/members {"containerId": "{c}", "userId": "{member}", "role": "viewer"} => 200
POST {ws}/containers/{c}/members {"containerId": "{c}", "userId": "{guest}", "role": "viewer"} => 200
POST {C}/units {"title": "Cells", "amount": 30, "amountUnit": "minutes",
  "scheduledDate": "2026-11-24"} => 201 | u=/id
PUT {C}/schedule {"startDate": "2026-11-20", "targetDate": "2026-11-30", "studyDays": {all-days}} => 200
member, carol, guest: PUT {C}/schedule {"startDate": "2026-11-20", "targetDate": "2026-11-30",
  "studyDays": {all-days}} => 403
member, carol, guest: POST {C}/schedule/redistribute {} => 403
member, carol, guest: DELETE {C}/schedule => 403
member, carol, guest: PATCH {C}/units/{u} {"amount": 99} => 403
carol: GET {C}/schedule => 200 | /units/*/myPlannedDate is [null]
carol: PUT {C}/units/{u}/schedule {"plannedDate": "2026-11-26"} => 403
carol: POST {C}/my-schedule/redistribute {} => 403
carol: GET {ws}/learning/today => 200 | /todayUnits is []"#;
    steps.run(asked).await;
    ts.teardown().await;
}

/// Personal schedule writes broadcast nothing over websockets and post no webhook.
async fn assert_no_side_channels(
    ts: &TestServer,
    socket: &mut WorkspaceSocket,
    sink: &WebhookSink,
) {
    deliver(ts).await;
    assert_eq!(socket.drain().await, Vec::<Value>::new(), "no broadcast");
    assert!(sink.heard().is_empty(), "no webhook: {:?}", sink.kinds());
}

/// Personal `plannedDate` writes stay private across peers and invited guests, emit no
/// websocket broadcasts or webhooks, require the `plannedDate` key (`{}` -> 400), support
/// viewer personal redistribution, and revert to shared `scheduledDate` on `null`.
#[tokio::test]
async fn personal_planned_dates_stay_private_across_peers_guests_ws_and_webhooks() {
    let sink = WebhookSink::start().await;
    let setup = Setup::local_mode().configure(with_webhooks);
    let ts = setup.start().await.init_basic().await;
    hear_everything(&ts, &sink.url).await;
    let mut steps = with_a_course(&ts, MORNING, "open").await;
    steps.identify("member").await;
    steps.new_guest(&ts, "guest").await;
    let asked = r#"
POST {ws}/containers/{c}/members {"containerId": "{c}", "userId": "{member}", "role": "viewer"} => 200
POST {ws}/containers/{c}/members {"containerId": "{c}", "userId": "{guest}", "role": "viewer"} => 200
POST {C}/units {"title": "Cells", "scheduledDate": "2026-11-24"} => 201 | u=/id"#;
    steps.run(asked).await;
    let (bob, bob_id) = (&ts.client2, steps.named("member").to_owned());
    let mut socket = WorkspaceSocket::subscribe(&ts, bob, TEST_WORKSPACE_ID, &bob_id).await;
    deliver(&ts).await;
    sink.clear();
    // Omitting `plannedDate` (`{}`) must return 400 and NOT wipe Alice's stored date.
    let asked = r#"
PUT {C}/units/{u}/schedule {"plannedDate": "2026-11-18"} => 200 | /plannedDate is "2026-11-18"
PUT {C}/units/{u}/schedule {} => 400
guest: PUT {C}/units/{u}/schedule {"plannedDate": "2026-11-28"} => 200 | /plannedDate is "2026-11-28""#;
    steps.run(asked).await;
    assert_no_side_channels(&ts, &mut socket, &sink).await;
    // Bob uses the shared date, not Alice's overdue one.
    let asked = r#"
GET {C}/schedule => 200 | /units/0/myPlannedDate is "2026-11-18"
member: GET {C}/schedule => 200 | without 2026-11-18 | without 2026-11-28
  | /units/0/effectiveDate is "2026-11-24" | /units/0/overdue is false
member: POST {C}/my-schedule/redistribute {"fromDate": "2026-11-29", "targetDate": "2026-11-30",
  "studyDays": {all-days}} => 200
  | /units/0/myPlannedDate is "2026-11-29" | /units/0/scheduledDate is "2026-11-24""#;
    steps.run(asked).await;
    assert_no_side_channels(&ts, &mut socket, &sink).await;
    let asked = r#"
PUT {C}/units/{u}/schedule {"plannedDate": null} => 200 | /plannedDate is null
GET {C}/schedule => 200 | /units/0/effectiveDate is "2026-11-24" | /overdueCount is 0"#;
    steps.run(asked).await;
    ts.teardown().await;
}

/// Deleting a shared schedule is idempotent, clears `schedule` to `null`, preserves unit
/// `scheduledDate` and learner `plannedDate`, and shared `autoAssign` broadcasts
/// `blockChanged` to subscribers.
#[tokio::test]
async fn delete_schedule_is_idempotent_and_shared_auto_assign_broadcasts_updates() {
    let ts = a_server().await;
    let mut steps = with_a_course(&ts, MORNING, "open").await;
    steps.identify("member").await;
    let asked = r#"
POST {ws}/containers/{c}/members {"containerId": "{c}", "userId": "{member}", "role": "viewer"} => 200
POST {C}/units {"title": "Lesson 1"} => 201 | u=/id"#;
    steps.run(asked).await;
    let bob_id = steps.named("member").to_owned();
    let mut socket = WorkspaceSocket::subscribe(&ts, &ts.client2, TEST_WORKSPACE_ID, &bob_id).await;
    let asked = r#"
PUT {C}/schedule {"startDate": "2026-11-24", "targetDate": "2026-11-26", "studyDays": {all-days},
  "autoAssign": true} => 200 | /schedule not null | /units/0/scheduledDate is "2026-11-24""#;
    steps.run(asked).await;
    assert!(ts.app.finish_background(Duration::from_secs(5)).await);
    let messages = socket.drain().await;
    let unit = steps.named("u");
    let mut changed = messages
        .iter()
        .filter(|told| told["type"] == "blockChanged");
    let told = changed.any(|told| told["block"]["id"] == unit);
    assert!(
        told,
        "shared autoAssign broadcasts blockChanged: {messages:?}"
    );
    let asked = r#"
PUT {C}/units/{u}/schedule {"plannedDate": "2026-11-28"} => 200
DELETE {C}/schedule => 204
DELETE {C}/schedule => 204
GET {C}/schedule => 200 | /schedule is null | /units/0/scheduledDate is "2026-11-24"
  | /units/0/myPlannedDate is "2026-11-28""#;
    steps.run(asked).await;
    ts.teardown().await;
}

/// People at the devices of the first user, each in a zone: the header is
/// `X-Fvoci-Time-Zone`.
fn devices(steps: &mut Steps, client: &Client) {
    for (who, zone) in [
        ("seoul", "Asia/Seoul"),
        ("mars", "Mars/Olympus"),
        ("auto", "auto"),
        ("kiritimati", "Pacific/Kiritimati"),
        ("baker", "Etc/GMT+12"),
    ] {
        steps.person_with(who, client, ("X-Fvoci-Time-Zone", zone));
    }
}

/// Where the settings leave the time zone to the device (`auto`), today is the day in
/// the zone its `X-Fvoci-Time-Zone` names: at 15:30 UTC it is already the next day in
/// Seoul, for the schedule, its redistributions and the learning of today. Without the
/// header, or with one that names no zone, it is the day in UTC, and the request is not
/// refused; a zone of the settings counts before the header.
#[tokio::test]
async fn an_auto_time_zone_is_the_one_the_device_says() {
    let ts = a_server().await;
    let mut steps = with_a_course(&ts, "2026-11-24T15:30:00Z", "private").await;
    devices(&mut steps, &ts.client);
    // Kiritimati (UTC+14) is on the 25th, Baker Island (UTC-12) on the 24th. The last save
    // was made in Seoul, and the date it gave the unit stays when it is read again under
    // another zone: the device's day moves nothing of what is stored.
    let asked = r#"
PATCH /users/me/settings {"timeZone": "auto"} => 200
POST {C}/units {"title": "Nov 25 unit", "scheduledDate": "2026-11-25"} => 201 | u=/id
seoul: GET {C}/schedule => 200 | /today is "2026-11-25"
GET {C}/schedule => 200 | /today is "2026-11-24"
mars, auto: GET {C}/schedule => 200 | /today is "2026-11-24"
seoul: GET {ws}/learning/today => 200 | /today is "2026-11-25" | /todayUnits len 1
GET {ws}/learning/today => 200 | /today is "2026-11-24" | /todayUnits len 0
seoul: POST {C}/schedule/redistribute {"targetDate": "2026-11-30", "studyDays": {all-days}} => 200
  | /today is "2026-11-25"
seoul: POST {C}/my-schedule/redistribute {"targetDate": "2026-11-30", "studyDays": {all-days}} => 200
  | /today is "2026-11-25"
seoul: PUT {C}/schedule {"startDate": "2026-11-25", "targetDate": "2026-11-30", "studyDays": {all-days},
  "autoAssign": false} => 200 | /today is "2026-11-25" | /units/*/unitId is ["{u}"]
  | /units/*/scheduledDate is ["2026-11-25"]
PATCH /users/me/settings {"timeZone": "Pacific/Kiritimati"} => 200
baker: GET {C}/schedule => 200 | /today is "2026-11-25" | /units/*/unitId is ["{u}"]
  | /units/*/scheduledDate is ["2026-11-25"]"#;
    steps.run(asked).await;
    ts.teardown().await;
}

/// Where the settings say `auto`, a learner's reviews count today as the device's day,
/// as the course schedule does: at 2026-11-24T15:30Z a review a day ahead is on the 26th
/// in Seoul and on the 25th in UTC, and the reviews of today are those of the 25th in
/// Seoul and none in UTC. The Today hub counts in the device's zone too: Kiritimati
/// (UTC+14) is always a day or two past Baker Island (UTC-12), and a zone of the
/// settings counts before the device's.
#[tokio::test]
async fn reviews_and_the_today_hub_count_the_devices_day_where_auto() {
    let ts = a_server().await;
    let mut steps = with_a_course(&ts, "2026-11-24T15:30:00Z", "private").await;
    devices(&mut steps, &ts.client);
    let asked = r#"
PATCH /users/me/settings {"timeZone": "auto"} => 200
POST {C}/units {"title": "reviewed"} => 201 | u=/id
seoul: POST {C}/units/{u}/reviews {"intervalDays": 1} => 201 | /scheduledDate is "2026-11-26"
POST {C}/units/{u}/reviews {"intervalDays": 1} => 201 | /scheduledDate is "2026-11-25" | of-25th=/id
seoul: GET {ws}/learning/reviews/today => 200 | /*/id is ["{of-25th}"]
GET {ws}/learning/reviews/today => 200 | is []"#;
    steps.run(asked).await;
    let next = r#"seoul: POST {C}/reviews/{of-25th}/complete {"scheduleNextIntervalDays": 1} => 200
  | /nextReview/scheduledDate is "2026-11-26""#;
    steps.run(next).await;
    for path in ["/users/me/today", "{ws}/today"] {
        let mut today = async |who: &str| {
            let hub = format!("{who}: GET {path} => 200 | day=/today");
            steps.run(&hub).await;
            steps.named("day").to_owned()
        };
        let (east, west) = (today("kiritimati").await, today("baker").await);
        assert!(east > west, "{path}: the device's day, {east} past {west}");
    }
    let asked = r#"
PATCH /users/me/settings {"timeZone": "Asia/Seoul"} => 200
kiritimati: GET /users/me/today => 200 | today=/today
baker: GET /users/me/today => 200 | /today is "{today}""#;
    steps.run(asked).await;
    ts.teardown().await;
}

/// `getWorkspaceLearningToday` orders `todayUnits` by course creation then outline order,
/// orders `overdueUnits` by `effectiveDate` ascending then course/outline order, and
/// excludes trashed courses and trashed units.
#[tokio::test]
async fn workspace_learning_today_orders_multi_course_and_excludes_trash() {
    let ts = a_server().await;
    let mut steps = with_a_course(&ts, MORNING, "private").await;
    let asked = r#"
POST {ws}/courses {"visibility": "private", "title": "Course B"} => 201 | b=/id
POST {ws}/courses {"visibility": "private", "title": "Trashed Course"} => 201 | trashed=/id
POST {C}/units {"title": "A Today", "scheduledDate": "2026-11-24"} => 201 | a-today=/id
POST {C}/units {"title": "A Overdue Nov 22", "scheduledDate": "2026-11-22"} => 201 | a-over=/id
POST {C}/units {"title": "Deleted Unit", "scheduledDate": "2026-11-24"} => 201 | deleted=/id
POST {ws}/courses/{b}/units {"title": "B Today", "scheduledDate": "2026-11-24"} => 201 | b-today=/id
POST {ws}/courses/{b}/units {"title": "B Overdue", "scheduledDate": "2026-11-20"} => 201 | b-over=/id
POST {ws}/courses/{trashed}/units {"title": "Ghost", "scheduledDate": "2026-11-24"} => 201
DELETE {C}/units/{deleted} => 204
DELETE {ws}/containers/{trashed} => 204
GET {ws}/learning/today => 200 | /today is "2026-11-24"
  | /todayUnits/*/unitId is ["{a-today}", "{b-today}"]
  | /overdueUnits/*/unitId is ["{b-over}", "{a-over}"]"#;
    steps.run(asked).await;
    ts.teardown().await;
}

/// Public read links expose shared `scheduledDate` and never leak personal `plannedDate`.
#[tokio::test]
async fn public_link_exposes_shared_date_never_personal_planned_date() {
    let ts = a_server().await;
    let mut steps = with_a_course(&ts, MORNING, "open").await;
    let asked = r#"
member: POST {ws}/containers/{c}/join {} => 200
POST {C}/units {"title": "Lesson", "scheduledDate": "2026-11-24"} => 201 | u=/id
member: PUT {C}/units/{u}/schedule {"plannedDate": "2026-11-29"} => 200
POST {ws}/containers/{c}/public-link {"enabled": true} => 200
GET {ws}/containers/{c}/public-link => 200 | link=/token
nobody: GET /shared/{c}/units?readToken={link} => 200 | with 2026-11-24 | without 2026-11-29"#;
    steps.run(asked).await;
    ts.teardown().await;
}

/// An organization admin joining a workspace (`joinOrgWorkspace`) still cannot see a
/// private course's schedule, its units in `learning/today`, or its owner's personal
/// `plannedDate`.
#[tokio::test]
async fn org_admin_joining_workspace_cannot_read_private_course_schedules() {
    let ts = a_server().await;
    it_is(&ts, MORNING);
    let org_id = org_of(&ts).await;
    let mut steps = Steps::of(&ts);
    steps.identify("member").await;
    steps.name("org", org_id.clone());
    let lab = r#"POST /org/{org}/workspaces {"name": "Private Lab"} => 201 | lab=/id"#;
    steps.run(lab).await;
    let store = ts.app.store().for_org(&org_id).expect("org");
    let (lab, bob) = (steps.named("lab"), steps.named("member"));
    let added = store
        .add_workspace_member(lab, bob, WorkspaceRole::Admin)
        .await;
    added.expect("bob in the lab");
    let asked = r#"
member: POST /w/{lab}/courses {"visibility": "private", "title": "Bob Secret Study"} => 201 | c=/id
member: POST /w/{lab}/courses/{c}/units {"title": "Secret Unit", "scheduledDate": "2026-11-24"} => 201 | u=/id
member: PUT /w/{lab}/courses/{c}/units/{u}/schedule {"plannedDate": "2026-11-17"} => 200
POST /org/{org}/workspaces/{lab}/join {} => 200
GET /w/{lab}/courses/{c}/schedule => 404
GET /w/{lab}/learning/today => 200 | without {c} | without 2026-11-17"#;
    steps.run(asked).await;
    ts.teardown().await;
}

/// Personal-space course schedules require password confirmation on OIDC sessions, and
/// organization schedules sit behind the SSO wall.
#[tokio::test]
async fn own_space_and_sso_wall_protect_course_schedule_routes() {
    let fake = FakeProvider::start().await;
    let setup = Setup::local_mode().trusting_oidc_provider(&fake.certificate_der);
    let setup = setup.configure(|cfg| {
        with_key_and_private_addresses(cfg);
        "open".clone_into(&mut cfg.org_creation);
    });
    let ts = setup.start().await.init_basic().await;
    let org_id = org_of(&ts).await;
    set_provider(&ts, &org_id, &fake).await;
    let mut steps = Steps::of(&ts);
    steps.name("own", crate::own_space::own_workspace(&ts.client).await.id);
    let asked = r#"
POST /w/{own}/courses {"visibility": "private", "title": "Solo Schedule"} => 201 | c=/id
POST /w/{own}/courses/{c}/units {"title": "Solo 1", "scheduledDate": "2026-11-24"} => 201 | u=/id
member: GET /w/{own}/courses/{c}/schedule => 404
member: GET /w/{own}/learning/today => 404"#;
    steps.run(asked).await;
    let by_provider = admin_through_provider(&ts, &fake, &org_id).await;
    steps.person("by provider", &by_provider);
    let asked = r#"
by provider: GET /w/{own}/courses/{c}/schedule => 401 | because password_sign_in_required
by provider: GET /w/{own}/learning/today => 401 | because password_sign_in_required
by provider: PUT /w/{own}/courses/{c}/units/{u}/schedule {"plannedDate": "2026-11-25"} => 401
  | because password_sign_in_required"#;
    steps.run(asked).await;
    let password = serde_json::json!({"password": PASSWORD});
    let answer = by_provider
        .post("/users/me/password/confirm", &password)
        .await;
    answer.check_no_content();
    let cookie = answer.session_cookie().expect("a new cookie");
    let confirmed = Client::new(&ts.base_url, &cookie);
    steps.person("confirmed", &confirmed);
    let asked = r#"
confirmed: GET /w/{own}/courses/{c}/schedule => 200
confirmed: GET /w/{own}/learning/today => 200
confirmed: POST {root}/courses {"visibility": "open", "title": "Org Course"} => 201 | org-course=/id"#;
    steps.run(asked).await;
    let required = require_sso(&confirmed, &org_id, &fake, Passwords::Refused).await;
    required.check_ok();
    let asked = r"
member: GET {root}/courses/{org-course}/schedule => 401 | because sso_required
member: GET {root}/learning/today => 401 | because sso_required";
    steps.run(asked).await;
    ts.teardown().await;
}
