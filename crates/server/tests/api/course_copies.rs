//! Copying a course (`duplicateContainer` for `ContainerKind::Course`), creating course
//! templates and courses from templates (including the built-in course template with day
//! shifting), authorization/guest/SSO/cross-org isolation, and course Prometheus metrics.

use fvoci_model::{
    CopyContainerToWorkspaceRequest, CourseScheduleView, DiaryDate, DuplicateAs,
    STUDY_DAYS_WEEKDAYS, Session, StudyDays,
};
use fvoci_server::app::Device;
use serde_json::{Value, json};

use crate::common::{PASSWORD, ROOT_WORKSPACE_ID, Setup, TEST_WORKSPACE_ID, TEST_WS, TestServer};
use crate::export::import;
use crate::fake_oidc::FakeProvider;
use crate::files::{upload, uploaded_id};
use crate::metrics::scrape;
use crate::oidc::{org_of, set_provider, with_key_and_private_addresses};
use crate::own_space::{own_workspace, workspaces_and_own};
use crate::references::made;
use crate::references_shared::references_in;
use crate::references_to::body_naming;
use crate::sso::{Passwords, admin_through_provider, require_sso};
use crate::steps::Steps;

/// 2026-12-31 20:00 UTC: the last evening of 2026 in UTC, and 2027-01-01 in Seoul.
const NEW_YEARS_EVE: i64 = 1_798_747_200_000;

/// How many days after the day of its copy each unit of the built-in course is, copied on a
/// Thursday and on each of the six days after it. The template's units are 0, 2, 6, 9 and 13
/// days after its start, and one that would be on a weekend goes on to the next weekday
/// that no unit before it has.
const DAYS_AFTER_A_COPY: [[i32; 5]; 7] = [
    [0, 4, 6, 11, 13],
    [0, 3, 6, 10, 13],
    [2, 3, 6, 9, 13],
    [1, 2, 8, 9, 15],
    [0, 2, 7, 9, 14],
    [0, 2, 6, 9, 13],
    [0, 2, 6, 9, 13],
];

/// A course that is no template, and has no mark of one.
const NO_TEMPLATE: &str = r#"/kind is "course" | /isTemplate not true | /isBuiltin not true
  | /properties lacks onboarding | /properties lacks templateKey | /properties lacks templateLanguage
  | /properties lacks templateBaseDate | /properties lacks templateSchedule"#;

/// Names `builtin` the built-in course template in English, or by its key, in the templates of
/// a workspace. `listed` is who asks for them and where, as in `member: GET {ws}`.
async fn name_the_builtin(steps: &mut Steps, listed: &str) {
    let listed: Vec<Value> = steps
        .run(&format!("{listed}/templates => 200"))
        .await
        .ok_json();
    let mut courses = listed.iter().filter(|listed| {
        listed["isBuiltin"] == true
            && listed["kind"] == "course"
            && listed["properties"]["templateKey"] == "course-study-plan"
    });
    let builtin = courses.next().expect("the built-in course template");
    steps.name("builtin", crate::diaries::text_of(builtin, "id"));
}

/// A course `c` of a chapter `chapter` with units `u1` and `u2` below it and one in the
/// trash, whose bodies have an image, a file and references; with a schedule, a comment, a
/// public link, a member, and the progress and the plan of the first user.
async fn a_rich_course(steps: &mut Steps, ts: &TestServer, external_card: &str) {
    let asked = r#"
POST {ws}/courses {"visibility": "open", "title": "Rust Systems", "description": "Study plan", "icon": "🎓"} => 201 | c=/id
POST {ws}/courses/{c}/units {"kind": "chapter", "title": "Chapter 1"} => 201 | chapter=/id
POST {ws}/courses/{c}/units {"parentId": "{chapter}", "title": "Ownership", "amount": 45, "amountUnit": "minutes",
  "scheduledDate": "2026-12-02"} => 201 | u1=/id | read-1=/updatedAt
POST {ws}/courses/{c}/units {"parentId": "{chapter}", "title": "Borrowing", "amount": 20, "amountUnit": "pages",
  "scheduledDate": "2026-12-04"} => 201 | u2=/id | read-2=/updatedAt
POST {ws}/courses/{c}/units {"parentId": "{chapter}", "title": "Trashed unit"} => 201 | trashed=/id
DELETE {ws}/courses/{c}/units/{trashed} => 204
PUT {ws}/courses/{c}/schedule {"startDate": "2026-12-01", "targetDate": "2026-12-10", "studyDays": 31} => 200
POST {ws}/courses/{c}/units/{u1}/comments {"body": {says private discussion}} => 201
POST {ws}/containers/{c}/public-link {"enabled": true} => 200
POST {ws}/containers/{c}/members {"containerId": "{c}", "userId": "{member}", "role": "editor"} => 200
PUT {ws}/courses/{c}/units/{u1}/progress {"completed": true, "lastPosition": "chapter-1-mark"} => 200
PUT {ws}/courses/{c}/units/{u1}/schedule {"plannedDate": "2026-12-09"} => 200"#;
    steps.run(asked).await;
    let course = steps.named("c").to_owned();
    for (name, file, bytes) in [
        ("pic", "diagram.png", &b"png-bytes\n"[..]),
        ("doc", "notes.pdf", b"%PDF-notes\n"),
    ] {
        let uploaded = uploaded_id(&upload(&ts.client, &course, file, bytes).await);
        steps.name(name, uploaded);
    }
    let (u1, u2) = (steps.named("u1"), steps.named("u2"));
    let naming = body_naming("see", &[u2, external_card, u1]);
    steps.name("naming", naming.to_string());
    let asked = r#"
GET {ws}/courses/{c}/units/{u1} => 200 | read-1=/updatedAt
GET {ws}/courses/{c}/units/{u2} => 200 | read-2=/updatedAt
PATCH {ws}/courses/{c}/units/{u1} {"readAt": {read-1}, "body": {naming}} => 200
PATCH {ws}/courses/{c}/units/{u2} {"readAt": {read-2}, "body": {"type": "doc", "content": [
  {"type": "image", "attrs": {"fileId": "{pic}"}}, {"type": "file", "attrs": {"fileId": "{doc}"}}]}} => 200"#;
    steps.run(asked).await;
}

#[tokio::test]
async fn course_duplication_copies_structure_amounts_schedule_files_and_refs_without_personal_data()
{
    let ts = Setup::local_mode().start().await.init_basic().await;
    let elsewhere = made(&ts.client, TEST_WS, "open", "elsewhere").await;
    let mut steps = Steps::of(&ts);
    steps.identify("member").await;
    a_rich_course(&mut steps, &ts, &elsewhere.card).await;
    // The structure and the amounts, with the shared schedule; and the files of its own.
    let asked = r#"
POST {ws}/containers/{c}/duplicate {} => 201 | copy=/containers/0/id | /containers/0 has {"kind": "course",
  "visibility": "private", "title": "Rust Systems copy", "description": "Study plan", "icon": "🎓"}
GET {ws}/courses/{copy}/units => 200 | /*/title is ["Chapter 1", "Ownership", "Borrowing"] | chapter-2=/0/id
  | /*/amount is [null, 45, 20] | /*/amountUnit is [null, "minutes", "pages"]
  | /*/scheduledDate is [null, "2026-12-02", "2026-12-04"] | /0/parentId is "" | /0/id not "{chapter}"
  | /1/id not "{u1}" | /2/id not "{u2}" | copy-1=/1/id | copy-2=/2/id
  | /1/parentId is "{chapter-2}" | /2/parentId is "{chapter-2}"
GET {ws}/courses/{copy}/units/{copy-2} => 200 | /body/content/0/attrs/fileId not "{pic}"
  | /body/content/1/attrs/fileId not "{doc}" | pic-2=/body/content/0/attrs/fileId | doc-2=/body/content/1/attrs/fileId"#;
    steps.run(asked).await;
    for (file, bytes) in [("pic-2", "png-bytes\n"), ("doc-2", "%PDF-notes\n")] {
        steps.name("file", steps.named(file).to_owned());
        let copied = steps.ask("GET {ws}/containers/{copy}/files/{file}").await;
        copied.check_ok();
        assert_eq!(copied.text(), bytes, "the bytes of {file}");
    }
    // References within the course are to its copy, and those out of it are kept.
    let one = steps
        .run("GET {ws}/courses/{copy}/units/{copy-1} => 200")
        .await;
    let referred = references_in(&one.value()["body"]);
    let copies = [
        steps.named("copy-2"),
        &elsewhere.card,
        steps.named("copy-1"),
    ];
    assert_eq!(referred, copies);
    // Nothing of a person, no discussion, no link, no member and no version is copied.
    let asked = r#"
GET {ws}/courses/{copy}/schedule => 200
  | /schedule has {"startDate": "2026-12-01", "targetDate": "2026-12-10", "studyDays": 31}
  | /units/*/myPlannedDate is [null, null] | /units/*/completed is [false, false]
GET {ws}/courses/{copy}/progress => 200 | is []
GET {ws}/courses/{copy}/units/{copy-1}/comments => 200 | is []
GET {ws}/containers/{copy}/public-link => 200 | /enabled is false
GET {ws}/containers/{copy}/members => 200 | len 1"#;
    steps.run(asked).await;
    let versions = ts.app.store().body_versions(steps.named("copy-1")).await;
    assert_eq!(versions.expect("versions"), [], "body versions excluded");
    ts.teardown().await;
}

/// A course of the first user as a template and back: the template is in the list of
/// templates alone, is titled in the language of who makes it, and keeps the schedule and
/// nobody's progress.
async fn verify_user_course_template_round_trip(steps: &mut Steps) {
    let asked = r#"
POST {root}/courses {"visibility": "open", "title": "Linear Algebra"} => 201 | c=/id
POST {root}/courses/{c}/units {"title": "Vectors", "amount": 30, "amountUnit": "minutes",
  "scheduledDate": "2026-12-05"} => 201 | u=/id
PUT {root}/courses/{c}/schedule {"startDate": "2026-12-01", "targetDate": "2026-12-20", "studyDays": 31} => 200
PUT {root}/courses/{c}/units/{u}/progress {"completed": true, "lastPosition": "p.12"} => 200
POST {root}/containers/{c}/duplicate?asTemplate=true {} => 201 | t=/containers/0/id
  | /containers/0 has {"isTemplate": true, "kind": "course", "title": "New course template"}
GET {root}/templates => 200 | some {"id": "{t}"}
GET {root}/courses => 200 | some {"id": "{c}"} | no {"id": "{t}"}
GET {root}/learning/today => 200 | without {t}
POST {root}/containers/{t}/duplicate {} => 201 | made=/containers/0/id
  | /containers/0/isTemplate not true | /containers/0/title is "New course template"
GET {root}/courses/{made}/schedule => 200 | /schedule/targetDate is "2026-12-20"
GET {root}/courses/{made}/progress => 200 | is []
PATCH /users/me/settings {"language": "ko"} => 200
POST {root}/containers/{c}/duplicate?asTemplate=true {} => 201 | /containers/0/title is "새 학습 템플릿""#;
    steps.run(asked).await;
}

#[tokio::test]
async fn course_template_round_trip_and_builtin_course_template_day_shift_and_unmarking() {
    let setup = Setup::native().with_templates();
    let ts = setup.start().await.init_basic().await;
    let mut steps = Steps::of(&ts);
    verify_user_course_template_round_trip(&mut steps).await;

    // The built-in template (in Korean, as the user is now) copied on New Year's Eve in UTC,
    // and on New Year's Day in Seoul: its schedule and its units move to that day.
    name_the_builtin(&mut steps, "GET {root}").await;
    let user = ts.client.me().await.id;
    let device = Device::default();
    let copied = async |builtin: &str| {
        let (to, copy) = (ROOT_WORKSPACE_ID, DuplicateAs::Copy);
        let app = &ts.app;
        let copied = app.duplicate_container_at(builtin, &user, to, copy, &device, NEW_YEARS_EVE);
        copied.await.expect("copied").0.containers[0].id.clone()
    };
    steps.name("copy", copied(steps.named("builtin")).await);
    steps
        .run(&format!(
            "GET {{root}}/containers/{{copy}} => 200 | {NO_TEMPLATE}"
        ))
        .await;
    let asked = r#"
GET {root}/courses/{copy}/schedule => 200 | /units len 5 | /units/0/scheduledDate is "2026-12-31"
  | /schedule has {"startDate": "2026-12-31", "targetDate": "2027-01-13", "studyDays": 31}
GET {root}/courses/{copy}/units => 200"#;
    let units: Value = steps.run(asked).await.value();
    let titled = |title: &str| {
        let mut units = units.as_array().expect("units").iter();
        let unit = units.find(|unit| unit["title"] == title);
        crate::diaries::text_of(unit.expect("a unit of that title"), "id")
    };
    steps.name("practice", titled("실전 연습 문제 풀기"));
    let practice = steps
        .run("GET {root}/courses/{copy}/units/{practice} => 200")
        .await;
    let referred = references_in(&practice.value()["body"]);
    assert_eq!(referred, [titled("핵심 개념 정리")], "the copy's own unit");
    steps
        .run(r#"PATCH /users/me/settings {"timeZone": "Asia/Seoul"} => 200"#)
        .await;
    steps.name("seoul", copied(steps.named("builtin")).await);
    let next_day =
        r#"GET {root}/courses/{seoul}/schedule => 200 | /schedule/startDate is "2027-01-01""#;
    steps.run(next_day).await;
    ts.teardown().await;
}

#[tokio::test]
async fn course_duplication_permissions_own_space_guest_sso_and_cross_org_isolation() {
    let provider = FakeProvider::start().await;
    let setup = Setup::native().with_templates();
    let setup = setup.trusting_oidc_provider(&provider.certificate_der);
    let setup = setup.configure(|config| {
        with_key_and_private_addresses(config);
        "open".clone_into(&mut config.org_creation);
    });
    let ts = setup.start().await.init_basic().await;
    let mut steps = Steps::of(&ts);
    steps.identify("member").await;
    steps.new_guest(&ts, "course_guest").await;
    steps.new_person(&ts, "course_outsider").await;
    for (name, who) in [("own", ""), ("outsiders-own", "course_outsider")] {
        let own = own_workspace(steps.client(who)).await.id;
        steps.name(name, format!("/w/{own}"));
    }
    // Shared workspace: open course readable by unjoined member, but duplication requires
    // membership (403); private 404, and a viewer's to copy, but no guest's. The owner copies
    // what is in their own space and the built-in template there. Whoever is outside of the
    // organization finds nothing.
    let asked = r#"
POST {ws}/courses {"visibility": "open", "title": "Open Study"} => 201 | open=/id
POST {ws}/courses {"visibility": "private", "title": "Private Study"} => 201 | private=/id
member: POST {ws}/containers/{open}/duplicate {} => 403
member: POST {ws}/containers/{open}/join {} => 200
member: POST {ws}/containers/{open}/duplicate {} => 201
member: POST {ws}/containers/{private}/duplicate {} => 404
POST {ws}/containers/{private}/members {"containerId": "{private}", "userId": "{member}", "role": "viewer"} => 200
member: POST {ws}/containers/{private}/duplicate {} => 201
POST {ws}/containers/{private}/members {"containerId": "{private}", "userId": "{course_guest}", "role": "viewer"} => 200
course_guest: GET {ws}/containers/{private} => 200
course_guest: POST {ws}/containers/{private}/duplicate {} => 404
course_outsider: POST {outsiders-own}/containers/{open}/duplicate {} => 404
POST {own}/courses {"visibility": "private", "title": "My Study"} => 201 | mine=/id
POST {own}/containers/{mine}/duplicate {} => 201"#;
    steps.run(asked).await;
    name_the_builtin(&mut steps, "GET {own}").await;
    steps
        .run("POST {own}/containers/{builtin}/duplicate {} => 201")
        .await;

    // Once the organization asks for its provider, a session by password copies nothing.
    let org_id = org_of(&ts).await;
    set_provider(&ts, &org_id, &provider).await;
    let sso_admin = admin_through_provider(&ts, &provider, &org_id).await;
    let required = require_sso(&sso_admin, &org_id, &provider, Passwords::Refused).await;
    required.check_ok();
    steps
        .run("POST {ws}/containers/{open}/duplicate {} => 401")
        .await;
    ts.teardown().await;
}

#[tokio::test]
async fn course_metrics_record_creations_copies_completions_and_schedule_redistributions() {
    let setup = Setup::native().with_templates().metrics_at("127.0.0.1:0");
    let ts = setup.start().await.init_basic().await;
    let mut steps = Steps::of(&ts);
    name_the_builtin(&mut steps, "GET {ws}").await;
    let asked = r#"
POST {ws}/courses {"visibility": "open", "title": "Metrics Course"} => 201 | c=/id
POST {ws}/courses/{c}/units {"title": "Unit 1"} => 201 | u=/id
POST {ws}/containers/{builtin}/duplicate {} => 201
POST {ws}/containers/{c}/duplicate {} => 201"#;
    steps.run(asked).await;
    let exported = steps.ask("GET {ws}/containers/{c}/archive/export").await;
    exported.check_ok();
    let imported = import(&ts.client, TEST_WORKSPACE_ID, &exported.body).await;
    imported.check_ok();
    let asked = r#"
PUT {ws}/courses/{c}/units/{u}/progress {"completed": true} => 200
PUT {ws}/courses/{c}/units/{u}/progress {"completed": false} => 200
PUT {ws}/courses/{c}/schedule {"startDate": "2026-12-01", "targetDate": "2026-12-10", "studyDays": 31,
  "autoAssign": true} => 200
POST {ws}/courses/{c}/schedule/redistribute {"fromDate": "2026-12-02", "targetDate": "2026-12-12",
  "studyDays": 31} => 200
POST {ws}/courses/{c}/my-schedule/redistribute {"fromDate": "2026-12-03", "targetDate": "2026-12-12",
  "studyDays": 31} => 200"#;
    steps.run(asked).await;
    let body = scrape(&ts).await;
    for expected in [
        r#"fvoci_courses_created_total{source="blank"} 1"#,
        r#"fvoci_courses_created_total{source="template"} 1"#,
        r#"fvoci_courses_created_total{source="duplicate"} 1"#,
        r#"fvoci_courses_created_total{source="import"} 1"#,
        r#"fvoci_containers_copied_total{kind="course",work="duplicate"} 2"#,
        r#"fvoci_containers_copied_total{kind="course",work="export"} 1"#,
        r#"fvoci_containers_copied_total{kind="course",work="import"} 1"#,
        r#"fvoci_course_unit_completions_total{action="completed"} 1"#,
        r#"fvoci_course_unit_completions_total{action="uncompleted"} 1"#,
        r#"fvoci_course_schedule_redistributions_total{scope="shared_auto"} 1"#,
        r#"fvoci_course_schedule_redistributions_total{scope="shared_manual"} 1"#,
        r#"fvoci_course_schedule_redistributions_total{scope="personal"} 1"#,
    ] {
        assert!(body.contains(expected), "missing `{expected}` in:\n{body}");
    }
    for forbidden in ["org_id=", "course_id=", "user_id="] {
        assert!(!body.contains(forbidden), "label `{forbidden}` found");
    }
    ts.teardown().await;
}

/// A course's copy to another workspace takes the course's stored schedule only, as its
/// copy in the workspace does: a `templateSchedule` the course was given is a built-in
/// template's example, no schedule of it. That copy once took one, and answered 400 for
/// one that was no schedule.
#[tokio::test]
async fn a_course_copied_to_another_workspace_takes_no_template_schedule_it_was_given() {
    let ts = Setup::native().start().await.init_basic().await;
    let mut steps = Steps::of(&ts);
    let (store, user_id) = (ts.app.store(), ts.client.me().await.id);
    steps.name("own", own_workspace(&ts.client).await.id);
    let example = json!({"startDate": "2026-01-05", "targetDate": "2026-02-27", "studyDays": 31});
    for given in [json!("next week"), example] {
        let course = r#"POST {ws}/courses {"visibility": "private", "title": "Given a schedule"} => 201 | c=/id"#;
        steps.run(course).await;
        let stored = store.get_container(steps.named("c")).await;
        let mut stored = stored.expect("the course");
        let mark = "templateSchedule".to_owned();
        stored.properties.insert(mark, given);
        let inserted = store.insert_container(&mut stored, &user_id).await;
        inserted.expect("given one");
        let asked = r#"
GET {ws}/containers/{c} => 200 | /properties/templateSchedule not null
POST {ws}/containers/{c}/copy-to-workspace {"targetWorkspaceId": "{own}"} => 201 | copy=/container/id
  | without templateSchedule
GET /w/{own}/courses/{copy}/schedule => 200 | /schedule is null"#;
        steps.run(asked).await;
    }
    ts.teardown().await;
}

/// Across two separate organizations under PostgreSQL RLS (`org_creation = "open"`):
/// org 2 cannot duplicate or export org 1's open course or user course template, while
/// org 2 CAN list and duplicate the built-in course template into its own workspace.
#[tokio::test]
async fn course_duplication_cross_org_isolation_and_builtin_templates() {
    let setup = Setup::native().on_an_empty_database().with_templates();
    let setup = setup.configure(|config| "open".clone_into(&mut config.org_creation));
    let ts = setup.start().await;
    let mut steps = Steps::asked_by(&ts.anonymous());
    for who in ["alpha", "beta"] {
        steps.name("who", who);
        let asked = r#"
POST /register {"username": "{who}", "email": "{who}@example.com", "password": "{password}",
  "organizationName": "{who} Org"} => 201"#;
        steps.run(asked).await;
        let client = ts.login(who, PASSWORD).await;
        let first = &workspaces_and_own(&client).await.0[0].id;
        steps.name(who, format!("/w/{first}"));
        steps.person(who, &client);
    }
    let asked = r#"
alpha: POST {alpha}/courses {"visibility": "open", "title": "Alpha Open Course"} => 201 | c=/id
alpha: POST {alpha}/containers/{c}/duplicate?asTemplate=true {} => 201 | t=/containers/0/id
beta: POST {beta}/containers/{c}/duplicate {} => 404
beta: POST {beta}/containers/{t}/duplicate {} => 404
beta: GET {beta}/containers/{c}/archive/export => 404"#;
    steps.run(asked).await;
    name_the_builtin(&mut steps, "beta: GET {beta}").await;
    let asked = r#"
beta: POST {beta}/containers/{builtin}/duplicate {} => 201 | copy=/containers/0/id | /containers/0/kind is "course"
beta: GET {beta}/courses/{copy}/schedule => 200 | /schedule not null | /units len 5"#;
    steps.run(asked).await;
    ts.teardown().await;
}

/// The built-in course template copied to another workspace (`copyContainerToWorkspace`)
/// is a course of the copier's today, as a copy in its own workspace is: its schedule
/// starts on the day it was copied in the copier's time zone, and carries no mark of a
/// template.
#[tokio::test]
async fn the_builtin_course_template_copied_to_another_workspace_starts_on_the_day_it_was_copied() {
    let setup = Setup::native().with_templates();
    let ts = setup.start().await.init_basic().await;
    let mut steps = Steps::of(&ts);
    steps.name("own", own_workspace(&ts.client).await.id);
    name_the_builtin(&mut steps, "GET {ws}").await;
    let today = || {
        let today = fvoci_model::DiaryDate::of_utc_millis(fvoci_server::auth::now_millis());
        today.expect("today").to_string()
    };
    let before = today();
    let asked = r#"
POST {ws}/containers/{builtin}/copy-to-workspace {"targetWorkspaceId": "{own}"} => 201 | copy=/container/id"#;
    steps.run(asked).await;
    let after = today();
    steps
        .run(&format!(
            "GET /w/{{own}}/containers/{{copy}} => 200 | {NO_TEMPLATE}"
        ))
        .await;
    steps
        .run("GET /w/{own}/courses/{copy}/schedule => 200 | started=/schedule/startDate")
        .await;
    let started = steps.named("started");
    assert!(
        [before, after].iter().any(|day| day == started),
        "starts on {started}"
    );
    // Its first unit is on that day, or on the Monday after where the day is of a weekend.
    let weekdays = StudyDays::try_new(STUDY_DAYS_WEEKDAYS).expect("a mask");
    let first = weekdays.first_from(started.parse().expect("a day"));
    steps.name("first", first.expect("a weekday").to_string());
    let asked =
        r#"GET /w/{own}/courses/{copy}/schedule => 200 | /units/0/scheduledDate is "{first}""#;
    steps.run(asked).await;

    // Copied on each day of a week, every unit is on a weekday, each on the day of its
    // own that `DAYS_AFTER_A_COPY` tells. Moved by the days between alone, the plan of
    // Monday to Friday has units on a weekend on five of the seven.
    let session = Session {
        user_id: ts.client.me().await.id,
        ..Session::default()
    };
    let request = CopyContainerToWorkspaceRequest {
        target_workspace_id: steps.named("own").to_owned(),
        title: None,
    };
    let device = Device::default();
    for (day, after) in (0..).zip(DAYS_AFTER_A_COPY) {
        let now = NEW_YEARS_EVE + day * 86_400_000;
        let builtin = steps.named("builtin");
        let copied = ts
            .app
            .copy_container_to_workspace_at(
                &session,
                TEST_WORKSPACE_ID,
                builtin,
                &request,
                &device,
                now,
            )
            .await
            .expect("copied");
        steps.name("copy", copied.container.id);
        let asked = "GET /w/{own}/courses/{copy}/schedule => 200";
        let view: CourseScheduleView = steps.run(asked).await.ok_json();
        let copied_on = DiaryDate::of_utc_millis(now).expect("a day");
        let started = view.schedule.expect("a schedule").start_date;
        assert_eq!(started, copied_on.to_string(), "day {day}");
        let days: Vec<DiaryDate> = view
            .units
            .iter()
            .map(|unit| unit.scheduled_date.as_deref().expect("a date"))
            .map(|date| date.parse().expect("a day"))
            .collect();
        let off = days.iter().find(|date| !weekdays.includes_date(**date));
        assert_eq!(off, None, "copied on {copied_on}: {days:?}");
        let expected = after.map(|days| copied_on.plus_days(days).expect("a day"));
        assert_eq!(days, expected, "copied on {copied_on}");
    }
    ts.teardown().await;
}
