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

use fvoci_model::{Container, ContainerVisibility, UserWorkspace};
use reqwest::StatusCode;
use serde_json::json;
use zip::ZipArchive;

use crate::common::{
    Client, PASSWORD, ROOT_WORKSPACE_ID, ROOT_WS, Setup, TEST_WORKSPACE_ID, TEST_WS, TestServer,
    USER2_USERNAME,
};
use crate::dav_client::{dav_send, issue_dav_token};
use crate::diaries::{a_diary, write_body, written};
use crate::email_verification::{SIGNUP_PASSWORD, complete_elsewhere, link_token, registration};
use crate::fake_smtp::FakeSmtp;
use crate::own_space::own_workspace;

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

async fn seed_and_soft_delete_dav_file(ts: &TestServer, base: &str, token: &str) {
    let mkcol = dav_send(
        &ts.base_url,
        "MKCOL",
        &format!("{base}/docs"),
        Some(token),
        &[],
        vec![],
    )
    .await;
    assert_eq!(mkcol.status, StatusCode::CREATED, "MKCOL docs");
    let put = dav_send(
        &ts.base_url,
        "PUT",
        &format!("{base}/docs/paper.txt"),
        Some(token),
        &[("content-type", "text/plain")],
        b"soft-delete-blob-payload".to_vec(),
    )
    .await;
    assert_eq!(put.status, StatusCode::CREATED, "PUT paper.txt");
    assert_eq!(stored_blob_count(ts), 1, "one physical blob stored");

    let del = dav_send(
        &ts.base_url,
        "DELETE",
        &format!("{base}/docs/paper.txt"),
        Some(token),
        &[],
        vec![],
    )
    .await;
    assert_eq!(del.status, StatusCode::NO_CONTENT, "DELETE soft-deletes");
    let get_gone = dav_send(
        &ts.base_url,
        "GET",
        &format!("{base}/docs/paper.txt"),
        Some(token),
        &[],
        vec![],
    )
    .await;
    assert_eq!(get_gone.status, StatusCode::NOT_FOUND, "trashed GET is 404");
    let propfind = dav_send(
        &ts.base_url,
        "PROPFIND",
        &format!("{base}/docs/"),
        Some(token),
        &[("depth", "1")],
        vec![],
    )
    .await;
    assert!(
        !propfind.text().contains("paper.txt"),
        "trashed file hidden from PROPFIND"
    );
    assert_eq!(
        stored_blob_count(ts),
        1,
        "blob retained until permanent purge"
    );
}

#[tokio::test]
async fn dav_soft_delete_hides_from_webdav_retains_quota_and_purges_blob_after_commit() {
    let ts = Setup::native().start().await.init_basic().await;
    let tok = issue_dav_token(
        &ts.client,
        json!({"name": "WS DAV", "workspaceId": ROOT_WORKSPACE_ID}),
    )
    .await;
    let base = format!("/dav/w/{ROOT_WORKSPACE_ID}");
    seed_and_soft_delete_dav_file(&ts, &base, &tok.token).await;

    // Non-admin workspace member cannot manage shared workspace file trash.
    ts.client2
        .get(&format!("{ROOT_WS}/trash/files"))
        .await
        .check_forbidden();

    // List in Trash, restore cleanly, then re-delete and permanently purge.
    let listed = ts.client.get(&format!("{ROOT_WS}/trash/files")).await;
    listed.check_ok();
    let items = listed.value();
    let file_id = items[0]["id"].as_str().expect("trashed file id");
    assert_eq!(items[0]["name"], "paper.txt", "trashed item name");

    ts.client
        .post(
            &format!("{ROOT_WS}/trash/files/{file_id}/restore"),
            &json!({}),
        )
        .await
        .check_no_content();
    let get_back = dav_send(
        &ts.base_url,
        "GET",
        &format!("{base}/docs/paper.txt"),
        Some(&tok.token),
        &[],
        vec![],
    )
    .await;
    assert_eq!(get_back.status, StatusCode::OK, "restored file readable");

    dav_send(
        &ts.base_url,
        "DELETE",
        &format!("{base}/docs/paper.txt"),
        Some(&tok.token),
        &[],
        vec![],
    )
    .await;
    ts.client
        .delete(&format!("{ROOT_WS}/trash/files/{file_id}"))
        .await
        .check_no_content();
    assert_eq!(
        stored_blob_count(&ts),
        0,
        "manual purge removes zeroed physical blob after commit"
    );

    // Also test Empty Workspace Trash across a trashed board + trashed DAV file.
    let board = ts
        .create_board(ROOT_WORKSPACE_ID, ContainerVisibility::Open)
        .await;
    ts.client
        .delete(&format!("{ROOT_WS}/containers/{}", board.id))
        .await
        .check_no_content();
    let emptied = ts.client.delete(&format!("{ROOT_WS}/trash")).await;
    emptied.check_ok();
    assert_eq!(
        emptied.value()["purgedContainers"],
        1,
        "empty workspace trash purges trashed board"
    );
    ts.teardown().await;
}

/// In a shared organization an admin's own WebDAV drive is in the Trash of the workspace
/// they look after, as in their own space: no other Trash of the web app lists it, so a
/// file deleted there is listed, brought back and emptied from this one.
#[tokio::test]
async fn a_shared_org_admin_finds_their_own_drive_in_the_workspace_trash() {
    let ts = Setup::native()
        .configure(|cfg| "open".clone_into(&mut cfg.org_creation))
        .start()
        .await
        .init_basic()
        .await;
    let created = ts.client.post("/org", &json!({"name": "Shared Lab"})).await;
    created.check_created();
    let org_ws: UserWorkspace = created.json();
    let asked = json!({"name": "Own DAV", "orgId": org_ws.org_id});
    let tok = issue_dav_token(&ts.client, asked).await;
    seed_and_soft_delete_dav_file(&ts, "/dav/personal", &tok.token).await;

    let files = format!("/w/{}/trash/files", org_ws.id);
    let items = ts.client.get(&files).await.value();
    assert_eq!(
        items[0]["name"], "paper.txt",
        "the admin's own file is listed"
    );
    let file_id = items[0]["id"].as_str().expect("trashed file id");
    let restore = format!("{files}/{file_id}/restore");
    ts.client
        .post(&restore, &json!({}))
        .await
        .check_no_content();
    let at = "/dav/personal/docs/paper.txt";
    let back = dav_send(&ts.base_url, "GET", at, Some(&tok.token), &[], vec![]).await;
    assert_eq!(
        back.status,
        StatusCode::OK,
        "restored into the admin's own drive"
    );

    let del = dav_send(&ts.base_url, "DELETE", at, Some(&tok.token), &[], vec![]).await;
    assert_eq!(del.status, StatusCode::NO_CONTENT, "trashed again");
    let emptied = ts.client.delete(&format!("/w/{}/trash", org_ws.id)).await;
    emptied.check_ok();
    assert_eq!(emptied.value()["purgedFiles"], 1, "emptied with the rest");
    assert_eq!(stored_blob_count(&ts), 0, "its blob goes after the commit");
    ts.teardown().await;
}

/// A shared organization named `name` that the first user makes, with a file written
/// through WebDAV in its workspace; its identifier.
async fn org_with_a_dav_file(ts: &TestServer, name: &str) -> String {
    let created_org = ts.client.post("/org", &json!({"name": name})).await;
    created_org.check_created();
    let org_ws: UserWorkspace = created_org.json();
    let org_tok = issue_dav_token(
        &ts.client,
        json!({"name": "Org DAV", "workspaceId": org_ws.id}),
    )
    .await;
    let put_org = dav_send(
        &ts.base_url,
        "PUT",
        &format!("/dav/w/{}/orgfile.txt", org_ws.id),
        Some(&org_tok.token),
        &[("content-type", "text/plain")],
        b"org-statutory-erasure-blob".to_vec(),
    )
    .await;
    assert_eq!(put_org.status, StatusCode::CREATED, "org PUT");
    org_ws.org_id
}

#[tokio::test]
async fn statutory_pipa_immediate_erasure_bypasses_trash_for_account_and_org() {
    let ts = Setup::native()
        .configure(|cfg| "open".clone_into(&mut cfg.org_creation))
        .start()
        .await
        .init_basic()
        .await;

    // 1. Self-service immediate account erasure removes personal DAV blob post-commit.
    let tok2 = issue_dav_token(&ts.client2, json!({"name": "User2 DAV"})).await;
    let put2 = dav_send(
        &ts.base_url,
        "PUT",
        "/dav/personal/secret.txt",
        Some(&tok2.token),
        &[("content-type", "text/plain")],
        b"user2-statutory-erasure-blob".to_vec(),
    )
    .await;
    assert_eq!(put2.status, StatusCode::CREATED, "user2 personal PUT");
    assert_eq!(
        stored_blob_count(&ts),
        1,
        "user2 blob exists before erasure"
    );

    let asked = ts
        .client2
        .post(
            "/users/me/deletion",
            &json!({"username": USER2_USERNAME, "password": PASSWORD, "immediate": true}),
        )
        .await;
    asked.check_ok();
    assert_eq!(asked.value()["erased"], true, "immediate self-erasure flag");
    assert_eq!(
        stored_blob_count(&ts),
        0,
        "immediate account erasure deletes 0-ref blob post-commit"
    );

    // 2. A shared organization whose deletion was asked, removed by an operator at once
    // (`operatorPurgeOrganization`), hard-purges DAV blobs.
    let org_id = org_with_a_dav_file(&ts, "Disposable Lab").await;
    assert_eq!(
        stored_blob_count(&ts),
        1,
        "org blob exists before org erase"
    );

    let operator = confirm_password(&ts, &ts.client).await;
    crate::org_deletion::ask(&operator, &org_id, "Disposable Lab")
        .await
        .check_ok();
    let purge = format!("/operator/organizations/{org_id}/purge");
    let reason = json!({"reason": "statutory erasure"});
    operator.post(&purge, &reason).await.check_no_content();
    // Its objects are doomed with it, and go at the housekeeping's next run.
    let now = fvoci_server::auth::now_millis();
    crate::loose_objects::remove_doomed(&ts, now).await;
    assert_eq!(stored_blob_count(&ts), 0, "the purge's blob goes");

    let ledger = operator
        .get("/operator/registers/destructions")
        .await
        .value();
    let kinds: Vec<&str> = ledger["entries"]
        .as_array()
        .expect("entries")
        .iter()
        .filter_map(|e| e["kind"].as_str())
        .collect();
    assert!(
        kinds.contains(&"account_erased_self") && kinds.contains(&"org_purged_operator"),
        "both statutory erasures recorded in destruction ledger: {kinds:?}"
    );
    ts.teardown().await;
}

async fn seed_personal_export_fixtures(ts: &TestServer) {
    let live_board = ts
        .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Open)
        .await;
    ts.client
        .patch(
            &format!("{TEST_WS}/containers/{}", live_board.id),
            &json!({"title": "Live Export Board"}),
        )
        .await
        .check_ok();
    let trashed_board = ts
        .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Open)
        .await;
    ts.client
        .patch(
            &format!("{TEST_WS}/containers/{}", trashed_board.id),
            &json!({"title": "Trashed Export Board"}),
        )
        .await
        .check_ok();
    ts.client
        .delete(&format!("{TEST_WS}/containers/{}", trashed_board.id))
        .await
        .check_no_content();
    let own_ws = format!("/w/{}", own_workspace(&ts.client).await.id);
    let diary = a_diary(&ts.client, &own_ws).await;
    let entry = written(&ts.client, &diary, &json!({"date": "2026-12-08"})).await;
    write_body(
        &ts.client,
        &format!("{diary}/entries/{}", entry["id"].as_str().expect("id")),
        &entry,
        "Owner-only personal diary reflection",
    )
    .await;
}

#[tokio::test]
async fn pipa_art35_zip_export_streams_owner_data_and_diary_and_rate_limits() {
    let ts = Setup::native().start().await.init_basic().await;

    // Step-up required before exporting.
    let unconfirmed = ts.client.get("/users/me/personal-data/export").await;
    unconfirmed.check_forbidden();
    assert_eq!(
        unconfirmed.error_reason(),
        "password_confirmation_required",
        "export requires step-up"
    );

    seed_personal_export_fixtures(&ts).await;

    let confirmed = confirm_password(&ts, &ts.client).await;
    let exported = confirmed.get("/users/me/personal-data/export").await;
    exported.check_ok();
    assert_eq!(
        exported.header("content-type"),
        "application/zip",
        "ZIP content type"
    );
    assert_eq!(
        exported.header("cache-control"),
        "no-store",
        "no-store header on personal archive"
    );
    let disp = exported.header("content-disposition");
    assert!(
        disp.contains("fvoci-my-data-") && disp.contains("filename*=UTF-8''"),
        "RFC 5987 Content-Disposition set: {disp}"
    );

    let entries = read_zip_entries(&exported.body);
    assert!(
        entries.contains_key("profile/personal-data.json"),
        "profile JSON present"
    );
    assert!(
        entries
            .keys()
            .any(|k| k.starts_with("boards/") && k.contains("Live Export Board")),
        "live board exported: {:?}",
        entries.keys().collect::<Vec<_>>()
    );
    let trashed_at = |k: &String| k.contains("Trashed Export Board");
    assert!(
        entries
            .keys()
            .filter(|k| trashed_at(k))
            .all(|k| k.starts_with("trash/boards/"))
            && entries.keys().any(trashed_at),
        "the trashed board in the archive's trash/ alone: {:?}",
        entries.keys().collect::<Vec<_>>()
    );
    assert!(
        entries
            .iter()
            .any(|(k, v)| k.starts_with("diary/")
                && v.contains("Owner-only personal diary reflection")),
        "personal diary streamed directly to owner"
    );

    // Operator disclosure package must NEVER contain diary content.
    let user1_id = confirmed.me().await.id;
    let op_pkg = confirmed
        .post(
            &format!("/operator/users/{user1_id}/personal-data-package"),
            &json!({"reason": "PIPA audit check"}),
        )
        .await;
    op_pkg.check_ok();
    assert!(
        !op_pkg
            .text()
            .contains("Owner-only personal diary reflection"),
        "operator package never exposes personal diary content"
    );

    // Up to 5 exports per hour succeed; the 6th hits per-user rate limit (429).
    for _ in 0..4 {
        confirmed
            .get("/users/me/personal-data/export")
            .await
            .check_ok();
    }
    let limited = confirmed.get("/users/me/personal-data/export").await;
    assert_eq!(
        limited.status,
        StatusCode::TOO_MANY_REQUESTS,
        "6th personal export in window is rate-limited"
    );
    assert_eq!(
        limited.error_reason(),
        "personal_export_rate_limited",
        "rate limit reason"
    );
    ts.teardown().await;
}

async fn verify_waitlist_and_invitation_bypass(anon: &Client, operator: &Client) {
    // Waitlist capture requires PIPA consent and is idempotent.
    anon.post(
        "/waitlist",
        &json!({"email": "wait@example.com", "acceptedPrivacy": false}),
    )
    .await
    .check_bad_request();
    let joined = anon
        .post(
            "/waitlist",
            &json!({
                "email": "wait@example.com",
                "note": "Graduate lab",
                "language": "ko",
                "acceptedPrivacy": true
            }),
        )
        .await;
    assert_eq!(joined.status, StatusCode::ACCEPTED, "waitlist 202");
    assert_eq!(joined.value()["status"], "recorded", "generic response");

    // Valid invitation still bypasses waitlist.
    let inv = operator
        .post(
            &format!("{ROOT_WS}/invitations"),
            &json!({"role": "member"}),
        )
        .await
        .value();
    let token = inv["token"].as_str().expect("invite token");
    anon.post(
        "/invitations/accept",
        &json!({
            "token": token,
            "account": {
                "username": "invited",
                "email": "invited@example.com",
                "password": PASSWORD,
                "displayName": "Invited"
            }
        }),
    )
    .await
    .check_ok();

    // Operator lists and PIPA-erases waitlist entry.
    let listed = operator.get("/operator/waitlist").await.value();
    assert_eq!(listed["total"], 1, "one waitlist entry");
    let entry_id = listed["entries"][0]["id"].as_str().expect("entry id");
    operator
        .delete_json(
            &format!("/operator/waitlist/{entry_id}"),
            &json!({"reason": "Data subject erasure request"}),
        )
        .await
        .check_no_content();
    let after = operator.get("/operator/waitlist").await.value();
    assert_eq!(after["total"], 0, "waitlist entry erased");
}

#[tokio::test]
async fn signup_valve_governs_edu_waitlist_invitations_and_waitlist_erasure() {
    let ts = Setup::native()
        .configure(|cfg| "open".clone_into(&mut cfg.org_creation))
        .start()
        .await
        .init_basic()
        .await;
    let anon = ts.anonymous();
    assert_eq!(
        anon.get("/login-options").await.value()["signupValve"],
        "open",
        "default valve is open"
    );

    // Unconfirmed admin cannot toggle valve.
    ts.client
        .put(
            "/operator/signup-valve",
            &json!({"valve": "edu_and_invite", "reason": "Alpha launch"}),
        )
        .await
        .check_forbidden();

    let operator = confirm_password(&ts, &ts.client).await;
    let switched = operator
        .put(
            "/operator/signup-valve",
            &json!({"valve": "edu_and_invite", "reason": "University beta"}),
        )
        .await;
    switched.check_ok();
    assert_eq!(switched.value()["valve"], "edu_and_invite", "valve updated");
    assert_eq!(
        anon.get("/login-options").await.value()["signupValve"],
        "edu_and_invite",
        "login-options reflects edu_and_invite"
    );

    // Non-EDU and spoofed label-boundary suffix fail; verified .ac.kr EDU passes.
    for blocked in ["person@gmail.com", "spoof@evil-ac.kr"] {
        let res = anon
            .post(
                "/register",
                &json!({"email": blocked, "password": PASSWORD}),
            )
            .await;
        res.check_forbidden();
        assert_eq!(
            res.error_reason(),
            "edu_or_invitation_required",
            "blocked {blocked}"
        );
    }
    anon.post(
        "/register",
        &json!({"email": "researcher@lab.ac.kr", "password": PASSWORD}),
    )
    .await
    .check_created();

    // Switch to waitlist: self-signup blocked, waitlist capture works, valid invitations still work.
    operator
        .put(
            "/operator/signup-valve",
            &json!({"valve": "waitlist", "reason": "Capacity cap"}),
        )
        .await
        .check_ok();
    let opts = anon.get("/login-options").await.value();
    assert_eq!(opts["signupValve"], "waitlist", "valve is waitlist");
    assert_eq!(opts["registrationOpen"], false, "open registration false");

    let blocked = anon
        .post(
            "/register",
            &json!({"email": "student2@lab.ac.kr", "password": PASSWORD}),
        )
        .await;
    blocked.check_forbidden();
    assert_eq!(blocked.error_reason(), "waitlist_only", "waitlist refusal");

    verify_waitlist_and_invitation_bypass(&anon, &operator).await;
    ts.teardown().await;
}

#[tokio::test]
async fn native_feedback_persists_lists_in_operator_and_rate_limits() {
    let ts = Setup::native().start().await.init_basic().await;
    let submitted = ts
        .client
        .post(
            "/feedback",
            &json!({
                "category": "feature",
                "summary": "Keyboard shortcut for Trash",
                "message": "Pressing Shift+T could open Trash.",
                "contactEmail": "user1@example.edu"
            }),
        )
        .await;
    submitted.check_created();
    let feedback_id = submitted.value()["id"]
        .as_str()
        .expect("feedback id")
        .to_owned();

    // Operator lists and deletes behind step-up + audit reason.
    let operator = confirm_password(&ts, &ts.client).await;
    let page = operator.get("/operator/feedback").await.value();
    assert_eq!(
        page["entries"].as_array().expect("entries").len(),
        1,
        "1 feedback"
    );
    assert_eq!(page["entries"][0]["id"], feedback_id, "matching id");
    operator
        .delete_json(
            &format!("/operator/feedback/{feedback_id}"),
            &json!({"reason": "Triaged"}),
        )
        .await
        .check_no_content();

    // Per-user rate limit (10 per window; 11th returns 429).
    for i in 0..9 {
        operator
            .post(
                "/feedback",
                &json!({
                    "category": "other",
                    "summary": format!("Feedback #{i}"),
                    "message": "Short note."
                }),
            )
            .await
            .check_created();
    }
    let limited = operator
        .post(
            "/feedback",
            &json!({
                "category": "other",
                "summary": "Feedback #10",
                "message": "Should hit rate limit."
            }),
        )
        .await;
    assert_eq!(
        limited.status,
        StatusCode::TOO_MANY_REQUESTS,
        "11th feedback submission in window returns 429"
    );
    ts.teardown().await;
}

#[tokio::test]
async fn pipa_art35_export_handles_non_portable_names_and_suspended_password_user() {
    let ts = Setup::native().start().await.init_basic().await;

    // Titles no ZIP entry may carry as they are: the export still writes them. The
    // member who is suspended below makes the boards and their cards, which are theirs
    // and so in their download.
    let a79_space = format!("{} x", "a".repeat(79));
    let emoji65 = "🎉".repeat(65);
    for title in [
        "CON",
        "nul.txt",
        ". .",
        a79_space.as_str(),
        emoji65.as_str(),
    ] {
        let board: Container = ts
            .client2
            .post(
                &format!("{ROOT_WS}/boards"),
                &Container {
                    workspace_id: ROOT_WORKSPACE_ID.to_owned(),
                    visibility: ContainerVisibility::Open,
                    ..Container::default()
                },
            )
            .await
            .created_json();
        ts.client2
            .patch(
                &format!("{ROOT_WS}/containers/{}", board.id),
                &json!({"title": title}),
            )
            .await
            .check_ok();
        ts.client2
            .post(
                &format!("{ROOT_WS}/boards/{}/cards", board.id),
                &json!({"title": "Card inside tricky board"}),
            )
            .await
            .check_created();
    }

    // Suspend user2 under PIPA Art. 37 and log in fresh.
    let user2_id = ts.client2.me().await.id;
    let operator = confirm_password(&ts, &ts.client).await;
    operator
        .post(
            &format!("/operator/users/{user2_id}/suspension"),
            &json!({"suspended": true, "reason": "PIPA Art 37 suspension"}),
        )
        .await
        .check_ok();

    let suspended = ts.login(USER2_USERNAME, PASSWORD).await;
    let unconfirmed = suspended.get("/users/me/personal-data/export").await;
    unconfirmed.check_forbidden();
    assert_eq!(
        unconfirmed.error_reason(),
        "password_confirmation_required",
        "suspended user still requires step-up"
    );

    // Suspended user can confirm password via RightsSession and download ZIP export.
    let confirmed_suspended = confirm_password(&ts, &suspended).await;
    let exported = confirmed_suspended
        .get("/users/me/personal-data/export")
        .await;
    exported.check_ok();
    let entries = read_zip_entries(&exported.body);
    assert!(
        entries.keys().any(|k| k.contains("/_CON/cards.json")),
        "Windows reserved device name CON sanitized to _CON: {:?}",
        entries.keys().collect::<Vec<_>>()
    );
    assert!(
        entries.keys().any(|k| k.contains("/_nul.txt/cards.json")),
        "Windows reserved device name nul.txt sanitized to _nul.txt: {:?}",
        entries.keys().collect::<Vec<_>>()
    );
    assert!(
        entries
            .keys()
            .filter(|k| k.starts_with("boards/") && k.ends_with("/cards.json"))
            .count()
            >= 5,
        "all 5 tricky boards exported cleanly: {:?}",
        entries.keys().collect::<Vec<_>>()
    );

    // Normal product endpoints remain blocked for the suspended user.
    let blocked_ws = confirmed_suspended.get(&format!("{ROOT_WS}/boards")).await;
    blocked_ws.check_forbidden();
    assert_eq!(
        blocked_ws.error_reason(),
        "processing_suspended",
        "normal endpoints stay blocked under PIPA Art 37 suspension"
    );
    ts.teardown().await;
}

async fn set_valve(operator: &Client, valve: &str, reason: &str) {
    operator
        .put(
            "/operator/signup-valve",
            &json!({"valve": valve, "reason": reason}),
        )
        .await
        .check_ok();
}

#[tokio::test]
async fn signup_valve_rechecked_on_email_verification_complete() {
    let smtp = FakeSmtp::start_on(0).await;
    let ts = Setup::native()
        .smtp(smtp.settings())
        .configure(|cfg| {
            "open".clone_into(&mut cfg.org_creation);
            cfg.mail.email_verification = true;
        })
        .start()
        .await;

    // Bootstrap first admin (ada) while valve is open.
    ts.anonymous()
        .post("/register", &registration("ada", "en"))
        .await
        .check_status(StatusCode::ACCEPTED);
    let ada_done = complete_elsewhere(
        &ts,
        &link_token(&smtp.received(1).await[0]),
        SIGNUP_PASSWORD,
    )
    .await;
    ada_done.check_ok();
    let ada = ts.client_with_token(&ada_done.session_cookie().expect("ada session"));
    let ada_ws = ada_done.value()["workspaceId"]
        .as_str()
        .expect("ada ws")
        .to_owned();

    // Queue a pending non-EDU registration and an invited registration while valve is open.
    ts.anonymous()
        .post(
            "/register",
            &json!({
                "email": "late@gmail.com",
                "password": SIGNUP_PASSWORD,
                "username": "lateuser",
                "displayName": "Late User",
                "organizationName": "Late Org"
            }),
        )
        .await
        .check_status(StatusCode::ACCEPTED);
    let late_token = link_token(&smtp.received(2).await[1]);
    let inv = ada
        .post(
            &format!("/w/{ada_ws}/invitations"),
            &json!({"role": "member"}),
        )
        .await
        .value();
    ts.anonymous()
        .post(
            "/invitations/accept",
            &json!({
                "token": inv["token"].as_str().expect("inv token"),
                "account": {
                    "username": "invitedwait",
                    "email": "invitedwait@gmail.com",
                    "password": SIGNUP_PASSWORD,
                    "displayName": "Invited Wait"
                }
            }),
        )
        .await
        .check_status(StatusCode::ACCEPTED);
    let invited_token = link_token(&smtp.received(3).await[2]);

    let confirm_res = ada
        .post(
            "/users/me/password/confirm",
            &json!({"password": SIGNUP_PASSWORD}),
        )
        .await;
    confirm_res.check_no_content();
    let operator = ts.client_with_token(&confirm_res.session_cookie().expect("op cookie"));

    // Pending self-signup MUST be rejected on confirmation under waitlist and edu_and_invite.
    set_valve(&operator, "waitlist", "Emergency pause").await;
    let blocked_waitlist = complete_elsewhere(&ts, &late_token, SIGNUP_PASSWORD).await;
    blocked_waitlist.check_forbidden();
    assert_eq!(
        blocked_waitlist.error_reason(),
        "waitlist_only",
        "pending self-signup blocked under waitlist valve"
    );

    set_valve(&operator, "edu_and_invite", "EDU only").await;
    let blocked_edu = complete_elsewhere(&ts, &late_token, SIGNUP_PASSWORD).await;
    blocked_edu.check_forbidden();
    assert_eq!(
        blocked_edu.error_reason(),
        "edu_or_invitation_required",
        "pending non-EDU self-signup blocked under edu_and_invite valve"
    );

    // Pending invited signup MUST still confirm even when valve is waitlist.
    set_valve(&operator, "waitlist", "Back to waitlist").await;
    complete_elsewhere(&ts, &invited_token, SIGNUP_PASSWORD)
        .await
        .check_ok();
    ts.teardown().await;
}

#[tokio::test]
async fn native_feedback_intake_forwarding_omits_contact_email_pii() {
    let ts = Setup::native()
        .configure(|cfg| cfg.allow_public_links = true)
        .start()
        .await
        .init_basic()
        .await;
    let board = ts
        .create_board(ROOT_WORKSPACE_ID, ContainerVisibility::Open)
        .await;
    let form = ts
        .client
        .post(
            &format!("{ROOT_WS}/boards/{}/forms", board.id),
            &json!({
                "title": "Intake",
                "description": "",
                "fields": [],
                "defaultProperties": {},
                "consentRequired": false,
                "consentText": "",
                "thankYouMessage": ""
            }),
        )
        .await;
    form.check_created();
    let token = form.value()["token"]
        .as_str()
        .expect("form token")
        .to_owned();

    let mut cfg = ts.config.clone();
    cfg.feedback_form_token = token;
    let (settings, _) = cfg.check().expect("valid settings");
    let forwarded_app =
        fvoci_server::app::App::new(settings, ts.app.store().clone(), ts.app.files().clone())
            .expect("forwarded app");
    forwarded_app
        .submit_feedback(
            &ts.client.me().await.id,
            &fvoci_model::feedback::FeedbackSubmissionRequest {
                category: fvoci_model::feedback::FeedbackCategory::Bug,
                summary: "Intake check".to_owned(),
                message: "Body without contact email.".to_owned(),
                contact_email: "private-reply@example.edu".to_owned(),
            },
            None,
        )
        .await
        .expect("submit feedback with forwarding");

    let cards = ts
        .client
        .get(&format!("{ROOT_WS}/boards/{}/cards", board.id))
        .await
        .value();
    let arr = cards.as_array().expect("cards array");
    assert_eq!(arr.len(), 1, "one forwarded intake card created");
    let card_json = serde_json::to_string(&arr[0]).expect("json");
    assert!(
        card_json.contains("Intake check"),
        "forwarded card carries summary: {card_json}"
    );
    assert!(
        !card_json.contains("private-reply@example.edu"),
        "forwarded card must never copy contact_email PII: {card_json}"
    );
    ts.teardown().await;
}
