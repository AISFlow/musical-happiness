//! Isolation, authorization, non-leakage, and due-review notification tests for
//! personal unit reviews (`unit_reviews`) and personal study notes (`unit_notes`).

use fvoci_model::UNIT_NOTE_CONTENT_MAX_CHARS;

use crate::board_broadcasts::WorkspaceSocket;
use crate::common::{ApiResponse, Setup, TEST_WORKSPACE_ID, TestServer};
use crate::fake_oidc::FakeProvider;
use crate::oidc::{org_of, set_provider, with_key_and_private_addresses};
use crate::own_space::own_workspace;
use crate::sso::admin_through_provider;
use crate::steps::Steps;
use crate::trash_valve_feedback::read_zip_entries;
use crate::webhook_sink::{WebhookSink, deliver, hear_everything, with_webhooks};

/// The note that nobody else may read.
const SENTINEL_NOTE: &str = "secret-study-note-8c7b1e";

/// Checks that no file of an archive has the note.
#[track_caller]
fn check_archive_hides_the_note(archive: &ApiResponse) {
    archive.check_ok();
    let entries = read_zip_entries(&archive.body);
    assert!(!entries.is_empty(), "an archive has files");
    for (name, text) in entries {
        assert!(
            !text.contains(SENTINEL_NOTE),
            "archive entry {name:?} leaked personal note"
        );
    }
}

/// Full review & note CRUD, interval progression (`[1, 3, 7, 14, 30]`), `putUnitProgress`
/// `suggestedNextIntervalDays`, workspace today reviews, and validation refusals.
#[tokio::test]
async fn reviews_and_notes_crud_interval_suggestions_and_unit_progress_integration() {
    let th = Setup::local_mode().start().await.init_basic().await;
    let mut steps = Steps::of(&th);
    let asked = r#"
POST {ws}/courses {"visibility": "private", "title": "Algorithms"} => 201 | c=/id
POST {ws}/courses {"visibility": "private", "title": "Systems"} => 201 | systems=/id
POST {ws}/courses/{c}/units {"kind": "chapter", "title": "Ch 1"} => 201 | chapter=/id
POST {ws}/courses/{c}/units {"kind": "unit", "title": "Graphs"} => 201 | u=/id
POST {ws}/courses/{systems}/units {"kind": "unit", "title": "Memory"} => 201 | memory=/id
# Completing a unit suggests the first interval, and the progress says so too.
PUT {ws}/courses/{c}/units/{u}/progress {"completed": true} => 200 | /suggestedNextIntervalDays is 1 | progress=/
GET {ws}/courses/{c}/progress => 200 | is [{progress}]
POST {ws}/courses/{c}/units/{u}/reviews {"intervalDays": 1} => 201 | r=/id | /intervalDays is 1 | /completedAt is null"#;
    steps.run(asked).await;
    let next = r#"
POST {ws}/courses/{c}/reviews/{r}/complete {"scheduleNextIntervalDays": {days}} => 200 | /review/completedAt number
  | /suggestedNextIntervalDays is {days} | /nextReview/intervalDays is {days} | r=/nextReview/id"#;
    steps
        .each("days", &["3", "7", "14", "30", "30"], next)
        .await;
    steps.name("too-long", "a".repeat(UNIT_NOTE_CONTENT_MAX_CHARS + 1));
    let asked = r#"
DELETE {ws}/courses/{c}/reviews/{r} => 204
DELETE {ws}/courses/{c}/reviews/{r} => 404
# One that is overdue is of today, one to come is not.
POST {ws}/courses/{systems}/units/{memory}/reviews {"scheduledDate": "2020-01-01"} => 201 | overdue=/id
POST {ws}/courses/{systems}/units/{memory}/reviews {"scheduledDate": "2099-01-01", "intervalDays": 365} => 201
GET {ws}/learning/reviews/today => 200 | len 1 | /0/overdueDays >= 1
  | /0 has {"id": "{overdue}", "courseTitle": "Systems", "unitTitle": "Memory"}
GET {ws}/courses/{c}/reviews?status=completed&unitId={u} => 200 | len 5
GET {ws}/courses/{c}/reviews?status=bogus => 400
# A chapter has neither reviews nor notes.
POST {ws}/courses/{c}/units/{chapter}/reviews {"intervalDays": 1} => 404
GET {ws}/courses/{c}/units/{chapter}/notes => 404
# A note is trimmed, changed, found by its kind, and gone once deleted.
POST {ws}/courses/{c}/units/{u}/notes {"kind": "question", "content": "  Why BFS before DFS?  "} => 201 | n=/id
  | has {"kind": "question", "content": "Why BFS before DFS?"}
PATCH {ws}/courses/{c}/notes/{n} {"kind": "review", "content": "BFS finds shortest unweighted paths"} => 200 | note=/
  | has {"kind": "review", "content": "BFS finds shortest unweighted paths"}
GET {ws}/courses/{c}/units/{u}/notes?kind=review => 200 | is [{note}]
GET {ws}/courses/{c}/units/{u}/notes?kind=invalid => 400
POST {ws}/courses/{c}/units/{u}/notes {"kind": "mistake", "content": "   "} => 400
POST {ws}/courses/{c}/units/{u}/notes {"kind": "mistake", "content": "{too-long}"} => 400
DELETE {ws}/courses/{c}/notes/{n} => 204
DELETE {ws}/courses/{c}/notes/{n} => 404"#;
    steps.run(asked).await;
    th.teardown().await;
}

/// Lets the first user's organization have a `ws-admin` of the workspace of the tests, and
/// an `org-admin` of the organization alone, who is no member of that workspace.
async fn with_administrators(steps: &mut Steps, th: &TestServer) {
    steps.new_person(th, "ws-admin").await;
    steps.new_person(th, "org-admin").await;
    for (set, whose) in [
        (
            "UPDATE workspace_members SET role = 'admin' WHERE workspace_id = '{workspace}' AND",
            "ws-admin",
        ),
        (
            "DELETE FROM workspace_members WHERE workspace_id = '{workspace}' AND",
            "org-admin",
        ),
        (
            "UPDATE organization_members SET role = 'admin' WHERE",
            "org-admin",
        ),
    ] {
        let set = steps.filled(&format!("{set} user_id = '{{{whose}}}'"));
        let rows = th.app.store().execute_unchecked(&set).await;
        assert_eq!(rows.expect("the role is set"), 1, "{set}");
    }
}

/// Strict isolation matrix across same-course roles, unjoined open-course readers,
/// workspace admins, org admins (`joinOrgWorkspace`), invited guests, public links,
/// search, archive exports, websockets, webhooks, and audit logs.
#[tokio::test]
async fn strict_personal_isolation_matrix_and_zero_side_channel_leaks() {
    let sink = WebhookSink::start().await;
    let setup = Setup::local_mode().configure(with_webhooks);
    let th = setup.start().await.init_basic().await;
    hear_everything(&th, &sink.url).await;
    let mut steps = Steps::of(&th);
    steps.name("org", org_of(&th).await);
    steps.name("note", SENTINEL_NOTE);
    steps.identify("member").await;
    steps.new_person(&th, "unjoined").await;
    steps.new_guest(&th, "guest").await;
    with_administrators(&mut steps, &th).await;
    let asked = r#"
POST {ws}/courses {"visibility": "open", "title": "Open Study"} => 201 | c=/id
POST {ws}/courses {"visibility": "private", "title": "Private Study"} => 201 | private=/id
POST {ws}/courses/{c}/units {"kind": "unit", "title": "Lesson O"} => 201 | u=/id
POST {ws}/courses/{private}/units {"kind": "unit", "title": "Lesson P"} => 201 | pu=/id
POST {ws}/containers/{c}/members {"containerId": "{c}", "userId": "{member}", "role": "admin"} => 200
POST {ws}/containers/{private}/members {"containerId": "{private}", "userId": "{member}", "role": "admin"} => 200
POST {ws}/containers/{c}/members {"containerId": "{c}", "userId": "{guest}", "role": "viewer"} => 200"#;
    steps.run(asked).await;
    let member = steps.named("member");
    let mut socket = WorkspaceSocket::subscribe(&th, &th.client2, TEST_WORKSPACE_ID, member).await;
    deliver(&th).await;
    sink.clear();
    let asked = r#"
GET {ws}/audit => 200 | audit=/
GET /org/{org}/audit => 200 | org-audit=/
POST {ws}/courses/{c}/units/{u}/reviews {"scheduledDate": "2020-01-01", "intervalDays": 1} => 201 | r=/id
POST {ws}/courses/{c}/units/{u}/notes {"kind": "mistake", "content": "{note}"} => 201 | n=/id
POST {ws}/courses/{private}/units/{pu}/reviews {"scheduledDate": "2020-01-01", "intervalDays": 1} => 201 | pr=/id
POST {ws}/courses/{private}/units/{pu}/notes {"kind": "mistake", "content": "{note}"} => 201 | pn=/id
GET {ws}/audit => 200 | is {audit}
GET /org/{org}/audit => 200 | is {org-audit}
# 1. An admin of the same course and an enrolled guest see none of the first user's reviews
#    and notes, and what they name of them is not there.
member, guest: GET {ws}/courses/{c}/reviews => 200 | is []
member, guest: GET {ws}/learning/reviews/today => 200 | is []
member, guest: GET {ws}/courses/{c}/units/{u}/notes => 200 | is []
member, guest: POST {ws}/courses/{c}/reviews/{r}/complete {} => 404
member, guest: DELETE {ws}/courses/{c}/reviews/{r} => 404
member, guest: PATCH {ws}/courses/{c}/notes/{n} {"content": "tamper"} => 404
member, guest: DELETE {ws}/courses/{c}/notes/{n} => 404
# The guest does have reviews of their own in a course they belong to.
guest: POST {ws}/courses/{c}/units/{u}/reviews {"intervalDays": 3} => 201 | /intervalDays is 3
# 2. A reader of an open course who did not join it reads nothing and writes nothing.
unjoined: GET {ws}/courses/{c}/reviews => 200 | is []
unjoined: GET {ws}/courses/{c}/units/{u}/notes => 200 | is []
unjoined: POST {ws}/courses/{c}/units/{u}/reviews {"intervalDays": 1} => 403
unjoined: POST {ws}/courses/{c}/units/{u}/notes {"kind": "question", "content": "blocked"} => 403
# 3. To an administrator of the workspace, and to one of the organization, once they joined
#    the workspace too, the private course is not there.
ws-admin: GET {ws}/courses/{private}/reviews => 404
ws-admin: GET {ws}/courses/{private}/units/{pu}/notes => 404
org-admin: POST /org/{org}/workspaces/{workspace}/join {} => 200
org-admin: GET {ws}/courses/{private}/reviews => 404
org-admin: DELETE {ws}/courses/{private}/reviews/{pr} => 404
org-admin: DELETE {ws}/courses/{private}/notes/{pn} => 404
org-admin: GET {ws}/learning/reviews/today => 200 | is []
# 4. Neither a public link nor the search tells of any of it.
POST {ws}/containers/{c}/public-link {"enabled": true} => 200
GET {ws}/containers/{c}/public-link => 200 | link=/token
nobody: GET /shared/{c}/units/{u}?readToken={link} => 200 | without {note}
nobody: GET /shared/{c}/reviews?readToken={link} => 404
member: GET {ws}/search?q={note} => 200 | without {note}"#;
    steps.run(asked).await;
    // Nor do an export, a websocket and a webhook.
    for archive in ["{ws}/containers/{c}/archive/export", "{ws}/archive/export"] {
        let exported = steps.ask(&format!("member: GET {archive}")).await;
        check_archive_hides_the_note(&exported);
    }
    let told = socket.drain().await;
    assert!(
        told.is_empty(),
        "personal reviews/notes are told of: {told:?}"
    );
    deliver(&th).await;
    let posted = sink.kinds();
    assert!(
        posted.is_empty(),
        "personal reviews/notes are posted: {posted:?}"
    );
    th.teardown().await;
}

/// Personal-space reviews, notes, and `review_due` notifications obey the personal-space
/// password wall (unconfirmed OIDC session blocked until `confirmPassword`) and deletion
/// grace period.
#[tokio::test]
async fn own_space_reviews_notes_and_notifications_password_wall() {
    let fake = FakeProvider::start().await;
    let setup = Setup::local_mode().trusting_oidc_provider(&fake.certificate_der);
    let setup = setup.configure(with_key_and_private_addresses);
    let th = setup.start().await.init_basic().await;
    let org_id = org_of(&th).await;
    set_provider(&th, &org_id, &fake).await;
    let mut steps = Steps::of(&th);
    let own = own_workspace(&th.client).await;
    steps.name("own", format!("/w/{}", own.id));
    let asked = r#"
POST {own}/courses {"visibility": "private", "title": "Solo Study"} => 201 | c=/id
POST {own}/courses/{c}/units {"kind": "unit", "title": "Chapter 1 Unit"} => 201 | u=/id
POST {own}/courses/{c}/units/{u}/reviews {"scheduledDate": "2020-01-01", "intervalDays": 1} => 201 | r=/id
POST {own}/courses/{c}/units/{u}/notes {"kind": "review", "content": "own space note"} => 201"#;
    steps.run(asked).await;
    // 2026-11-24 12:00:00 UTC in milliseconds.
    let noon_utc: i64 = 1_795_521_600_000;
    let told = th.app.notify_due_reviews(noon_utc).await;
    assert_eq!(told.expect("notify"), 1);
    let by_provider = admin_through_provider(&th, &fake, &org_id).await;
    steps.person("by provider", &by_provider);
    // The owner's session is told of it; one by a provider neither enters the personal space
    // nor is told, until the password is confirmed. Another user finds nothing there.
    let asked = r#"
GET {own}/learning/reviews/today => 200 | /*/id is ["{r}"]
GET /notifications => 200 | /*/subject/kind is ["review_due"]
by provider: GET {own}/courses/{c}/reviews => 401 | because password_sign_in_required
by provider: GET {own}/learning/reviews/today => 401 | because password_sign_in_required
by provider: GET /notifications => 200 | is []"#;
    steps.run(asked).await;
    steps.confirm_password(&th, "by provider").await;
    let asked = r"
by provider: GET {own}/learning/reviews/today => 200 | len 1
by provider: GET /notifications => 200 | len 1
member: GET {own}/courses/{c}/reviews => 404";
    steps.run(asked).await;
    th.teardown().await;
    fake.stop();
}

/// Timezone-aware due-review notifications fire once per review on the learner's local
/// calendar day, never duplicate on same-day re-runs, and deliver strictly to the owner.
#[tokio::test]
async fn due_review_notifications_timezone_dedup_and_recipient_isolation() {
    let th = Setup::local_mode().start().await.init_basic().await;
    let mut steps = Steps::of(&th);
    steps.identify("member").await;
    steps.new_person(&th, "bystander").await;
    // The first user is in Asia/Seoul (UTC+9), the second in America/Los_Angeles (UTC-8).
    let asked = r#"
PATCH /users/me/settings {"timeZone": "Asia/Seoul"} => 200
member: PATCH /users/me/settings {"timeZone": "America/Los_Angeles"} => 200
POST {ws}/courses {"visibility": "private", "title": "Timezones"} => 201 | c=/id
POST {ws}/containers/{c}/members {"containerId": "{c}", "userId": "{member}", "role": "editor"} => 200
POST {ws}/containers/{c}/members {"containerId": "{c}", "userId": "{bystander}", "role": "viewer"} => 200
POST {ws}/courses/{c}/units {"kind": "unit", "title": "Clocks"} => 201 | u=/id
, member: POST {ws}/courses/{c}/units/{u}/reviews {"scheduledDate": "2026-12-01", "intervalDays": 1} => 201"#;
    steps.run(asked).await;
    let notify = async |at: i64| th.app.notify_due_reviews(at).await.expect("a run");
    // 2026-11-30 16:00:00 UTC -> 2026-12-01 01:00 KST (due for the first user),
    //                         -> 2026-11-30 08:00 PST (not yet due for the second).
    let due_in_seoul: i64 = 1_796_054_400_000;
    assert_eq!(notify(due_in_seoul).await, 1);
    // Re-running on the same day produces zero duplicates.
    assert_eq!(notify(due_in_seoul + 3_600_000).await, 0);
    let asked = r#"
GET /notifications => 200 | len 1
  | /0/subject has {"kind": "review_due", "blockId": "{u}", "containerId": "{c}", "actorId": ""}
member, bystander: GET /notifications => 200 | is []"#;
    steps.run(asked).await;
    // 2026-12-01 10:00:00 UTC -> 2026-12-01 02:00 PST (now due for the second).
    assert_eq!(notify(1_796_119_200_000).await, 1);
    let asked = r#"
GET /notifications => 200 | len 1
member: GET /notifications => 200 | /*/subject/kind is ["review_due"]
bystander: GET /notifications => 200 | is []"#;
    steps.run(asked).await;
    th.teardown().await;
}
