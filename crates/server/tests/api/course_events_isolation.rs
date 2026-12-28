//! Isolation, authorization, notification, and non-leakage matrix for course meetings,
//! attendance records, exams, and strictly personal exam scores.

use std::io::Read as _;

use fvoci_model::WorkspaceRole;
use fvoci_server::config::Configuration;
use serde_json::Value;

use crate::admin::socket::{socket_path, socket_request};
use crate::board_broadcasts::WorkspaceSocket;
use crate::common::{
    PASSWORD, ROOT_WS, Setup, TEST_WORKSPACE_ID, TEST_WS, TestServer, USER2_USERNAME,
};
use crate::notifications::unread;
use crate::oidc::org_of;
use crate::own_space::own_workspace;
use crate::steps::Steps;
use crate::webhook_sink::{WebhookSink, deliver, hear_everything, with_webhooks};

const SECRET_SCORE_NOTE: &str = "어려웠다-secret-exam-note-9f4e";

fn open_to_all(cfg: &mut Configuration) {
    cfg.allow_public_links = true;
    "open".clone_into(&mut cfg.org_creation);
}

/// Has `editor` make a course in the workspace `ws`, `C`, whose identifier is `c`, and
/// put the people named in `viewers` on it.
async fn a_course(steps: &mut Steps, editor: &str, visibility: &str, viewers: &str) {
    steps.name("visibility", visibility);
    let by = if editor.is_empty() {
        String::new()
    } else {
        format!("{editor}: ")
    };
    let course =
        r#"POST {ws}/courses {"visibility": "{visibility}", "title": "A course"} => 201 | c=/id"#;
    steps.run(&format!("{by}{course}")).await;
    steps.name("C", steps.filled("{ws}/courses/{c}"));
    for viewer in viewers.split(", ") {
        steps.name("viewer", steps.named(viewer).to_owned());
        let member = r#"POST {ws}/containers/{c}/members {"containerId": "{c}", "userId": "{viewer}", "role": "viewer"} => 200"#;
        steps.run(&format!("{by}{member}")).await;
    }
}

/// The body of an exam that is out of 100.
const EXAM: &str = r#"{"title": "Midterm", "examDate": "2026-12-10", "maxScore": 100.0, "description": "Shared exam details"}"#;
const MEETING: &str = r#"{"title": "Weekly Sync", "startsAt": {starts}, "location": "https://meet.example/course", "notes": "Shared agenda"}"#;

/// What the steps name of a server: the secret note of a score, an exam and a meeting.
fn steps_of(ts: &TestServer) -> Steps {
    let mut steps = Steps::of(ts);
    steps.name("note", SECRET_SCORE_NOTE);
    steps.name("exam", EXAM);
    steps.name("starts", "1800000000000");
    steps.name("meeting", steps.filled(MEETING));
    steps
}

async fn join(ts: &TestServer, steps: &Steps, who: &str, role: WorkspaceRole) {
    let (workspace, user) = (steps.named("workspace"), steps.named(who));
    let added = ts
        .app
        .store()
        .add_workspace_member(workspace, user, role)
        .await;
    added.expect("a member of the workspace");
}

/// Core score-isolation matrix across course admins, workspace admins, org admins
/// (`joinOrgWorkspace`), other-org admins, guests, unjoined readers, removed members,
/// own spaces, and public links (`/shared/{id}/...`).
///
/// Alice, a viewer, has a score with a note, Bob manages the course, and the exam is `X`.
#[tokio::test]
async fn exam_scores_never_leak_across_roles_admins_orgs_guests_or_public_links() {
    let setup = Setup::native().configure(open_to_all);
    let ts = setup.start().await.init_basic().await;
    let mut steps = steps_of(&ts);
    steps.name("org", org_of(&ts).await);
    steps
        .run(r#"POST /org/{org}/workspaces {"name": "WS2"} => 201 | workspace=/id"#)
        .await;
    steps.name("ws", steps.filled("/w/{workspace}"));
    for who in ["alice", "bob", "ws-admin", "guest", "unjoined", "removed"] {
        steps.new_person(&ts, who).await;
        let role = match who {
            "ws-admin" => WorkspaceRole::Admin,
            "guest" => WorkspaceRole::Guest,
            _ => WorkspaceRole::Member,
        };
        join(&ts, &steps, who, role).await;
    }
    a_course(&mut steps, "bob", "open", "alice, guest, removed").await;
    steps.run("bob: POST {C}/exams {exam} => 201 | e=/id").await;
    steps.name("X", steps.filled("{C}/exams/{e}"));
    // With only 1 scorer (Alice = 95), course manager Bob sees exact `scoreCount = 1`,
    // non-manager enrolled viewers see bucketed `scoreCount = 0`, and nobody sees an average.
    let asked = r#"
alice: PUT {X}/my-score {"score": 100.1, "note": "too high"} => 400
unjoined: PUT {X}/my-score {"score": 50.0} => 403
alice: PUT {X}/my-score {"score": 95.0, "note": "{note}"} => 200 | has {"score": 95.0, "note": "{note}"}
bob: GET {C}/exams => 200 | without {note} | /0/scoreCount is 1
  | /0/myScore is null | /0/averageScore is null
guest, ws-admin, unjoined: GET {C}/exams => 200 | without {note} | /0/scoreCount is 0
  | /0/myScore is null | /0/averageScore is null"#;
    steps.run(asked).await;
    check_what_is_published(&ts, &mut steps).await;
    // Org admin joins WS2 via `joinOrgWorkspace`: STILL sees no private score or note.
    let asked = r"
POST /org/{org}/workspaces/{workspace}/join {} => 200
GET {C}/exams => 200 | without {note} | len 1 | /0/myScore is null
POST /org/{org}/workspaces/{workspace}/leave {} => 200";
    steps.run(asked).await;
    check_removed_public_other_org_and_own_space(&ts, &mut steps).await;
    ts.teardown().await;
}

/// An average is seen by nobody (not even course admin Bob) before it is published, which
/// takes five scores; it is frozen as published until three more came.
async fn check_what_is_published(ts: &TestServer, steps: &mut Steps) {
    steps.name(
        "hidden",
        r#"{"averageScore": null, "resultsPublishedAt": null, "publishedScoreBucket": null}"#,
    );
    // Non-managers are refused 403; course admin Bob with < 5 scorers gets 409 Conflict.
    let asked = r#"
guest: PUT {X}/my-score {"score": 85.0, "note": "guest private"} => 200
bob: PUT {X}/my-score {"score": 90.0, "note": "bob private"} => 200
alice, guest: GET {C}/exams => 200 | /0/scoreCount is 0 | /0 has {hidden}
bob: GET {C}/exams => 200 | /0/scoreCount is 3 | /0 has {hidden}
alice, unjoined: POST {X}/results-publication {} => 403
bob: POST {X}/results-publication {} => 409"#;
    steps.run(asked).await;
    for who in ["dave", "erin", "frank"] {
        steps.new_person(ts, who).await;
        join(ts, steps, who, WorkspaceRole::Member).await;
        steps.name("more", steps.named(who).to_owned());
        let asked = r#"
bob: POST {ws}/containers/{c}/members {"containerId": "{c}", "userId": "{more}", "role": "viewer"} => 200"#;
        steps.run(asked).await;
    }
    // 5 scorers (95 + 85 + 90 + 81 + 80.3 = 431.3 -> 86.26 -> 86.3, bucket 5). An unjoined
    // reader still sees nothing of it; with the 6th score (Frank's 100.0) learners see the
    // snapshot, never the exact 6. Unpublishing hides the snapshot, and publishing again
    // with 6 scorers (delta 1 < 3) restores the frozen one rather than recomputing.
    let asked = r#"
dave: PUT {X}/my-score {"score": 81.0} => 200
erin: PUT {X}/my-score {"score": 80.3} => 200
bob: POST {X}/results-publication {} => 200 | /resultsPublishedAt not null
  | has {"averageScore": 86.3, "publishedScoreBucket": 5}
unjoined: GET {C}/exams => 200 | /0/scoreCount is 0 | /0 has {hidden}
frank: PUT {X}/my-score {"score": 100.0} => 200
alice: GET {C}/exams => 200 | /0 has {"scoreCount": 5, "averageScore": 86.3}
bob: GET {C}/exams => 200 | /0/scoreCount is 6
bob: POST {X}/results-publication {} => 409
bob: DELETE {X}/results-publication => 200 | has {hidden}
bob: POST {X}/results-publication {} => 200 | has {"averageScore": 86.3, "publishedScoreBucket": 5}
bob: DELETE {X}/results-publication => 200"#;
    steps.run(asked).await;
}

/// A removed member, who has the public link, an administrator of another organization and
/// the peers of an own space find neither exams nor meetings there.
async fn check_removed_public_other_org_and_own_space(ts: &TestServer, steps: &mut Steps) {
    let open = steps.named("c").to_owned();
    steps.name("open", open);
    a_course(steps, "bob", "private", "alice, removed").await;
    steps.name("password", PASSWORD);
    let asked = r#"
bob: POST {C}/exams {exam} => 201 | quiz=/id
alice: PUT {C}/exams/{quiz}/my-score {"score": 95.0, "note": "{note}"} => 200
bob: DELETE {ws}/containers/{c}/members/{removed} => 204
removed: GET {C}/exams => 404
bob: POST {ws}/containers/{open}/public-link {"enabled": true} => 200 | link=/token
nobody: GET /shared/{open}?readToken={link} => 200 | without {note}
nobody: GET /shared/{open}/meetings?readToken={link} => 404
nobody: GET /shared/{open}/exams?readToken={link} => 404
nobody: POST /register {"username": "otherorgadmin", "email": "otherorgadmin@example.com",
  "password": "{password}", "organizationName": "Other Org"} => 201"#;
    steps.run(asked).await;
    steps.person("other", &ts.login("otherorgadmin", PASSWORD).await);
    let own = own_workspace(steps.client("alice")).await.id;
    steps.name("own", own);
    let asked = r#"
other: GET {ws}/courses/{open}/exams => 404
other: GET {ws}/courses/{open}/meetings => 404
alice: POST /w/{own}/courses {"visibility": "private", "title": "Self Study"} => 201 | c=/id
alice: POST /w/{own}/courses/{c}/exams {exam} => 201 | e=/id
alice: PUT /w/{own}/courses/{c}/exams/{e}/my-score {"score": 88.0, "note": "self note"} => 200
bob: GET /w/{own}/courses/{c}/exams => 404"#;
    steps.run(asked).await;
}

/// Personal exam score writes emit ZERO websocket broadcasts, search hits, archive export
/// entries, webhook deliveries, or audit log records.
#[tokio::test]
async fn personal_exam_scores_leave_no_trace_in_ws_search_export_webhooks_or_audit() {
    let sink = WebhookSink::start().await;
    let setup = Setup::native().configure(with_webhooks);
    let ts = setup.start().await.init_basic().await;
    hear_everything(&ts, &sink.url).await;
    let mut steps = steps_of(&ts);
    steps.identify("member").await;
    a_course(&mut steps, "", "private", "member").await;
    steps.run("POST {C}/exams {exam} => 201 | e=/id").await;
    let admin_id = ts.client.me().await.id;
    let mut ws = WorkspaceSocket::subscribe(&ts, &ts.client, TEST_WORKSPACE_ID, &admin_id).await;
    deliver(&ts).await;
    let _ = ws.drain().await;
    sink.clear();
    let audit = ts.client.get(&format!("{TEST_WS}/audit")).await.value();
    let audit = audit.as_array().expect("the audit log");
    steps.name("records", audit.len().to_string());
    let asked = r#"
member: PUT {C}/exams/{e}/my-score {"score": 95.0, "note": "{note}"} => 200
member: DELETE {C}/exams/{e}/my-score => 204
member: PUT {C}/exams/{e}/my-score {"score": 95.0, "note": "{note}"} => 200"#;
    steps.run(asked).await;
    deliver(&ts).await;
    assert_eq!(
        ws.drain().await,
        Vec::<Value>::new(),
        "nothing is broadcast"
    );
    assert!(sink.heard().is_empty(), "no webhook: {:?}", sink.kinds());
    let asked = r"
GET {ws}/search?q={note} => 200 | is []
GET {ws}/audit => 200 | without {note} | len {records}
GET {ws}/containers/{c}/archive/export => 200";
    let export = steps.run(asked).await;
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(&export.body)).expect("an archive");
    for index in 0..zip.len() {
        let mut contents = Vec::new();
        let mut file = zip.by_index(index).expect("an entry");
        file.read_to_end(&mut contents).expect("its contents");
        let contents = String::from_utf8_lossy(&contents);
        assert!(
            !contents.contains(SECRET_SCORE_NOTE),
            "in the archive: {contents}"
        );
    }
    ts.teardown().await;
}

/// Attendance permission matrix: editors+ mark any active member, enrolled viewers/guests
/// mark themselves only, unjoined readers get 403, non-member targets get 404. An unjoined
/// reader of an open course sees no attendance, a member without the time of a record.
#[tokio::test]
async fn meeting_attendance_permission_matrix() {
    let setup = Setup::native().configure(open_to_all);
    let ts = setup.start().await.init_basic().await;
    let mut steps = steps_of(&ts);
    steps.identify("member").await;
    steps.new_person(&ts, "editor").await;
    steps.new_person(&ts, "unjoined").await;
    steps.new_guest(&ts, "guest").await;
    a_course(&mut steps, "", "open", "member, guest").await;
    let asked = r#"
POST {ws}/containers/{c}/members {"containerId": "{c}", "userId": "{editor}", "role": "editor"} => 200
editor: POST {C}/meetings {meeting} => 201 | m=/id
member: POST {C}/meetings {"title": "Nope", "startsAt": 1800000000000} => 403
member: PUT {C}/meetings/{m}/attendance/{member} {"status": "present"} => 200 | /status is "present"
member: PUT {C}/meetings/{m}/attendance/{editor} {"status": "absent"} => 403
guest: PUT {C}/meetings/{m}/attendance/{guest} {"status": "late"} => 200
guest: PUT {C}/meetings/{m}/attendance/{member} {"status": "absent"} => 403
unjoined: GET {C}/meetings => 200 | /0/attendance is []
member: GET {C}/meetings => 200 | /0/attendance/*/updatedAt is [0, 0]
GET {C}/meetings => 200 | /0/attendance len 2 | /0/attendance/0/updatedAt not 0
  | /0/attendance/1/updatedAt not 0
unjoined: PUT {C}/meetings/{m}/attendance/{unjoined} {"status": "present"} => 403
editor: PUT {C}/meetings/{m}/attendance/{member} {"status": "excused"} => 200
editor: PUT {C}/meetings/{m}/attendance/{unjoined} {"status": "present"} => 404"#;
    steps.run(asked).await;
    ts.teardown().await;
}

/// Upcoming-meeting notifications (`App::notify_upcoming_meetings`) deliver once to active
/// course members, render visible subjects in `GET /notifications`, hide subjects if the
/// member is later removed, and never notify unjoined readers or non-member guests.
#[tokio::test]
async fn upcoming_meeting_notifications_deliver_once_and_hide_when_access_ends() {
    let setup = Setup::native().configure(open_to_all);
    let ts = setup.start().await.init_basic().await;
    let mut steps = steps_of(&ts);
    steps.identify("member").await;
    steps.new_person(&ts, "unjoined").await;
    steps.new_guest(&ts, "guest").await;
    a_course(&mut steps, "", "open", "member").await;
    steps
        .run("POST {C}/meetings {meeting} => 201 | m=/id")
        .await;
    // An hour before it: the administrator and the enrolled member, once.
    let now = 1_800_000_000_000 - 3_600_000;
    for told in [2, 0] {
        let notified = ts.app.notify_upcoming_meetings(now).await;
        assert_eq!(notified.expect("notified"), told);
    }
    let asked = r#"
member: GET /notifications => 200 | len 1 | /0/subject has {"kind": "meeting_upcoming",
  "containerKind": "course", "containerId": "{c}", "blockId": "{m}", "title": "Weekly Sync"}"#;
    steps.run(asked).await;
    assert_eq!(unread(steps.client("unjoined")).await, 0);
    assert_eq!(unread(steps.client("guest")).await, 0);
    let asked = r"
DELETE {ws}/containers/{c}/members/{member} => 204
member: GET /notifications => 200 | len 1 | /0/subject is null";
    steps.run(asked).await;
    ts.teardown().await;
}

/// Account erasure via the operator socket keeps `meeting_attendance` as a tombstone
/// while deleting `exam_scores` so the erased learner immediately disappears from exam
/// averages and counts.
#[tokio::test]
async fn account_erasure_keeps_attendance_tombstone_and_removes_exam_score_from_average() {
    let sock = socket_path();
    let ts = Setup::native()
        .admin_socket(&sock)
        .start()
        .await
        .init_basic()
        .await;
    let mut steps = steps_of(&ts);
    steps.name("ws", ROOT_WS);
    steps.identify("member").await;
    steps.new_person(&ts, "peer").await;
    steps.new_person(&ts, "observer").await;
    a_course(&mut steps, "", "private", "member, peer, observer").await;
    let asked = r#"
POST {C}/meetings {meeting} => 201 | m=/id
member: PUT {C}/meetings/{m}/attendance/{member} {"status": "present"} => 200
POST {C}/exams {exam} => 201 | e=/id
PUT {C}/exams/{e}/my-score {"score": 80.0, "note": "admin score"} => 200
member: PUT {C}/exams/{e}/my-score {"score": 100.0, "note": "{note}"} => 200
peer: PUT {C}/exams/{e}/my-score {"score": 90.0, "note": "peer score"} => 200
GET {C}/exams => 200 | /0 has {"scoreCount": 3, "averageScore": null}"#;
    steps.run(asked).await;
    let erase = format!("/api/v1/admin/users/{USER2_USERNAME}/erase");
    socket_request(&sock, "POST", &erase, "")
        .await
        .check_no_content();
    // The observer, a learner, sees a bucketed 0 for the two scorers that are left.
    let asked = r#"
GET {C}/meetings => 200 | /0/attendance len 1
  | /0/attendance/0 has {"userId": "{member}", "status": "present"}
GET {C}/exams => 200 | /0 has {"scoreCount": 2, "averageScore": null}
observer: GET {C}/exams => 200 | /0 has {"scoreCount": 0, "averageScore": null}"#;
    steps.run(asked).await;
    let scores = ts.app.store().system().count_rows("exam_scores").await;
    assert_eq!(
        scores.expect("count"),
        2,
        "the erased user's score row is removed"
    );
    ts.teardown().await;
}
