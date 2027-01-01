//! Write locks at the edges of a request: a page that shows as a note and a folder, a lock
//! taken while an atomic save is under way, and names nothing has.

use reqwest::StatusCode;
use serde_json::json;

use crate::common::{Setup, TEST_WORKSPACE_ID, TestServer};
use crate::dav_client::issue_dav_token;
use crate::dav_vault_helpers::{
    Held, LOCK_XML, Mount, TableGate, private, set_member_role, user_id_of,
};

/// A container of `kind` called `title` that two users write in: its path, and the token of
/// each.
pub(super) async fn shared(ts: &TestServer, kind: &str, title: &str) -> (String, String, String) {
    let container = private(ts, kind, title).await;
    set_member_role(ts, &container.id, &user_id_of(&ts.client2).await, "editor").await;
    let pinned = json!({"name": "Locks", "workspaceId": TEST_WORKSPACE_ID});
    let alice = issue_dav_token(&ts.client, pinned.clone()).await.token;
    let bob = issue_dav_token(&ts.client2, pinned).await.token;
    let path = format!("/dav/vault/w/{TEST_WORKSPACE_ID}/{title}");
    (path, alice, bob)
}

/// `Guide.md` and `Guide/` are one page: trashing or renaming either takes the other along,
/// so a lock on the other is in the way.
#[tokio::test]
async fn dav_vault_r3_lock_in_the_folder_of_a_page_keeps_the_page() {
    let ts = Setup::native().start().await.init_basic().await;
    let (wiki, alice, bob) = shared(&ts, "wikis", "Shared").await;
    let (alice, bob) = (Mount::new(&ts, &alice), Mount::new(&ts, &bob));
    let (page, folder) = (format!("{wiki}/Guide.md"), format!("{wiki}/Guide"));
    let below = format!("{folder}/Sub.md");
    alice
        .check("MKCOL", &folder, &[], StatusCode::CREATED)
        .await;
    alice
        .check("PUT", &below, b"sub\n", StatusCode::CREATED)
        .await;

    let bobs = bob.lock(&below).await;
    let refused = alice.send("DELETE", &page, &[]).await;
    assert_eq!(
        refused.status,
        StatusCode::LOCKED,
        "DELETE past a lock below"
    );
    let why = refused.text();
    assert!(why.contains(&below), "names what is locked: {why}");
    let renamed = format!("{wiki}/Handbook.md");
    alice.mv(&page, &renamed, StatusCode::LOCKED).await;
    alice.check("GET", &below, &[], StatusCode::OK).await;
    // A copy leaves the page and what is below it as they are.
    let copy = format!("{wiki}/Copy.md");
    let to_copy = [("destination", copy.as_str())];
    alice
        .check_hdr("COPY", &page, &to_copy, &[], StatusCode::CREATED)
        .await;
    bob.unlock(&below, &bobs).await;

    let bobs = bob.lock(&page).await;
    let renamed_folder = format!("{wiki}/Handbook");
    alice.mv(&folder, &renamed_folder, StatusCode::LOCKED).await;
    bob.unlock(&page, &bobs).await;

    // The holder of the lock trashes the page by submitting its token.
    let alices = alice.lock(&below).await;
    alice.check("DELETE", &page, &[], StatusCode::LOCKED).await;
    let submitted = format!("<{below}> ({alices})");
    let holds = [("if", submitted.as_str())];
    alice
        .check_hdr("DELETE", &page, &holds, &[], StatusCode::NO_CONTENT)
        .await;
    alice.check("GET", &below, &[], StatusCode::NOT_FOUND).await;
    ts.teardown().await;
}

/// An editor saves by writing a temporary file and moving it over the real one. A lock
/// another takes after that `MOVE` was let in and before it writes still stops it.
#[tokio::test]
async fn dav_vault_r3_atomic_save_is_stopped_by_a_lock_taken_while_it_is_under_way() {
    let ts = Setup::native().start().await.init_basic().await;
    let (wiki, alice, bob) = shared(&ts, "wikis", "Shared").await;
    let (alice, bob) = (Mount::new(&ts, &alice), Mount::new(&ts, &bob));
    for (temporary, target) in [
        (format!("{wiki}/.Plan.md.tmp"), format!("{wiki}/Plan.md")),
        (
            format!("{wiki}/attachments/.plan.pdf.tmp"),
            format!("{wiki}/attachments/plan.pdf"),
        ),
    ] {
        alice
            .check("PUT", &target, b"old", StatusCode::CREATED)
            .await;
        alice
            .check("PUT", &temporary, b"new", StatusCode::CREATED)
            .await;
        let to_target = [("destination", target.as_str())];
        let mut saving = Box::pin(alice.send_hdr("MOVE", &temporary, &to_target, &[]));
        // The files of the container are read once the request's own locks were looked at.
        let gate = TableGate::hold(&ts, "files", Held::Whole).await;
        tokio::select! {
            answer = &mut saving => panic!("answered {} past a held table", answer.status),
            () = gate.reached() => {}
        }
        let bobs = bob.lock(&wiki).await;
        gate.open().await;
        assert_eq!(saving.await.status, StatusCode::LOCKED, "MOVE to {target}");
        let kept = alice.send("GET", &target, &[]).await.text();
        assert!(kept.contains("old"), "{target} was written: {kept}");
        alice.check("GET", &temporary, &[], StatusCode::OK).await;

        bob.unlock(&wiki, &bobs).await;
        alice.mv(&temporary, &target, StatusCode::NO_CONTENT).await;
        let saved = alice.send("GET", &target, &[]).await.text();
        assert!(saved.contains("new"), "{target} was not written: {saved}");
        alice
            .check("GET", &temporary, &[], StatusCode::NOT_FOUND)
            .await;
    }
    ts.teardown().await;
}

/// A `MOVE` or `COPY` to another container loads that once the locks were looked at. A lock
/// another takes meanwhile, at either end that is written to, still stops it.
#[tokio::test]
async fn dav_vault_r3_transfer_between_containers_is_stopped_by_a_lock_taken_while_it_is_under_way()
{
    let ts = Setup::native().start().await.init_basic().await;
    let (from, alice, bob) = shared(&ts, "wikis", "From").await;
    let (alice, bob) = (Mount::new(&ts, &alice), Mount::new(&ts, &bob));
    let (to, ..) = shared(&ts, "wikis", "To").await;
    let (src, dst) = (format!("{from}/Note.md"), format!("{to}/Note.md"));
    alice
        .check("PUT", &src, b"text\n", StatusCode::CREATED)
        .await;
    let to_dst = [("destination", dst.as_str())];
    for (method, locked) in [("COPY", &to), ("MOVE", &to), ("MOVE", &from)] {
        let mut sent = Box::pin(alice.send_hdr(method, &src, &to_dst, &[]));
        let mut gate = TableGate::hold(&ts, "files", Held::Whole).await;
        // The files of the source are read before the locks are looked at, those of the
        // destination after.
        for reading in ["the source", "the destination"] {
            tokio::select! {
                answer = &mut sent => panic!("answered {} before {reading}", answer.status),
                () = gate.reached() => {}
            }
            if reading == "the source" {
                gate = gate.let_one_through().await;
            }
        }
        let bobs = bob.lock(locked).await;
        gate.open().await;
        let refused = sent.await;
        assert_eq!(
            refused.status,
            StatusCode::LOCKED,
            "{method}, {locked} locked"
        );
        let why = refused.text();
        assert!(why.contains(locked.as_str()), "names what is locked: {why}");
        alice.check("GET", &dst, &[], StatusCode::NOT_FOUND).await;
        alice.check("GET", &src, &[], StatusCode::OK).await;
        bob.unlock(locked, &bobs).await;
    }
    alice.mv(&src, &dst, StatusCode::CREATED).await;
    ts.teardown().await;
}

/// A lock is kept for scratch of the caller's own and for what is in a container they see;
/// a name that is neither has none to take or give back.
#[tokio::test]
async fn dav_vault_r3_name_that_is_nothing_has_no_lock() {
    let ts = Setup::native().start().await.init_basic().await;
    let (wiki, alice, _) = shared(&ts, "wikis", "Shared").await;
    let alice = Mount::new(&ts, &alice);
    let root = wiki.trim_end_matches("/Shared");
    for scratch in [".obsidian/app.json", "draft.tmp", "Shared/.a.md.tmp"] {
        let path = format!("{root}/{scratch}");
        let token = alice.lock(&path).await;
        alice.unlock(&path, &token).await;
    }
    let nothing = format!("{root}/Nowhere/A.md");
    let missing = StatusCode::NOT_FOUND;
    alice.check("LOCK", &nothing, LOCK_XML, missing).await;
    let token = alice.lock(&wiki).await;
    let header = [("lock-token", token.as_str())];
    alice
        .check_hdr("UNLOCK", &nothing, &header, &[], missing)
        .await;
    ts.teardown().await;
}
