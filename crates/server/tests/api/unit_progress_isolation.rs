//! Isolation, authorization, and non-leakage matrix for personal unit progress and
//! course progress summaries across personal spaces, shared workspaces, roles, guests,
//! administrators, SSO/password-confirmation walls, deletion grace periods, erasures,
//! public links, websockets, search, archive exports, webhooks, and audit logs.

use std::io::Read as _;

use fvoci_model::{UNIT_PROGRESS_POSITION_MAX_CHARS, WorkspaceRole};

use crate::admin::socket::{socket_path, socket_request};
use crate::board_broadcasts::WorkspaceSocket;
use crate::common::{PASSWORD, Setup, TEST_WORKSPACE_ID, TestServer};
use crate::fake_oidc::FakeProvider;
use crate::oidc::{org_of, set_provider, with_key_and_private_addresses};
use crate::own_space::own_workspace;
use crate::sso::admin_through_provider;
use crate::steps::Steps;
use crate::webhook_sink::{WebhookSink, deliver, hear_everything, with_webhooks};

/// The last position of the progress that nobody else may learn of.
const SECRET: &str = "secret-anchor-9f4e2a";

/// The first user, `me`, with the path `own` of their own space, `org`, the second user,
/// `member`, and names for what the steps say often: `{done}` is the body of progress with
/// the secret position.
async fn the_people(th: &TestServer) -> Steps {
    let mut steps = Steps::of(th);
    steps.identify("member").await;
    steps.name("me", th.client.me().await.id);
    steps.name("org", org_of(th).await);
    for (name, client) in [("own", &th.client), ("members-own", &th.client2)] {
        steps.name(name, format!("/w/{}", own_workspace(client).await.id));
    }
    steps.name("secret", SECRET);
    let done = format!(r#"{{"completed": true, "lastPosition": "{SECRET}"}}"#);
    steps.name("done", done);
    steps
}

/// The summary of a course tells of nobody more than how many units they completed.
const COUNTS_ALONE: &str = "GET {c}/progress/summary => 200 | without unitId | without completedAt \
     | without plannedDate | without lastPosition | without updatedAt | without {secret} | without {u}";

/// The three routes of progress as if the course, by the path `c`, were not there for `who`.
async fn not_there(steps: &mut Steps, who: &str) {
    let asked = if who.is_empty() {
        String::new()
    } else {
        format!("{who}: ")
    };
    for step in [
        "GET {c}/progress => 404",
        r#"PUT {c}/units/{u}/progress {"completed": true} => 404"#,
        "GET {c}/progress/summary => 404",
    ] {
        steps.run(&format!("{asked}{step}")).await;
    }
}

/// Personal-space course progress is reachable only by the space owner with a confirmed
/// password session, and blocked for other users, org/workspace admins, unconfirmed OIDC
/// sessions, and accounts waiting to be deleted.
#[tokio::test]
async fn own_space_progress_isolation_sso_password_and_deletion_grace() {
    let fake = FakeProvider::start().await;
    let setup = Setup::local_mode().trusting_oidc_provider(&fake.certificate_der);
    let setup = setup.configure(|config| {
        with_key_and_private_addresses(config);
        "open".clone_into(&mut config.org_creation);
    });
    let th = setup.start().await.init_basic().await;
    let mut steps = the_people(&th).await;
    let org = steps.named("org").to_owned();
    set_provider(&th, &org, &fake).await;
    let asked = r#"
POST {own}/courses {"visibility": "private", "title": "Solo Rust"} => 201 | course=/id
POST {own}/courses/{course}/units {"kind": "chapter", "title": "Part 1"} => 201 | chapter=/id
POST {own}/courses/{course}/units {"kind": "unit", "title": "Lesson 1"} => 201 | u=/id
PUT {own}/courses/{course}/units/{u}/progress {done} => 200 | has {"unitId": "{u}", "lastPosition": "{secret}"}
  | /completedAt number | saved=/
PUT {own}/courses/{course}/units/{chapter}/progress {"completed": true} => 404
GET {own}/courses/{course}/progress => 200 | is [{saved}]
GET {own}/courses/{course}/progress/summary => 200
  | is {"totalUnits": 1, "members": [{"userId": "{me}", "completedUnits": 1}]}
PUT /org/{org}/members/{member}/role {"role": "admin"} => 204
nobody: POST /register {"organizationName": "Other Org", "username": "otherorgadmin",
  "email": "otherorgadmin@example.com", "password": "{password}"} => 201"#;
    steps.run(asked).await;
    // Another administrator of the organization, there and by the shared workspace, and the
    // administrator of another organization.
    steps.person("outsider", &th.login("otherorgadmin", PASSWORD).await);
    for (who, space) in [("member", "own"), ("member", "root"), ("outsider", "own")] {
        steps.name(
            "c",
            steps.filled(&format!("{{{space}}}/courses/{{course}}")),
        );
        not_there(&mut steps, who).await;
    }

    // The owner's own session by a provider, until it is confirmed by their password.
    let by_provider = admin_through_provider(&th, &fake, &org).await;
    steps.person("by provider", &by_provider);
    let asked = r#"
by provider: GET {c}/progress => 401 | because password_sign_in_required
by provider: PUT {c}/units/{u}/progress {"completed": true} => 401 | because password_sign_in_required
by provider: GET {c}/progress/summary => 401 | because password_sign_in_required"#;
    steps.run(asked).await;
    steps.confirm_password(&th, "by provider").await;
    // And an account that waits to be deleted, in its own space.
    let asked = r#"
by provider: GET {c}/progress => 200
by provider: GET {c}/progress/summary => 200
member: POST {members-own}/courses {"visibility": "private", "title": "Grace Course"} => 201 | grace=/id
member: POST {members-own}/courses/{grace}/units {"kind": "unit", "title": "U1"} => 201 | u=/id
PUT /org/{org}/members/{member}/role {"role": "member"} => 204
member: POST /users/me/deletion {"username": "user2", "password": "{password}"} => 200"#;
    steps.run(asked).await;
    steps.person("member", &th.login("user2", PASSWORD).await);
    let asked = r#"
member: GET {members-own}/courses/{grace}/progress => 401 | because account_deletion_pending
member: PUT {members-own}/courses/{grace}/units/{u}/progress {"completed": true} => 401
  | because account_deletion_pending
member: GET {members-own}/courses/{grace}/progress/summary => 401 | because account_deletion_pending"#;
    steps.run(asked).await;
    th.teardown().await;
}

/// Shared-workspace course progress isolation across viewer/editor/admin, unjoined open
/// readers, managing-only workspace admins, org admins (including after `joinOrgWorkspace`),
/// guests, removed members, public links, WS, search, export, webhooks, and audit logs.
#[tokio::test]
async fn shared_course_progress_isolation_and_zero_side_channel_leakage() {
    let sink = WebhookSink::start().await;
    let setup = Setup::local_mode().configure(with_webhooks);
    let th = setup.start().await.init_basic().await;
    hear_everything(&th, &sink.url).await;
    let mut steps = the_people(&th).await;
    let asked = r#"
POST {ws}/courses {"visibility": "private", "title": "Private Course"} => 201 | course=/id
POST {ws}/courses/{course}/units {"kind": "chapter", "title": "Chapter 1"} => 201 | chapter=/id
POST {ws}/courses/{course}/units {"kind": "unit", "title": "Unit 1"} => 201 | u=/id
POST {ws}/courses/{course}/units {"kind": "unit", "title": "Unit 2"} => 201 | u2=/id
POST {ws}/courses/{course}/units {"kind": "unit", "title": "Trashed"} => 201 | trashed=/id
DELETE {ws}/courses/{course}/units/{trashed} => 204"#;
    steps.run(asked).await;
    crate::rooms::give(&th, steps.named("course"), steps.named("member"), "viewer").await;
    steps.name("c", steps.filled("{ws}/courses/{course}"));
    let position = "x".repeat(UNIT_PROGRESS_POSITION_MAX_CHARS + 1);
    steps.name("too-long", position);

    let mut socket = WorkspaceSocket::subscribe(&th, &th.client2, TEST_WORKSPACE_ID, "").await;
    deliver(&th).await;
    sink.clear();
    // The position is trimmed, and kept where a write leaves it out; what is completed stays
    // completed when it was.
    let asked = r#"
GET {ws}/audit => 200 | audit=/
GET /org/{org}/audit => 200 | org-audit=/
PUT {c}/units/{u}/progress {"completed": true, "lastPosition": "  {secret}  "} => 200
  | /lastPosition is "{secret}" | completed=/completedAt"#;
    steps.run(asked).await;
    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    let asked = r#"
PUT {c}/units/{u}/progress {"completed": true} => 200 | has {"completedAt": {completed}, "lastPosition": "{secret}"}
PUT {c}/units/{u}/progress {"lastPosition": "{too-long}"} => 400 | at /lastPosition
PUT {c}/units/{u}/progress {"lastPosition": "line1\nline2"} => 400 | at /lastPosition
PUT {c}/units/{chapter}/progress {"completed": true} => 404
PUT {c}/units/{trashed}/progress {"completed": true} => 404"#;
    steps.run(asked).await;

    // None of it is told over a websocket, by a webhook, in an audit log, in the search or
    // in an export.
    let told = socket.drain().await;
    assert!(told.is_empty(), "progress is told of: {told:?}");
    deliver(&th).await;
    let posted = sink.kinds();
    assert!(posted.is_empty(), "progress is posted: {posted:?}");
    let asked = r"
GET {ws}/audit => 200 | is {audit}
GET /org/{org}/audit => 200 | is {org-audit}
member: GET {ws}/search?q={secret} => 200 | is []";
    steps.run(asked).await;
    let exported = steps
        .ask("GET {ws}/containers/{course}/archive/export")
        .await;
    exported.check_ok();
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(&exported.body)).expect("zip");
    assert!(!archive.is_empty());
    for at in 0..archive.len() {
        let mut content = Vec::new();
        let mut entry = archive.by_index(at).expect("entry");
        entry.read_to_end(&mut content).expect("read entry");
        let text = String::from_utf8_lossy(&content);
        assert!(!text.contains(SECRET), "export leaked position");
        assert!(!text.contains("unit_progress"), "export leaked table");
    }

    // A viewer sees the count of each member over the live units, records their own progress,
    // and changes nobody else's. A public link tells of none of it.
    steps
        .run(&format!("member: {COUNTS_ALONE} | without {{u2}}"))
        .await;
    let asked = r#"
member: GET {c}/progress => 200 | is []
member: GET {c}/progress/summary => 200 | is {"totalUnits": 2, "members": [
  {"userId": "{me}", "completedUnits": 1}, {"userId": "{member}", "completedUnits": 0}]}
member: PUT {c}/units/{u2}/progress {"completed": true, "lastPosition": "b-pos"} => 200 | /unitId is "{u2}"
GET {c}/progress => 200 | len 1 | /0 has {"unitId": "{u}", "completedAt": {completed}, "lastPosition": "{secret}"}
POST {ws}/containers/{course}/public-link {"enabled": true} => 200
GET {ws}/containers/{course}/public-link => 200 | link=/token
nobody: GET /shared/{course}/progress?readToken={link} => 404
nobody: GET /shared/{course}/progress/summary?readToken={link} => 404
nobody: GET /shared/{course}?readToken={link} => 200
  | without {secret} | without completedUnits | without completedAt
nobody: GET /shared/{course}/units?readToken={link} => 200
  | without {secret} | without completedUnits | without completedAt
nobody: GET /shared/{course}/units/{u}?readToken={link} => 200
  | without {secret} | without completedUnits | without completedAt"#;
    steps.run(asked).await;
    check_open_course_isolation(&mut steps).await;
    check_org_admin_joining_isolation(&mut steps, &th).await;
    check_guest_and_removed_member_isolation(&mut steps, &th).await;
    th.teardown().await;
}

/// A course of the workspace `space` with a unit, `u`, that is made by `who` who completed
/// it: `c` is its path and `course` its identifier.
async fn a_course(steps: &mut Steps, who: &str, space: &str, visibility: &str) {
    steps.name("space", steps.filled(&format!("{{{space}}}")));
    steps.name("visibility", visibility);
    let who = if who.is_empty() {
        String::new()
    } else {
        format!("{who}: ")
    };
    let made = r#"POST {space}/courses {"visibility": "{visibility}", "title": "Course"} => 201 | course=/id"#;
    steps.run(&format!("{who}{made}")).await;
    steps.name("c", steps.filled("{space}/courses/{course}"));
    let unit = r#"POST {c}/units {"kind": "unit", "title": "U"} => 201 | u=/id"#;
    steps.run(&format!("{who}{unit}")).await;
    steps
        .run(&format!(
            "{who}PUT {{c}}/units/{{u}}/progress {{done}} => 200"
        ))
        .await;
}

/// Open course: unjoined worker gets 200 [] on GET, 403 on PUT, 200 on a summary without
/// members; after joining can record own progress.
async fn check_open_course_isolation(steps: &mut Steps) {
    a_course(steps, "", "ws", "open").await;
    steps
        .run(&format!("member: {COUNTS_ALONE} | /members is []"))
        .await;
    let asked = r#"
member: GET {c}/progress => 200 | is []
member: PUT {c}/units/{u}/progress {"completed": true} => 403
member: POST {ws}/containers/{course}/join {} => 200
member: PUT {c}/units/{u}/progress {"completed": true} => 200"#;
    steps.run(asked).await;
}

/// Separate workspace Lab owned by user2; org admin user1 joins via `joinOrgWorkspace`: a
/// private course is not there for them, before and after; of an open one they see the
/// summary, for they manage its roles, and nobody's progress.
async fn check_org_admin_joining_isolation(steps: &mut Steps, th: &TestServer) {
    steps
        .run(r#"POST /org/{org}/workspaces {"name": "Lab"} => 201 | lab-id=/id"#)
        .await;
    steps.name("lab", steps.filled("/w/{lab-id}"));
    let org = th.app.store().for_org(steps.named("org")).expect("org");
    let (lab, member) = (steps.named("lab-id"), steps.named("member"));
    let added = org
        .add_workspace_member(lab, member, WorkspaceRole::Admin)
        .await;
    added.expect("user2 in lab");
    a_course(steps, "member", "lab", "private").await;
    not_there(steps, "").await;
    steps
        .run("POST /org/{org}/workspaces/{lab-id}/join {} => 200")
        .await;
    not_there(steps, "").await;
    a_course(steps, "member", "lab", "open").await;
    let counted = r#" | /members some {"completedUnits": 1}"#;
    steps.run(&format!("{COUNTS_ALONE}{counted}")).await;
    let asked = r#"
GET {c}/progress => 200 | is []
PUT {c}/units/{u}/progress {"completed": true} => 403"#;
    steps.run(asked).await;
}

/// A guest sees nothing of an open course they are not invited to; of the one they are, no
/// host's progress, and they record their own. Once removed they are out of the summary.
async fn check_guest_and_removed_member_isolation(steps: &mut Steps, th: &TestServer) {
    let guest = crate::guests::guest_of_the_workspace(th).await;
    assert_eq!(
        guest,
        steps.named("member"),
        "guest helper must reuse user2"
    );
    a_course(steps, "", "ws", "open").await;
    not_there(steps, "member").await;
    a_course(steps, "", "ws", "private").await;
    crate::references::let_read(&th.client, steps.named("course"), &guest).await;
    steps.run(&format!("member: {COUNTS_ALONE}")).await;
    let asked = r#"
member: GET {c}/progress => 200 | is []
member: PUT {c}/units/{u}/progress {"completed": true} => 200
DELETE {ws}/containers/{course}/members/{member} => 204
GET {c}/progress/summary => 200 | /members is [{"userId": "{me}", "completedUnits": 1}]"#;
    steps.run(asked).await;
    not_there(steps, "member").await;
}

/// How many rows of progress `member` has, `of` a course or all.
async fn rows_of_the_member(steps: &Steps, th: &TestServer, of: &str) -> usize {
    let rows =
        format!("SELECT CAST(unit_id AS TEXT) FROM unit_progress WHERE user_id = '{{member}}'{of}");
    let store = th.app.store().system();
    let rows = store.texts_unchecked(&steps.filled(&rows)).await;
    rows.expect("query").len()
}

/// Account deletion grace period hides the member from summary, `leaveOrganization` deletes
/// organization progress while keeping personal-space progress, and full account erasure
/// removes every `unit_progress` row of the erased account.
#[tokio::test]
async fn deletion_grace_org_leave_and_account_erasure_clean_progress() {
    let socket = socket_path();
    let setup = Setup::native().admin_socket(&socket);
    let th = setup.start().await.init_basic().await;
    let mut steps = the_people(&th).await;
    let asked = r#"
POST {root}/courses {"visibility": "open", "title": "Lifecycle Course"} => 201 | c=/id
POST {root}/courses/{c}/units {"kind": "unit", "title": "L1"} => 201 | u=/id
member: POST {root}/containers/{c}/join {} => 200
member: PUT {root}/courses/{c}/units/{u}/progress {"completed": true, "lastPosition": "shared-pos"} => 200
member: POST {members-own}/courses {"visibility": "private", "title": "Own Course"} => 201 | mine=/id
member: POST {members-own}/courses/{mine}/units {"kind": "unit", "title": "Own 1"} => 201 | u=/id
member: PUT {members-own}/courses/{mine}/units/{u}/progress {"completed": true, "lastPosition": "own-pos"} => 200
member: POST /users/me/deletion {"username": "user2", "password": "{password}"} => 200
GET {root}/courses/{c}/progress/summary => 200 | /members is [{"userId": "{me}", "completedUnits": 0}]"#;
    steps.run(asked).await;
    steps.person("member", &th.login("user2", PASSWORD).await);
    let asked = r#"
member: DELETE /users/me/deletion => 204
GET {root}/courses/{c}/progress/summary => 200 | /members some {"userId": "{member}", "completedUnits": 1}"#;
    steps.run(asked).await;
    let of_course = " AND container_id = '{c}'";
    assert_eq!(rows_of_the_member(&steps, &th, of_course).await, 1);
    let asked = r#"
member: POST /org/{org}/leave {} => 204
GET {root}/courses/{c}/progress/summary => 200 | /members is [{"userId": "{me}", "completedUnits": 0}]
member: GET {members-own}/courses/{mine}/progress => 200 | /*/lastPosition is ["own-pos"]"#;
    steps.run(asked).await;
    assert_eq!(rows_of_the_member(&steps, &th, of_course).await, 0);
    let erase = "/api/v1/admin/users/user2/erase";
    let erased = socket_request(&socket, "POST", erase, "").await;
    erased.check_no_content();
    assert_eq!(rows_of_the_member(&steps, &th, "").await, 0);
    th.teardown().await;
}
