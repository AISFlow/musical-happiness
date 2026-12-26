//! Write locks at the edges of a request: a page that shows as a note and a folder, a lock
//! taken while an atomic save is under way, and names nothing has.

use reqwest::StatusCode;
use serde_json::json;

use super::{mv, new_container};
use crate::common::{Setup, TEST_WORKSPACE_ID, TestServer};
use crate::dav_client::issue_dav_token;
use crate::dav_vault_helpers::{
    LOCK_XML, check, check_hdr, send, send_hdr, set_member_role, user_id_of, while_table_is_held,
};

/// A wiki `Shared` two users write in: its path, and the token of each.
async fn shared_wiki(ts: &TestServer) -> (String, String, String) {
    let wiki = new_container(ts, "wikis", "Shared").await;
    set_member_role(ts, &wiki.id, &user_id_of(&ts.client2).await, "editor").await;
    let pinned = json!({"name": "Locks", "workspaceId": TEST_WORKSPACE_ID});
    let alice = issue_dav_token(&ts.client, pinned.clone()).await.token;
    let bob = issue_dav_token(&ts.client2, pinned).await.token;
    let path = format!("/dav/vault/w/{TEST_WORKSPACE_ID}/Shared");
    (path, alice, bob)
}

/// Locks `path`, and returns the lock's token as the `Lock-Token` header has it.
async fn lock(ts: &TestServer, path: &str, tok: &str) -> String {
    let locked = send(ts, "LOCK", path, tok, LOCK_XML).await;
    assert_eq!(locked.status, StatusCode::OK, "LOCK {path}");
    locked.header("lock-token").expect("lock-token").to_owned()
}

async fn unlock(ts: &TestServer, path: &str, tok: &str, token: &str) {
    let header = [("lock-token", token)];
    check_hdr(
        ts,
        "UNLOCK",
        path,
        tok,
        &header,
        &[],
        StatusCode::NO_CONTENT,
    )
    .await;
}

/// `Guide.md` and `Guide/` are one page: trashing or renaming either takes the other along,
/// so a lock on the other is in the way.
#[tokio::test]
async fn dav_vault_r3_lock_in_the_folder_of_a_page_keeps_the_page() {
    let ts = Setup::native().start().await.init_basic().await;
    let (wiki, alice, bob) = shared_wiki(&ts).await;
    let (page, folder) = (format!("{wiki}/Guide.md"), format!("{wiki}/Guide"));
    let below = format!("{folder}/Sub.md");
    check(&ts, "MKCOL", &folder, &alice, &[], StatusCode::CREATED).await;
    check(&ts, "PUT", &below, &alice, b"sub\n", StatusCode::CREATED).await;

    let bobs = lock(&ts, &below, &bob).await;
    let refused = send(&ts, "DELETE", &page, &alice, &[]).await;
    assert_eq!(
        refused.status,
        StatusCode::LOCKED,
        "DELETE past a lock below"
    );
    let why = refused.text();
    assert!(why.contains(&below), "names what is locked: {why}");
    let renamed = format!("{wiki}/Handbook.md");
    mv(&ts, &page, &renamed, &alice, StatusCode::LOCKED).await;
    check(&ts, "GET", &below, &alice, &[], StatusCode::OK).await;
    // A copy leaves the page and what is below it as they are.
    let copy = format!("{wiki}/Copy.md");
    let to_copy = [("destination", copy.as_str())];
    check_hdr(
        &ts,
        "COPY",
        &page,
        &alice,
        &to_copy,
        &[],
        StatusCode::CREATED,
    )
    .await;
    unlock(&ts, &below, &bob, &bobs).await;

    let bobs = lock(&ts, &page, &bob).await;
    let renamed_folder = format!("{wiki}/Handbook");
    mv(&ts, &folder, &renamed_folder, &alice, StatusCode::LOCKED).await;
    unlock(&ts, &page, &bob, &bobs).await;

    // The holder of the lock trashes the page by submitting its token.
    let alices = lock(&ts, &below, &alice).await;
    check(&ts, "DELETE", &page, &alice, &[], StatusCode::LOCKED).await;
    let submitted = format!("<{below}> ({alices})");
    let holds = [("if", submitted.as_str())];
    check_hdr(
        &ts,
        "DELETE",
        &page,
        &alice,
        &holds,
        &[],
        StatusCode::NO_CONTENT,
    )
    .await;
    check(&ts, "GET", &below, &alice, &[], StatusCode::NOT_FOUND).await;
    ts.teardown().await;
}

/// An editor saves by writing a temporary file and moving it over the real one. A lock
/// another takes after that `MOVE` was let in and before it writes still stops it.
#[tokio::test]
async fn dav_vault_r3_atomic_save_is_stopped_by_a_lock_taken_while_it_is_under_way() {
    let ts = Setup::native().start().await.init_basic().await;
    let (wiki, alice, bob) = shared_wiki(&ts).await;
    for (temporary, target) in [
        (format!("{wiki}/.Plan.md.tmp"), format!("{wiki}/Plan.md")),
        (
            format!("{wiki}/attachments/.plan.pdf.tmp"),
            format!("{wiki}/attachments/plan.pdf"),
        ),
    ] {
        check(&ts, "PUT", &target, &alice, b"old", StatusCode::CREATED).await;
        check(&ts, "PUT", &temporary, &alice, b"new", StatusCode::CREATED).await;
        let to_target = [("destination", target.as_str())];
        let mut saving = Box::pin(send_hdr(&ts, "MOVE", &temporary, &alice, &to_target, &[]));
        // The files of the container are read once the request's own locks were looked at.
        let bobs = while_table_is_held(&ts, "files", async |gate| {
            tokio::select! {
                answer = &mut saving => panic!("answered {} past a held table", answer.status),
                () = gate.reached() => {}
            }
            lock(&ts, &wiki, &bob).await
        })
        .await;
        assert_eq!(saving.await.status, StatusCode::LOCKED, "MOVE to {target}");
        let kept = send(&ts, "GET", &target, &alice, &[]).await.text();
        assert!(kept.contains("old"), "{target} was written: {kept}");
        check(&ts, "GET", &temporary, &alice, &[], StatusCode::OK).await;

        unlock(&ts, &wiki, &bob, &bobs).await;
        mv(&ts, &temporary, &target, &alice, StatusCode::NO_CONTENT).await;
        let saved = send(&ts, "GET", &target, &alice, &[]).await.text();
        assert!(saved.contains("new"), "{target} was not written: {saved}");
        check(&ts, "GET", &temporary, &alice, &[], StatusCode::NOT_FOUND).await;
    }
    ts.teardown().await;
}

/// A lock is kept for scratch of the caller's own and for what is in a container they see;
/// a name that is neither has none to take or give back.
#[tokio::test]
async fn dav_vault_r3_name_that_is_nothing_has_no_lock() {
    let ts = Setup::native().start().await.init_basic().await;
    let (wiki, alice, _) = shared_wiki(&ts).await;
    let root = wiki.trim_end_matches("/Shared");
    for scratch in [".obsidian/app.json", "draft.tmp", "Shared/.a.md.tmp"] {
        let path = format!("{root}/{scratch}");
        let token = lock(&ts, &path, &alice).await;
        unlock(&ts, &path, &alice, &token).await;
    }
    let nothing = format!("{root}/Nowhere/A.md");
    let missing = StatusCode::NOT_FOUND;
    check(&ts, "LOCK", &nothing, &alice, LOCK_XML, missing).await;
    let token = lock(&ts, &wiki, &alice).await;
    let header = [("lock-token", token.as_str())];
    check_hdr(&ts, "UNLOCK", &nothing, &alice, &header, &[], missing).await;
    ts.teardown().await;
}
