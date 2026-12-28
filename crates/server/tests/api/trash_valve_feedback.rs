//! End-to-end HTTP + WebDAV tests of the trash, erasure, the export of one's data, the
//! signup valve and feedback:
//! - Soft-delete Trash across boards, wikis, and WebDAV nodes (hidden from active surfaces,
//!   quota-counted until purge, parent/name restore validation, manual purge + empty Trash,
//!   and post-commit physical blob removal)
//! - Statutory PIPA immediate hard-purge (self-service `immediate: true` + `DELETE /org/{orgId}`)
//! - PIPA Article 35 self-service streaming UTF-8 NFC `.zip` export (with owner-only Diary)
//! - Signup Valve (`open | edu_and_invite | waitlist`) + Waitlist + `/operator` audit
//! - Zero-external-script native in-app Feedback (+ intake form forwarding + rate limit).

use std::io::{Cursor, Read as _};
use std::path::Path;

use fvoci_model::UserWorkspace;
use fvoci_model::feedback::{FeedbackCategory, FeedbackSubmissionRequest};
use reqwest::StatusCode;
use serde_json::json;
use zip::ZipArchive;

use crate::common::{Client, PASSWORD, ROOT_WORKSPACE_ID, Setup, TestServer, USER2_USERNAME};
use crate::dav_client::{dav_send, issue_dav_token};
use crate::diaries::{a_diary, write_body, written};
use crate::email_verification::{SIGNUP_PASSWORD, complete_elsewhere, link_token, registration};
use crate::fake_smtp::FakeSmtp;
use crate::own_space::own_workspace;
use crate::steps::Steps;

pub(crate) async fn confirm_password(ts: &TestServer, client: &Client) -> Client {
    let res = client
        .post("/users/me/password/confirm", &json!({"password": PASSWORD}))
        .await;
    res.check_no_content();
    ts.client_with_token(&res.session_cookie().expect("rotated session cookie"))
}

fn stored_blob_count(ts: &TestServer) -> usize {
    let dir = Path::new(&ts.config.file_storage_path).join("blobs");
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    entries
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .count()
}

pub(crate) fn read_zip_entries(bytes: &[u8]) -> std::collections::BTreeMap<String, String> {
    let mut archive = ZipArchive::new(Cursor::new(bytes)).expect("valid ZIP archive");
    let mut out = std::collections::BTreeMap::new();
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).expect("zip entry");
        let name = entry.name().expect("zip entry name").into_owned();
        if !name.ends_with('/') {
            let mut text = String::new();
            entry.read_to_string(&mut text).expect("utf-8 zip entry");
            out.insert(name, text);
        }
    }
    out
}

/// A drive as its token opens it over WebDAV.
struct Drive<'a> {
    ts: &'a TestServer,
    token: String,
    base: String,
}

impl Drive<'_> {
    /// What the drive answers, which has to be `status`.
    #[track_caller]
    fn answers<'a>(
        &'a self,
        method: &'a str,
        path: &'a str,
        status: StatusCode,
    ) -> impl Future<Output = String> + 'a {
        let called = std::panic::Location::caller();
        async move {
            let (headers, body): (&[_], _) = match method {
                "PUT" => (
                    &[("content-type", "text/plain")],
                    b"a file's bytes".to_vec(),
                ),
                "PROPFIND" => (&[("depth", "1")], vec![]),
                _ => (&[], vec![]),
            };
            let (url, path) = (&self.ts.base_url, format!("{}{path}", self.base));
            let answer = dav_send(url, method, &path, Some(&self.token), headers, body).await;
            assert_eq!(answer.status, status, "{method} {path} at {called}");
            answer.text()
        }
    }

    /// Writes `/docs/paper.txt` and deletes it, which hides it and keeps its bytes.
    async fn write_and_soft_delete_a_paper(&self) {
        self.answers("MKCOL", "/docs", StatusCode::CREATED).await;
        self.answers("PUT", PAPER, StatusCode::CREATED).await;
        assert_eq!(stored_blob_count(self.ts), 1, "one physical blob stored");
        self.answers("DELETE", PAPER, StatusCode::NO_CONTENT).await;
        self.answers("GET", PAPER, StatusCode::NOT_FOUND).await;
        let listed = self
            .answers("PROPFIND", "/docs/", StatusCode::MULTI_STATUS)
            .await;
        assert!(!listed.contains("paper.txt"), "hidden from PROPFIND");
        assert_eq!(stored_blob_count(self.ts), 1, "blob retained until purge");
    }
}

const PAPER: &str = "/docs/paper.txt";

#[tokio::test]
async fn dav_soft_delete_hides_from_webdav_retains_quota_and_purges_blob_after_commit() {
    let ts = Setup::native().start().await.init_basic().await;
    let asked = json!({"name": "WS DAV", "workspaceId": ROOT_WORKSPACE_ID});
    let token = issue_dav_token(&ts.client, asked).await.token;
    let base = format!("/dav/w/{ROOT_WORKSPACE_ID}");
    let drive = Drive {
        ts: &ts,
        token,
        base,
    };
    drive.write_and_soft_delete_a_paper().await;

    // Non-admin workspace member cannot manage shared workspace file trash. List in Trash,
    // restore cleanly, then re-delete and permanently purge.
    let mut steps = Steps::of(&ts);
    let asked = r#"
member: GET {root}/trash/files => 403
GET {root}/trash/files => 200 | /0/name is "paper.txt" | file=/0/id
POST {root}/trash/files/{file}/restore {} => 204"#;
    steps.run(asked).await;
    drive.answers("GET", PAPER, StatusCode::OK).await;
    drive.answers("DELETE", PAPER, StatusCode::NO_CONTENT).await;
    steps.run("DELETE {root}/trash/files/{file} => 204").await;
    assert_eq!(
        stored_blob_count(&ts),
        0,
        "manual purge removes the blob after commit"
    );

    // Also test Empty Workspace Trash across a trashed board.
    let asked = r#"
POST {root}/boards {"visibility": "open"} => 201 | board=/id
DELETE {root}/containers/{board} => 204
DELETE {root}/trash => 200 | /purgedContainers is 1"#;
    steps.run(asked).await;
    ts.teardown().await;
}

/// In a shared organization an admin's own WebDAV drive is in the Trash of the workspace
/// they look after, as in their own space: no other Trash of the web app lists it, so a
/// file deleted there is listed, brought back and emptied from this one.
#[tokio::test]
async fn a_shared_org_admin_finds_their_own_drive_in_the_workspace_trash() {
    let setup = Setup::native().configure(|config| "open".clone_into(&mut config.org_creation));
    let ts = setup.start().await.init_basic().await;
    let mut steps = Steps::of(&ts);
    let org = r#"POST /org {"name": "Shared Lab"} => 201 | org=/orgId | lab=/id"#;
    steps.run(org).await;
    let asked = json!({"name": "Own DAV", "orgId": steps.named("org")});
    let token = issue_dav_token(&ts.client, asked).await.token;
    let base = "/dav/personal".to_owned();
    let drive = Drive {
        ts: &ts,
        token,
        base,
    };
    drive.write_and_soft_delete_a_paper().await;
    let asked = r#"
GET /w/{lab}/trash/files => 200 | /0/name is "paper.txt" | file=/0/id
POST /w/{lab}/trash/files/{file}/restore {} => 204"#;
    steps.run(asked).await;
    drive.answers("GET", PAPER, StatusCode::OK).await;
    drive.answers("DELETE", PAPER, StatusCode::NO_CONTENT).await;
    steps
        .run("DELETE /w/{lab}/trash => 200 | /purgedFiles is 1")
        .await;
    assert_eq!(stored_blob_count(&ts), 0, "its blob goes after the commit");
    ts.teardown().await;
}

#[tokio::test]
async fn statutory_pipa_immediate_erasure_bypasses_trash_for_account_and_org() {
    let setup = Setup::native().configure(|config| "open".clone_into(&mut config.org_creation));
    let ts = setup.start().await.init_basic().await;
    let mut steps = Steps::of(&ts);

    // 1. Self-service immediate account erasure removes personal DAV blob post-commit.
    let token = issue_dav_token(&ts.client2, json!({"name": "User2 DAV"}))
        .await
        .token;
    let base = "/dav/personal".to_owned();
    let drive = Drive {
        ts: &ts,
        token,
        base,
    };
    drive
        .answers("PUT", "/secret.txt", StatusCode::CREATED)
        .await;
    assert_eq!(
        stored_blob_count(&ts),
        1,
        "user2 blob exists before erasure"
    );
    steps.name("username", USER2_USERNAME);
    let asked = r#"
member: POST /users/me/deletion {"username": "{username}", "password": "{password}", "immediate": true} => 200
  | /erased is true"#;
    steps.run(asked).await;
    assert_eq!(
        stored_blob_count(&ts),
        0,
        "erasure deletes 0-ref blob post-commit"
    );

    // 2. A shared organization whose deletion was asked, removed by an operator at once
    // (`operatorPurgeOrganization`), hard-purges DAV blobs.
    let made = r#"POST /org {"name": "Disposable Lab"} => 201"#;
    let org: UserWorkspace = steps.run(made).await.json();
    let asked = json!({"name": "Org DAV", "workspaceId": org.id});
    let token = issue_dav_token(&ts.client, asked).await.token;
    let base = format!("/dav/w/{}", org.id);
    let drive = Drive {
        ts: &ts,
        token,
        base,
    };
    drive
        .answers("PUT", "/orgfile.txt", StatusCode::CREATED)
        .await;
    assert_eq!(
        stored_blob_count(&ts),
        1,
        "org blob exists before org erase"
    );

    steps.confirm_password(&ts, "").await;
    let asked = crate::org_deletion::ask(steps.client(""), &org.org_id, "Disposable Lab").await;
    asked.check_ok();
    steps.name("org", org.org_id);
    let purge =
        r#"POST /operator/organizations/{org}/purge {"reason": "statutory erasure"} => 204"#;
    steps.run(purge).await;
    // Its objects are doomed with it, and go at the housekeeping's next run.
    let now = fvoci_server::auth::now_millis();
    crate::loose_objects::remove_doomed(&ts, now).await;
    assert_eq!(stored_blob_count(&ts), 0, "the purge's blob goes");
    let asked = r#"
GET /operator/registers/destructions => 200 | /entries some {"kind": "account_erased_self"}
  | /entries some {"kind": "org_purged_operator"}"#;
    steps.run(asked).await;
    ts.teardown().await;
}

#[tokio::test]
async fn pipa_art35_zip_export_streams_owner_data_and_diary_and_rate_limits() {
    const REFLECTION: &str = "Owner-only personal diary reflection";
    let ts = Setup::native().start().await.init_basic().await;
    let mut steps = Steps::of(&ts);
    // Step-up required before exporting. A live board, one in the trash, and a diary.
    let asked = r#"
GET /users/me/personal-data/export => 403 | because password_confirmation_required
POST {ws}/boards {"visibility": "open"} => 201 | live=/id
PATCH {ws}/containers/{live} {"title": "Live Export Board"} => 200
POST {ws}/boards {"visibility": "open"} => 201 | trashed=/id
PATCH {ws}/containers/{trashed} {"title": "Trashed Export Board"} => 200
DELETE {ws}/containers/{trashed} => 204"#;
    steps.run(asked).await;
    let own_ws = format!("/w/{}", own_workspace(&ts.client).await.id);
    let diary = a_diary(&ts.client, &own_ws).await;
    let entry = written(&ts.client, &diary, &json!({"date": "2026-12-08"})).await;
    let at = format!("{diary}/entries/{}", crate::diaries::text_of(&entry, "id"));
    write_body(&ts.client, &at, &entry, REFLECTION).await;

    steps.confirm_password(&ts, "").await;
    let exported = steps.ask("GET /users/me/personal-data/export").await;
    exported.check_ok();
    assert_eq!(exported.header("content-type"), "application/zip");
    assert_eq!(exported.header("cache-control"), "no-store");
    let told = exported.header("content-disposition");
    let as_rfc_5987 = told.contains("fvoci-my-data-") && told.contains("filename*=UTF-8''");
    assert!(as_rfc_5987, "RFC 5987 Content-Disposition set: {told}");

    let entries = read_zip_entries(&exported.body);
    let names: Vec<&String> = entries.keys().collect();
    assert!(
        entries.contains_key("profile/personal-data.json"),
        "{names:?}"
    );
    let of = |title| {
        names
            .iter()
            .filter(move |name| name.contains::<&str>(title))
    };
    let live = of("Live Export Board").any(|name| name.starts_with("boards/"));
    assert!(live, "live board exported: {names:?}");
    let trashed: Vec<_> = of("Trashed Export Board").collect();
    let in_the_trash = |name: &&&String| name.starts_with("trash/boards/");
    assert!(
        !trashed.is_empty() && trashed.iter().all(in_the_trash),
        "the trashed board in the archive's trash/ alone: {names:?}"
    );
    let mut diaries = entries
        .iter()
        .filter(|(name, _)| name.starts_with("diary/"));
    let streamed = diaries.any(|(_, text)| text.contains(REFLECTION));
    assert!(streamed, "personal diary streamed directly to owner");

    // Operator disclosure package must NEVER contain diary content. Up to 5 exports per hour
    // succeed; the 6th hits per-user rate limit (429).
    let me = steps.client("").clone();
    steps.person("me", &me);
    steps.identify("me").await;
    steps.name("reflection", REFLECTION);
    let asked = r#"
POST /operator/users/{me}/personal-data-package {"reason": "PIPA audit check"} => 200 | without {reflection}"#;
    steps.run(asked).await;
    for _ in 0..4 {
        let again = steps.ask("GET /users/me/personal-data/export").await;
        again.check_ok();
    }
    let sixth = "GET /users/me/personal-data/export => 429 | because personal_export_rate_limited";
    steps.run(sixth).await;
    ts.teardown().await;
}

#[tokio::test]
async fn signup_valve_governs_edu_waitlist_invitations_and_waitlist_erasure() {
    let setup = Setup::native().configure(|config| "open".clone_into(&mut config.org_creation));
    let ts = setup.start().await.init_basic().await;
    let mut steps = Steps::of(&ts);
    // Open by default, and an unconfirmed admin cannot toggle the valve.
    let asked = r#"
nobody: GET /login-options => 200 | /signupValve is "open"
PUT /operator/signup-valve {"valve": "edu_and_invite", "reason": "Alpha launch"} => 403"#;
    steps.run(asked).await;
    steps.confirm_password(&ts, "").await;
    // Non-EDU and spoofed label-boundary suffix fail; verified .ac.kr EDU passes. Switched to
    // waitlist: self-signup blocked, waitlist capture works (which requires PIPA consent, and
    // is answered the same for everybody), and a valid invitation still bypasses it.
    let asked = r#"
PUT /operator/signup-valve {"valve": "edu_and_invite", "reason": "University beta"} => 200
  | /valve is "edu_and_invite"
nobody: GET /login-options => 200 | /signupValve is "edu_and_invite"
nobody: POST /register {"email": "person@gmail.com", "password": "{password}"} => 403
  | because edu_or_invitation_required
nobody: POST /register {"email": "spoof@evil-ac.kr", "password": "{password}"} => 403
  | because edu_or_invitation_required
nobody: POST /register {"email": "researcher@lab.ac.kr", "password": "{password}"} => 201
PUT /operator/signup-valve {"valve": "waitlist", "reason": "Capacity cap"} => 200
nobody: GET /login-options => 200 | has {"signupValve": "waitlist", "registrationOpen": false}
nobody: POST /register {"email": "student2@lab.ac.kr", "password": "{password}"} => 403 | because waitlist_only
nobody: POST /waitlist {"email": "wait@example.com", "acceptedPrivacy": false} => 400
nobody: POST /waitlist {"email": "wait@example.com", "note": "Graduate lab", "language": "ko",
  "acceptedPrivacy": true} => 202 | /status is "recorded"
POST {root}/invitations {"role": "member"} => 201 | invited=/token
nobody: POST /invitations/accept {"token": "{invited}", "account": {"username": "invited",
  "email": "invited@example.com", "password": "{password}", "displayName": "Invited"}} => 200
GET /operator/waitlist => 200 | /total is 1 | entry=/entries/0/id
DELETE /operator/waitlist/{entry} {"reason": "Data subject erasure request"} => 204
GET /operator/waitlist => 200 | /total is 0"#;
    steps.run(asked).await;
    ts.teardown().await;
}

#[tokio::test]
async fn native_feedback_persists_lists_in_operator_and_rate_limits() {
    let ts = Setup::native().start().await.init_basic().await;
    let mut steps = Steps::of(&ts);
    let asked = r#"
POST /feedback {"category": "feature", "summary": "Keyboard shortcut for Trash",
  "message": "Pressing Shift+T could open Trash.", "contactEmail": "user1@example.edu"} => 201 | feedback=/id"#;
    steps.run(asked).await;
    // Operator lists and deletes behind step-up + audit reason. Then the per-user rate limit
    // (10 per window; 11th returns 429).
    steps.confirm_password(&ts, "").await;
    let asked = r#"
GET /operator/feedback => 200 | /entries/*/id is ["{feedback}"]
DELETE /operator/feedback/{feedback} {"reason": "Triaged"} => 204"#;
    steps.run(asked).await;
    let another =
        r#"POST /feedback {"category": "other", "summary": "Another", "message": "Short note."}"#;
    for _ in 0..9 {
        steps.ask(another).await.check_created();
    }
    steps.run(&format!("{another} => 429")).await;
    ts.teardown().await;
}

#[tokio::test]
async fn pipa_art35_export_handles_non_portable_names_and_suspended_password_user() {
    let ts = Setup::native().start().await.init_basic().await;
    let mut steps = Steps::of(&ts);
    steps.identify("member").await;

    // Titles no ZIP entry may carry as they are: the export still writes them. The
    // member who is suspended below makes the boards and their cards, which are theirs
    // and so in their download.
    let (a79_space, emoji65) = (format!("{} x", "a".repeat(79)), "🎉".repeat(65));
    let titles = ["CON", "nul.txt", ". .", &a79_space, &emoji65];
    let asked = r#"
member: POST {root}/boards {"visibility": "open"} => 201 | board=/id
member: PATCH {root}/containers/{board} {"title": "{title}"} => 200
member: POST {root}/boards/{board}/cards {"title": "Card inside tricky board"} => 201"#;
    steps.each("title", &titles, asked).await;

    // Suspend user2 under PIPA Art. 37 and log in fresh. They confirm their password via
    // RightsSession and download the ZIP export; normal product endpoints remain blocked.
    steps.confirm_password(&ts, "").await;
    let asked = r#"
POST /operator/users/{member}/suspension {"suspended": true, "reason": "PIPA Art 37 suspension"} => 200"#;
    steps.run(asked).await;
    let suspended = ts.login(USER2_USERNAME, PASSWORD).await;
    steps.person("suspended", &suspended);
    let asked = r"
suspended: GET /users/me/personal-data/export => 403 | because password_confirmation_required";
    steps.run(asked).await;
    steps.confirm_password(&ts, "suspended").await;
    let exported = steps
        .ask("suspended: GET /users/me/personal-data/export")
        .await;
    exported.check_ok();
    let entries = read_zip_entries(&exported.body);
    let names: Vec<&String> = entries.keys().collect();
    for sanitized in ["/_CON/cards.json", "/_nul.txt/cards.json"] {
        let there = names.iter().any(|name| name.contains(sanitized));
        assert!(there, "a reserved device name is {sanitized}: {names:?}");
    }
    let of_boards = names.iter().filter(|name| name.starts_with("boards/"));
    let of_cards = of_boards.filter(|name| name.ends_with("/cards.json"));
    assert!(
        of_cards.count() >= 5,
        "all 5 tricky boards exported: {names:?}"
    );
    steps
        .run("suspended: GET {root}/boards => 403 | because processing_suspended")
        .await;
    ts.teardown().await;
}

#[tokio::test]
async fn signup_valve_rechecked_on_email_verification_complete() {
    let smtp = FakeSmtp::start_on(0).await;
    let setup = Setup::native().smtp(smtp.settings()).configure(|config| {
        "open".clone_into(&mut config.org_creation);
        config.mail.email_verification = true;
    });
    let ts = setup.start().await;
    let mut steps = Steps::asked_by(&ts.anonymous());

    // Bootstrap first admin (ada) while valve is open.
    let asked = ts
        .anonymous()
        .post("/register", &registration("ada", "en"))
        .await;
    asked.check_status(StatusCode::ACCEPTED);
    let token = link_token(&smtp.received(1).await[0]);
    let ada = complete_elsewhere(&ts, &token, SIGNUP_PASSWORD).await;
    ada.check_ok();
    steps.goes_on(&ts, "ada", &ada);
    steps.name(
        "ada-ws",
        crate::diaries::text_of(&ada.value(), "workspaceId"),
    );
    steps.name_redacted("chosen", SIGNUP_PASSWORD);

    // Queue a pending non-EDU registration and an invited registration while valve is open.
    let asked = r#"
POST /register {"email": "late@gmail.com", "password": "{chosen}", "username": "lateuser",
  "displayName": "Late User", "organizationName": "Late Org"} => 202"#;
    steps.run(asked).await;
    let late = link_token(&smtp.received(2).await[1]);
    let asked = r#"
ada: POST /w/{ada-ws}/invitations {"role": "member"} => 201 | invited=/token
POST /invitations/accept {"token": "{invited}", "account": {"username": "invitedwait",
  "email": "invitedwait@gmail.com", "password": "{chosen}", "displayName": "Invited Wait"}} => 202"#;
    steps.run(asked).await;
    let invited = link_token(&smtp.received(3).await[2]);
    let confirm = r#"ada: POST /users/me/password/confirm {"password": "{chosen}"} => 204"#;
    let confirmed = steps.run(confirm).await;
    steps.goes_on(&ts, "ada", &confirmed);

    // Pending self-signup MUST be rejected on confirmation under waitlist and edu_and_invite.
    // Pending invited signup MUST still confirm even when valve is waitlist.
    for (valve, token, told) in [
        ("waitlist", &late, "403 | because waitlist_only"),
        (
            "edu_and_invite",
            &late,
            "403 | because edu_or_invitation_required",
        ),
        ("waitlist", &invited, "200"),
    ] {
        steps.name("valve", valve);
        let set =
            r#"ada: PUT /operator/signup-valve {"valve": "{valve}", "reason": "a pause"} => 200"#;
        steps.run(set).await;
        let completed = complete_elsewhere(&ts, token, SIGNUP_PASSWORD).await;
        steps.check(valve, &completed, told);
    }
    ts.teardown().await;
}

#[tokio::test]
async fn native_feedback_intake_forwarding_omits_contact_email_pii() {
    let setup = Setup::native().configure(|config| config.allow_public_links = true);
    let ts = setup.start().await.init_basic().await;
    let mut steps = Steps::of(&ts);
    let asked = r#"
POST {root}/boards {"visibility": "open"} => 201 | board=/id
POST {root}/boards/{board}/forms {"title": "Intake", "description": "", "fields": [], "defaultProperties": {},
  "consentRequired": false, "consentText": "", "thankYouMessage": ""} => 201 | form=/token"#;
    steps.run(asked).await;
    let mut config = ts.config.clone();
    steps
        .named("form")
        .clone_into(&mut config.feedback_form_token);
    let (settings, _) = config.check().expect("valid settings");
    let (store, files) = (ts.app.store().clone(), ts.app.files().clone());
    let forwarding = fvoci_server::app::App::new(settings, store, files);
    let feedback = FeedbackSubmissionRequest {
        category: FeedbackCategory::Bug,
        summary: "Intake check".to_owned(),
        message: "Body without contact email.".to_owned(),
        contact_email: "private-reply@example.edu".to_owned(),
    };
    let user = ts.client.me().await.id;
    let forwarding = forwarding.expect("forwarded app");
    let submitted = forwarding.submit_feedback(&user, &feedback, None).await;
    submitted.expect("submit feedback with forwarding");
    let asked = r"
GET {root}/boards/{board}/cards => 200 | len 1 | with Intake check | without private-reply@example.edu";
    steps.run(asked).await;
    ts.teardown().await;
}
