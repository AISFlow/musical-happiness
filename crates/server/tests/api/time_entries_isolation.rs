//! Privacy & isolation matrix for personal time tracking (`/users/me/time/*`):
//!
//! - Nobody else (same board/course member, workspace admin, org admin including after
//!   `joinOrgWorkspace`, another org's admin, workspace guest, public link reader,
//!   unauthenticated client) can read, stop, edit, or delete a user's time entries.
//! - Nobody can link time entries to private boards/courses they cannot read (nor probe
//!   their existence behind an SSO wall when omitting `workspaceId`).
//! - Zero leakage into exports, content search, audit logs, webhooks, or websockets.
//! - Personal space password wall (`password_sign_in_required`), org departure cleanup,
//!   and account erasure cleanup.

use std::time::Duration;

use futures_util::{SinkExt as _, StreamExt as _};
use fvoci_store::testing::time_sql;
use serde_json::{Value, json};
use tokio_tungstenite::tungstenite::Message;

use crate::common::{PASSWORD, ROOT_WORKSPACE_ID, Setup, TEST_WORKSPACE_ID, TestServer};
use crate::content_search::set_role;
use crate::fake_oidc::FakeProvider;
use crate::oidc::{org_of, server_for, set_provider};
use crate::own_space::own_workspace;
use crate::sso::{ADMIN_SUBJECT, Passwords, require_sso, through_provider, tie};
use crate::steps::Steps;
use crate::trash_valve_feedback::read_zip_entries;
use crate::webhook_sink::{WebhookSink, deliver, hear_everything, with_webhooks};
use crate::workspaces::another_organization;

/// The steps on a server, with the first user's organization, `org`.
async fn the_people(th: &TestServer) -> Steps {
    let mut steps = Steps::of(th);
    steps.name("org", org_of(th).await);
    steps.identify("member").await;
    steps
}

/// The second user's private `board` with a `card` and course `c` with a unit `u`, which
/// they share with a `co-member`, who administers both, and a `guest`, who edits them;
/// their entry on the unit, `completed`, and their running timer on the card, `active`.
/// An `org-admin` is no member of the workspace.
async fn seed_victim_scenario(steps: &mut Steps, th: &TestServer) {
    steps.new_person(th, "co-member").await;
    steps.new_guest(th, "guest").await;
    steps.new_person(th, "org-admin").await;
    let org_admin = steps.named("org-admin");
    let store = th.app.store();
    let promoted =
        format!("UPDATE organization_members SET role = 'admin' WHERE user_id = '{org_admin}'");
    let promoted = store.execute_unchecked(&promoted).await;
    promoted.expect("org admin role");
    let removed = store.remove_workspace_member(TEST_WORKSPACE_ID, org_admin, "");
    removed.await.expect("remove from ws first");
    let asked = r#"
member: POST {ws}/boards {"visibility": "private", "title": "Victim Board"} => 201 | board=/id
member: POST {ws}/boards/{board}/cards {"title": "Secret Card"} => 201 | card=/id
member: POST {ws}/courses {"visibility": "private", "title": "Victim Course"} => 201 | c=/id
member: POST {ws}/courses/{c}/units {"kind": "unit", "title": "Secret Unit"} => 201 | u=/id"#;
    steps.run(asked).await;
    let shared = r#"
member: POST {ws}/containers/{it}/members {"containerId": "{it}", "userId": "{co-member}", "role": "admin"} => 200
member: POST {ws}/containers/{it}/members {"containerId": "{it}", "userId": "{guest}", "role": "editor"} => 200"#;
    let both = [steps.named("board").to_owned(), steps.named("c").to_owned()];
    steps
        .each("it", &both.each_ref().map(String::as_str), shared)
        .await;
    let asked = r#"
member: POST /users/me/time/entries {"workspaceId": "{workspace}", "blockId": "{u}", "kind": "lecture",
  "startedAt": 10000, "endedAt": 40000, "note": "private-time-secret-token"} => 201 | completed=/id
member: POST /users/me/time/start {"workspaceId": "{workspace}", "blockId": "{card}", "kind": "work",
  "note": "private-active-secret"} => 201 | active=/entry/id"#;
    steps.run(asked).await;
}

/// What anybody but their owner is told of the entries: nothing of them is there.
async fn sees_nothing_of_the_victim(steps: &mut Steps, who: &str) {
    let of_all = r#"
WHO: GET /users/me/time/active => 200 | /entry is null
WHO: GET /users/me/time/entries => 200 | /entries is [] | /summary has {"totalMs": 0, "count": 0}
WHO: POST /users/me/time/stop => 404"#;
    steps.run(&of_all.replace("WHO: ", who)).await;
    let of_one = r#"
WHO: PATCH /users/me/time/entries/{entry} {"note": "stolen"} => 404
WHO: DELETE /users/me/time/entries/{entry} => 404"#;
    for entry in ["completed", "active"] {
        steps.name("entry", steps.named(entry).to_owned());
        steps.run(&of_one.replace("WHO: ", who)).await;
    }
}

/// Full actor isolation matrix: board/course co-member, workspace admin, org admin
/// (including after `joinOrgWorkspace`), other-org admin (PG), invited guest, public link
/// reader, and unauthenticated caller cannot read/modify/delete victim's time entries,
/// nor can non-members start timers against victim's private board/course.
#[tokio::test]
async fn nobody_else_can_read_modify_delete_or_target_private_time_entries() {
    let th = Setup::local_mode().start().await.init_basic().await;
    let mut steps = the_people(&th).await;
    seed_victim_scenario(&mut steps, &th).await;
    steps.name_redacted("link", th.share(steps.named("board")).await);
    let asked = r#"
nobody: GET /users/me/time/active => 401
nobody: GET /users/me/time/entries => 401
nobody: POST /users/me/time/start {"kind": "work"} => 401
nobody: POST /users/me/time/stop => 401
nobody: PATCH /users/me/time/entries/{completed} {"note": "x"} => 401
nobody: DELETE /users/me/time/entries/{completed} => 401
nobody: GET /users/me/time/entries?readToken={link} => 401"#;
    steps.run(asked).await;
    // The first user administers the workspace.
    for who in ["", "co-member: ", "guest: ", "org-admin: "] {
        sees_nothing_of_the_victim(&mut steps, who).await;
    }
    steps
        .run("org-admin: POST /org/{org}/workspaces/{workspace}/join => 200")
        .await;
    sees_nothing_of_the_victim(&mut steps, "org-admin: ").await;

    let (other_store, _, _) = another_organization(&th).await;
    let mut other_admin = fvoci_model::User {
        id: fvoci_model::new_id(),
        username: "other_org_admin".to_owned(),
        email: "other_org_admin@sample.com".to_owned(),
        password_hash: fvoci_server::auth::password::hash_password(PASSWORD).expect("hash"),
        ..fvoci_model::User::default()
    };
    let made = other_store.create_user(&mut other_admin).await;
    made.expect("other user");
    let other = th.login("other_org_admin", PASSWORD).await;
    steps.person("other", &other);
    sees_nothing_of_the_victim(&mut steps, "other: ").await;
    // Nor is a timer started on what they cannot read, named with its workspace or without.
    let asked = r#"
, org-admin: POST /users/me/time/start {"workspaceId": "{workspace}", "blockId": "{card}", "kind": "work"} => 404
, org-admin: POST /users/me/time/start {"blockId": "{card}", "kind": "work"} => 404
, org-admin: POST /users/me/time/start {"workspaceId": "{workspace}", "blockId": "{u}", "kind": "work"} => 404
, org-admin: POST /users/me/time/start {"blockId": "{u}", "kind": "work"} => 404
other: POST /users/me/time/start {"blockId": "{card}", "kind": "work"} => 404
# The entries are as they were.
member: GET /users/me/time/active => 200 | /entry/id is "{active}"
member: GET /users/me/time/entries => 200 | /summary has {"count": 2, "totalMs": 30000}"#;
    steps.run(asked).await;
    th.teardown().await;
}

/// Zero side-channel leakage: time entries never appear in exports, content search,
/// workspace/org audit logs, webhooks, or websocket broadcasts to other users.
#[tokio::test]
async fn time_entries_do_not_leak_via_export_search_audit_webhooks_or_ws() {
    let sink = WebhookSink::start().await;
    let setup = Setup::local_mode().configure(with_webhooks);
    let th = setup.start().await.init_basic().await;
    hear_everything(&th, &sink.url).await;
    let mut steps = the_people(&th).await;
    steps.name("secret", "xyzzy_unique_time_secret_98765");
    let asked = r#"
POST {ws}/boards {"visibility": "open", "title": "Shared Board"} => 201 | board=/id
POST {ws}/containers/{board}/members {"containerId": "{board}", "userId": "{member}", "role": "editor"} => 200
POST {ws}/boards/{board}/cards {"title": "Tracked Card"} => 201 | card=/id"#;
    steps.run(asked).await;
    deliver(&th).await;
    sink.clear();
    let mut ws = th.client2.connect_websocket().await;
    let blocks = steps.json(r#"["{board}", "{card}"]"#);
    for msg in [
        json!({"type": "subscribeWorkspace", "workspaceId": TEST_WORKSPACE_ID}),
        json!({"type": "subscribeBlocks", "blockIds": blocks}),
    ] {
        let sent = ws.send(Message::Text(msg.to_string().into())).await;
        sent.expect("subscribe");
    }
    // Only the workspace's subscription is acknowledged: a block subscription is
    // answered only for a shared board's read token, which a member's has not.
    acknowledged(&th, &mut ws, &["workspaceSubscribed"]).await;

    // Every way an entry is written.
    let asked = r#"
POST /users/me/time/start {"workspaceId": "{workspace}", "blockId": "{card}", "kind": "work", "note": "{secret}"}
  => 201 | timer=/entry/id
POST /users/me/time/entries {"workspaceId": "{workspace}", "blockId": "{card}", "kind": "study", "startedAt": 1000,
  "endedAt": 5000, "note": "{secret}"} => 201 | manual=/id
PATCH /users/me/time/entries/{manual} {"note": "{secret}_edited"} => 200
POST /users/me/time/stop => 200
DELETE /users/me/time/entries/{timer} => 204"#;
    steps.run(asked).await;
    let ws_event = tokio::time::timeout(Duration::from_millis(200), ws.next()).await;
    assert!(
        ws_event.is_err(),
        "time operations must emit zero WS broadcasts: {ws_event:?}"
    );
    deliver(&th).await;
    let posted = sink.kinds();
    assert!(posted.is_empty(), "time operations are posted: {posted:?}");
    let asked = r"
member: GET {ws}/search?q={secret} => 200 | is []
GET {ws}/audit => 200 | without {secret} | without {manual} | without time_entr
GET /org/{org}/audit => 200 | without {secret} | without {manual} | without time_entr";
    steps.run(asked).await;
    let export = "member: GET {ws}/containers/{board}/archive/export";
    let exported = steps.ask(export).await;
    exported.check_ok();
    let entries = read_zip_entries(&exported.body);
    assert!(!entries.is_empty(), "export archive has entries");
    for (name, text) in entries {
        let told = ["secret", "manual"].map(|name| text.contains(steps.named(name)));
        assert_eq!(told, [false; 2], "{name:?} must never include time entries");
    }
    th.teardown().await;
}

/// Waits until the socket has heard each acknowledgement of `kinds`. One may come
/// before the Pong of [`crate::common::carried_out`] or after it, so that a frame heard
/// later is a time operation's only when all are in.
async fn acknowledged(th: &TestServer, ws: &mut crate::common::WebSocket, kinds: &[&str]) {
    let mut waiting = kinds.to_vec();
    let hear = |waiting: &mut Vec<&str>, frame: &Message| {
        if let Message::Text(text) = frame {
            let message: Value = serde_json::from_str(text).expect("a message is JSON");
            waiting.retain(|kind| message["type"] != *kind);
        }
    };
    for frame in crate::common::carried_out(th.app.ws(), ws).await {
        hear(&mut waiting, &frame);
    }
    while !waiting.is_empty() {
        let frame = tokio::time::timeout(Duration::from_secs(10), ws.next())
            .await
            .expect("the acknowledgements come")
            .expect("the connection stays open")
            .expect("a websocket frame");
        hear(&mut waiting, &frame);
    }
}

/// Personal space password wall (`password_sign_in_required`) and zero-oracle private block
/// resolution behind an SSO wall when `workspaceId` is omitted.
#[tokio::test]
async fn own_space_password_wall_and_private_sso_block_no_oracle() {
    let fake = FakeProvider::start().await;
    let ts = server_for(&fake).await;
    let mut steps = the_people(&ts).await;
    let org_id = steps.named("org").to_owned();
    set_provider(&ts, &org_id, &fake).await;
    steps.name("own", own_workspace(&ts.client).await.id);
    steps.name("root-workspace", ROOT_WORKSPACE_ID);
    let asked = r#"
POST {root}/boards {"visibility": "private", "title": "Admin Only"} => 201 | board=/id
POST {root}/boards/{board}/cards {"title": "Hidden"} => 201 | card=/id
POST {root}/boards/{board}/cards {"title": "Hidden Template", "isTemplate": true} => 201 | template=/id
POST /users/me/time/entries {"workspaceId": "{own}", "kind": "study", "startedAt": 1000, "endedAt": 6000,
  "note": "personal only"} => 201 | own-entry=/id"#;
    steps.run(asked).await;
    tie(&ts, &ts.client, &fake, ADMIN_SUBJECT).await;
    let admin = through_provider(&ts, &fake, &org_id, ADMIN_SUBJECT).await;
    let required = require_sso(&admin, &org_id, &fake, Passwords::Refused).await;
    required.check_ok();
    steps.person("by provider", &admin);
    let asked = r#"
by provider: GET /users/me/time/entries => 200 | /entries is []
by provider: POST /users/me/time/start {"kind": "study"} => 401 | because password_sign_in_required"#;
    steps.run(asked).await;
    steps.confirm_password(&ts, "by provider").await;
    let asked = r#"
by provider: GET /users/me/time/entries => 200 | /entries/*/id is ["{own-entry}"]
by provider: POST /users/me/time/start {"kind": "study"} => 201
# A private block behind the wall is answered as one that is missing, word for word.
member: POST /users/me/time/start {"blockId": "{unknown}", "kind": "work"} => 404 | nothing=/detail
member: POST /users/me/time/start {"blockId": "{card}", "kind": "work"} => 404 | /detail is "{nothing}"
by provider: POST {root}/containers/{board}/members
  {"containerId": "{board}", "userId": "{member}", "role": "viewer"} => 200
# Even with read standing on the board, a template card must still answer 404 (not 401).
member: POST /users/me/time/start {"blockId": "{template}", "kind": "work"} => 404
member: POST /users/me/time/start {"blockId": "{card}", "kind": "work"} => 401 | because sso_required
# A timer of the closed organization, moved to start in the future, is not told of to a
# password session that starts one of its own, not even by when that starts.
by provider: POST /users/me/time/start {"workspaceId": "{root-workspace}", "blockId": "{card}", "kind": "work"} => 201
  | timer=/entry/id
by provider: PATCH /users/me/time/entries/{timer} {"startedAt": 4000000000000} => 200"#;
    steps.run(asked).await;
    let asked = r#"
POST /users/me/time/start {"kind": "study"} => 201 | /stopped is null | /entry/startedAt number"#;
    let started: Value = steps.run(asked).await.value();
    let started = started["entry"]["startedAt"].as_i64();
    assert!(
        started < Some(4_000_000_000_000),
        "closed org future startedAt must not leak into open org start: {started:?}"
    );
    ts.teardown().await;
    fake.stop();
}

/// Leaving an organization via HTTP (`POST /org/{orgId}/leave`) deletes all entries in
/// that org (including any running timer) without touching personal space entries; account
/// erasure wipes all remaining entries.
#[tokio::test]
async fn leaving_organization_and_account_erasure_remove_time_entries() {
    let th = Setup::local_mode().start().await.init_basic().await;
    let mut steps = the_people(&th).await;
    steps.name("own", own_workspace(&th.client2).await.id);
    let asked = r#"
member: POST /users/me/time/entries {"workspaceId": "{own}", "kind": "study", "startedAt": 1000, "endedAt": 5000,
  "note": "stay"} => 201 | own-entry=/id
member: POST /users/me/time/start {"workspaceId": "{workspace}", "kind": "work", "note": "shared org running"} => 201
member: POST /org/{org}/leave => 204
member: GET /users/me/time/active => 200 | /entry is null
member: GET /users/me/time/entries => 200 | /entries/*/id is ["{own-entry}"]
member: POST /users/me/time/start {"kind": "other"} => 201 | /stopped is null"#;
    steps.run(asked).await;
    let leaver = steps.named("member");
    let due = format!(
        "UPDATE users SET deleted_at = {at}, delete_after = {at} WHERE id = '{leaver}'",
        at = time_sql(1)
    );
    let marked = th.app.store().execute_unchecked(&due).await;
    marked.expect("mark for erasure");
    th.app.erase_due_accounts().await;
    let rows = format!("SELECT CAST(id AS TEXT) FROM time_entries WHERE user_id = '{leaver}'");
    let remaining = th.app.store().system().texts_unchecked(&rows).await;
    let remaining = remaining.expect("check db");
    assert!(
        remaining.is_empty(),
        "account erasure must remove all time entries: {remaining:?}"
    );
    th.teardown().await;
}

/// A workspace guest can track time on an invited card, is refused 404 on workspace-only
/// targets, and removing them from their last workspace in the org deletes all their
/// org time entries (including any active timer) while preserving personal space entries.
#[tokio::test]
async fn guest_tracking_and_removal_cleans_up_org_time_entries() {
    let th = Setup::local_mode().start().await.init_basic().await;
    let mut steps = the_people(&th).await;
    steps.new_guest(&th, "guest").await;
    // A real guest is only in the invited workspace, not in ROOT_WORKSPACE_ID or organization_members.
    let (guest, store) = (steps.named("guest"), th.app.store());
    let removed = store.remove_workspace_member(ROOT_WORKSPACE_ID, guest, "");
    removed.await.expect("remove guest from root ws");
    let removed = format!("DELETE FROM organization_members WHERE user_id = '{guest}'");
    let removed = store.execute_unchecked(&removed).await;
    removed.expect("guest has no org membership");
    set_role(&th, &th.client.me().await.id, "admin").await;
    let own = own_workspace(steps.client("guest")).await.id;
    steps.name("own", own);
    let asked = r#"
POST {ws}/boards {"visibility": "private", "title": "Guest Board"} => 201 | board=/id
POST {ws}/boards/{board}/cards {"title": "Guest Card"} => 201 | card=/id
POST {ws}/containers/{board}/members {"containerId": "{board}", "userId": "{guest}", "role": "editor"} => 200
guest: POST /users/me/time/start {"workspaceId": "{workspace}", "kind": "work"} => 404
guest: POST /users/me/time/entries {"workspaceId": "{own}", "kind": "study", "startedAt": 1000, "endedAt": 4000,
  "note": "guest personal"} => 201 | own-entry=/id
guest: POST /users/me/time/start {"blockId": "{card}", "kind": "work", "note": "guest work"} => 201
# Removed from their only workspace of the organization, they have their own entry alone,
# and no timer that a new one would stop.
DELETE {ws}/members/{guest} => 204
guest: GET /users/me/time/active => 200 | /entry is null
guest: GET /users/me/time/entries => 200 | /entries/*/id is ["{own-entry}"]
guest: POST /users/me/time/start {"kind": "other"} => 201 | /stopped is null"#;
    steps.run(asked).await;
    th.teardown().await;
}
