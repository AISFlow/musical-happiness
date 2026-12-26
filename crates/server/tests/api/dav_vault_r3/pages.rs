//! The two names of a Wiki page: `Guide.md`, and `Guide/` for the pages below it, which it
//! has once there are any or `MKCOL` made it. What moves, renames or trashes one does the
//! same to the other.

use reqwest::StatusCode;

use super::locks::{lock, shared, unlock};
use super::moves::text_at;
use super::mv;
use crate::common::{Setup, TestServer};
use crate::dav_client::DavResp;
use crate::dav_vault_helpers::{check, check_hdr, send_hdr};

/// A `MOVE` of `src` to `dst`, which must be refused because of a lock on `locked`.
async fn mv_past_lock(ts: &TestServer, src: &str, dst: &str, tok: &str, locked: &str) {
    let refused = send_hdr(ts, "MOVE", src, tok, &[("destination", dst)], &[]).await;
    assert_locked(&refused, &format!("MOVE {src} to {dst}"), locked);
}

fn assert_locked(refused: &DavResp, request: &str, locked: &str) {
    assert_eq!(
        refused.status,
        StatusCode::LOCKED,
        "{request}, {locked} locked"
    );
    let why = refused.text();
    assert!(why.contains(locked), "names {locked}: {why}");
}

/// `Guide/` moved to `Handbook/` would take the note `Handbook.md` along with the folder. If
/// that is another page's, whether that shows a folder or not, the `MOVE` is refused.
#[tokio::test]
async fn dav_vault_r3_folder_does_not_take_the_name_of_another_page() {
    let ts = Setup::native().start().await.init_basic().await;
    let (wiki, alice, bob) = shared(&ts, "wikis", "Shared").await;
    let (guide, handbook) = (format!("{wiki}/Guide"), format!("{wiki}/Handbook"));
    let (sub, page) = (format!("{guide}/Sub.md"), format!("{handbook}.md"));
    check(&ts, "MKCOL", &guide, &alice, &[], StatusCode::CREATED).await;
    check(&ts, "PUT", &sub, &alice, b"sub\n", StatusCode::CREATED).await;
    check(
        &ts,
        "PUT",
        &page,
        &alice,
        b"handbook\n",
        StatusCode::CREATED,
    )
    .await;

    // The lock of the note is looked at first, though nothing is locked at `Handbook/`.
    let bobs = lock(&ts, &page, &bob).await;
    mv_past_lock(&ts, &guide, &handbook, &alice, &page).await;
    unlock(&ts, &page, &bob, &bobs).await;

    // Without a lock the name is still the other page's, in any case of its letters.
    let handbook_in_capitals = format!("{wiki}/HANDBOOK");
    for taken in [&handbook, &handbook_in_capitals] {
        mv(&ts, &guide, taken, &alice, StatusCode::CONFLICT).await;
    }
    assert!(text_at(&ts, &page, &alice).await.contains("handbook"));
    assert!(text_at(&ts, &sub, &alice).await.contains("sub"));

    // Nor may it be one that only the caller sees there: `Draft.md`, listed by its title.
    let (draft, titled) = (format!("{wiki}/Draft"), b"---\ntitle: Final\n---\nfinal\n");
    let written = format!("{draft}.md");
    check(&ts, "PUT", &written, &alice, titled, StatusCode::CREATED).await;
    let listed = format!("{wiki}/Final.md");
    assert!(text_at(&ts, &listed, &bob).await.contains("final"));
    mv(&ts, &guide, &draft, &alice, StatusCode::CONFLICT).await;
    assert!(text_at(&ts, &written, &alice).await.contains("final"));

    let free = format!("{wiki}/Manual");
    mv(&ts, &guide, &free, &alice, StatusCode::CREATED).await;
    assert!(
        text_at(&ts, &format!("{free}/Sub.md"), &alice)
            .await
            .contains("sub")
    );
    ts.teardown().await;
}

/// A note moved onto `Handbook.md` takes the name of `Handbook/` too, so a lock there stops
/// it, though the folder is empty or not even shown.
#[tokio::test]
async fn dav_vault_r3_note_moved_onto_a_page_meets_the_locks_of_its_folder() {
    let ts = Setup::native().start().await.init_basic().await;
    let (wiki, alice, bob) = shared(&ts, "wikis", "Shared").await;
    let (note, folder) = (format!("{wiki}/Note.md"), format!("{wiki}/Handbook"));
    let page = format!("{folder}.md");
    check(&ts, "PUT", &note, &alice, b"note\n", StatusCode::CREATED).await;
    check(
        &ts,
        "PUT",
        &page,
        &alice,
        b"handbook\n",
        StatusCode::CREATED,
    )
    .await;

    // The page has no folder yet, but a client may lock what it is about to write there.
    let below = format!("{folder}/New.md");
    let bobs = lock(&ts, &below, &bob).await;
    mv_past_lock(&ts, &note, &page, &alice, &below).await;
    unlock(&ts, &below, &bob, &bobs).await;

    check(&ts, "MKCOL", &folder, &alice, &[], StatusCode::CREATED).await;
    let bobs = lock(&ts, &folder, &bob).await;
    mv_past_lock(&ts, &note, &page, &alice, &folder).await;
    assert!(text_at(&ts, &page, &alice).await.contains("handbook"));
    assert!(text_at(&ts, &note, &alice).await.contains("note"));
    unlock(&ts, &folder, &bob, &bobs).await;

    mv(&ts, &note, &page, &alice, StatusCode::NO_CONTENT).await;
    assert!(text_at(&ts, &page, &alice).await.contains("note"));
    ts.teardown().await;
}

/// A page is given its first child, and that a lock, at any time, so what is in the way of
/// trashing or moving the page does not depend on the folder being shown.
#[tokio::test]
async fn dav_vault_r3_lock_below_a_page_without_a_folder_keeps_the_page() {
    let ts = Setup::native().start().await.init_basic().await;
    let (wiki, alice, bob) = shared(&ts, "wikis", "Shared").await;
    let (page, below) = (format!("{wiki}/Guide.md"), format!("{wiki}/Guide/New.md"));
    check(&ts, "PUT", &page, &alice, b"guide\n", StatusCode::CREATED).await;
    let bobs = lock(&ts, &below, &bob).await;

    let refused = send_hdr(&ts, "DELETE", &page, &alice, &[], &[]).await;
    assert_locked(&refused, "DELETE", &below);
    let renamed = format!("{wiki}/Manual.md");
    mv_past_lock(&ts, &page, &renamed, &alice, &below).await;
    assert!(text_at(&ts, &page, &alice).await.contains("guide"));

    unlock(&ts, &below, &bob, &bobs).await;
    check(&ts, "DELETE", &page, &alice, &[], StatusCode::NO_CONTENT).await;
    ts.teardown().await;
}

/// Front matter with a new `title:` renames the page, and with it the folder: what a `MOVE`
/// may not do past a lock, neither may a `PUT` nor an editor's atomic save.
#[tokio::test]
async fn dav_vault_r3_title_in_front_matter_does_not_rename_a_page_past_a_lock() {
    let ts = Setup::native().start().await.init_basic().await;
    let (wiki, alice, bob) = shared(&ts, "wikis", "Shared").await;
    let (folder, page) = (format!("{wiki}/Guide"), format!("{wiki}/Guide.md"));
    let below = format!("{folder}/Sub.md");
    check(&ts, "MKCOL", &folder, &alice, &[], StatusCode::CREATED).await;
    check(&ts, "PUT", &below, &alice, b"sub\n", StatusCode::CREATED).await;

    let renaming = b"---\ntitle: Manual\n---\nrenamed\n";
    let temporary = format!("{wiki}/.Guide.md.tmp");
    check(
        &ts,
        "PUT",
        &temporary,
        &alice,
        renaming,
        StatusCode::CREATED,
    )
    .await;
    // Below the page as it is called, and at either name it would have.
    for locked in [
        below.clone(),
        format!("{wiki}/Manual.md"),
        format!("{wiki}/Manual/New.md"),
    ] {
        let bobs = lock(&ts, &locked, &bob).await;
        let refused = send_hdr(&ts, "PUT", &page, &alice, &[], renaming).await;
        assert_locked(&refused, "PUT", &locked);
        mv_past_lock(&ts, &temporary, &page, &alice, &locked).await;
        // A `PUT` that leaves the title renames nothing.
        let unchanged = b"---\ntitle: Guide\n---\nkept\n";
        check(&ts, "PUT", &page, &alice, unchanged, StatusCode::NO_CONTENT).await;
        assert!(text_at(&ts, &page, &alice).await.contains("kept"));
        unlock(&ts, &locked, &bob, &bobs).await;
    }

    // The holder of the locks renames the page by submitting their tokens, both ways.
    let done = StatusCode::NO_CONTENT;
    let alices = lock(&ts, &below, &alice).await;
    let submitted = format!("<{below}> ({alices})");
    let holds = [("if", submitted.as_str())];
    check_hdr(&ts, "PUT", &page, &alice, &holds, renaming, done).await;
    let (renamed, moved_along) = (format!("{wiki}/Manual.md"), format!("{wiki}/Manual/Sub.md"));
    assert!(text_at(&ts, &renamed, &bob).await.contains("renamed"));
    assert!(text_at(&ts, &moved_along, &bob).await.contains("sub"));

    let alices = lock(&ts, &moved_along, &alice).await;
    let submitted = format!("<{moved_along}> ({alices})");
    let saved = b"---\ntitle: Handbook\n---\nsaved\n";
    check(&ts, "PUT", &temporary, &alice, saved, done).await;
    let onto = ("destination", renamed.as_str());
    check_hdr(
        &ts,
        "MOVE",
        &temporary,
        &alice,
        &[onto],
        &[],
        StatusCode::LOCKED,
    )
    .await;
    let holds = [onto, ("if", submitted.as_str())];
    check_hdr(&ts, "MOVE", &temporary, &alice, &holds, &[], done).await;
    let handbook = format!("{wiki}/Handbook.md");
    assert!(text_at(&ts, &handbook, &bob).await.contains("saved"));
    ts.teardown().await;
}

/// A new `title:` that is another page's name would list the page there: the next save of
/// `Handbook.md` would be of the page that came first, which is not the one that was read.
#[tokio::test]
async fn dav_vault_r3_title_in_front_matter_does_not_take_the_name_of_another_page() {
    let ts = Setup::native().start().await.init_basic().await;
    let (wiki, alice, _bob) = shared(&ts, "wikis", "Shared").await;
    let at = |name: &str| format!("{wiki}/{name}.md");
    let (guide, handbook) = (at("Guide"), at("Handbook"));
    let (created, done) = (StatusCode::CREATED, StatusCode::NO_CONTENT);
    let taken = StatusCode::CONFLICT;
    check(&ts, "PUT", &guide, &alice, b"guide\n", created).await;
    check(&ts, "PUT", &handbook, &alice, b"handbook\n", created).await;
    // Listed as `Final.md`, and `Draft.md` too for the client that wrote it.
    let titled = b"---\ntitle: Final\n---\nfinal\n";
    check(&ts, "PUT", &at("Draft"), &alice, titled, created).await;

    let temporary = format!("{wiki}/.Guide.md.tmp");
    let to_guide = [("destination", guide.as_str())];
    for title in ["Handbook", "HANDBOOK", "attachments", "Draft"] {
        let renaming = format!("---\ntitle: {title}\n---\nrenamed\n");
        let renaming = renaming.as_bytes();
        check(&ts, "PUT", &guide, &alice, renaming, taken).await;
        // The name is taken whichever version the client read, so this is no `412`.
        let any = [("if-match", "*")];
        check_hdr(&ts, "PUT", &guide, &alice, &any, renaming, taken).await;
        send_hdr(&ts, "PUT", &temporary, &alice, &[], renaming).await;
        check_hdr(&ts, "MOVE", &temporary, &alice, &to_guide, &[], taken).await;
    }
    for (path, text) in [(&guide, "guide"), (&handbook, "handbook")] {
        assert!(text_at(&ts, path, &alice).await.contains(text), "{path}");
    }

    // Titles may repeat all the same, and a page saved as it was read is not renamed.
    for (name, title) in [("New", "Handbook"), ("Blank", "''"), ("Blank2", "''")] {
        let text = format!("---\ntitle: {title}\n---\nsecond\n");
        check(&ts, "PUT", &at(name), &alice, text.as_bytes(), created).await;
    }
    for name in ["Handbook%20%282%29", "page", "page%20%282%29"] {
        let read = text_at(&ts, &at(name), &alice).await;
        assert!(read.contains("second"), "{name}: {read}");
        check(&ts, "PUT", &at(name), &alice, read.as_bytes(), done).await;
    }
    let free = b"---\ntitle: Manual\n---\nrenamed\n";
    check(&ts, "PUT", &guide, &alice, free, done).await;
    assert!(
        text_at(&ts, &at("Manual"), &alice)
            .await
            .contains("renamed")
    );
    ts.teardown().await;
}

/// For the client that wrote it `Draft.md` is the page listed as `Final.md`. A page moved
/// there replaces that one and is listed at `Draft.md`, so a lock at either is in the way.
#[tokio::test]
async fn dav_vault_r3_note_moved_onto_an_alias_meets_the_locks_of_the_name_it_takes() {
    let ts = Setup::native().start().await.init_basic().await;
    let (wiki, alice, bob) = shared(&ts, "wikis", "Shared").await;
    let at = |name: &str| format!("{wiki}/{name}");
    let (note, draft) = (at("Note.md"), at("Draft.md"));
    let created = StatusCode::CREATED;
    check(&ts, "PUT", &note, &alice, b"note\n", created).await;
    let titled = b"---\ntitle: Final\n---\nfinal\n";
    check(&ts, "PUT", &draft, &alice, titled, created).await;

    for name in ["Draft.md", "Draft/New.md", "Final.md", "Final/New.md"] {
        let bobs = lock(&ts, &at(name), &bob).await;
        mv_past_lock(&ts, &note, &draft, &alice, &at(name)).await;
        unlock(&ts, &at(name), &bob, &bobs).await;
    }
    let bobs = lock(&ts, &draft, &bob).await;
    let onto = [("destination", draft.as_str())];
    let refused = send_hdr(&ts, "COPY", &note, &alice, &onto, &[]).await;
    assert_locked(&refused, "COPY", &draft);
    unlock(&ts, &draft, &bob, &bobs).await;

    mv(&ts, &note, &draft, &alice, StatusCode::NO_CONTENT).await;
    assert!(text_at(&ts, &draft, &bob).await.contains("note"));
    check(
        &ts,
        "GET",
        &at("Final.md"),
        &bob,
        &[],
        StatusCode::NOT_FOUND,
    )
    .await;
    ts.teardown().await;
}
