//! The two names of a Wiki page: `Guide.md`, and `Guide/` for the pages below it, which it
//! has once there are any or `MKCOL` made it. What moves, renames or trashes one does the
//! same to the other.

use reqwest::StatusCode;

use super::locks::shared;
use crate::common::Setup;
use crate::dav_client::DavResp;
use crate::dav_vault_helpers::Mount;

/// A `MOVE` of `src` to `dst`, which must be refused because of a lock on `locked`.
async fn mv_past_lock(dav: Mount<'_>, src: &str, dst: &str, locked: &str) {
    let refused = dav
        .send_hdr("MOVE", src, &[("destination", dst)], &[])
        .await;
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
    let (alice, bob) = (Mount::new(&ts, &alice), Mount::new(&ts, &bob));
    let (guide, handbook) = (format!("{wiki}/Guide"), format!("{wiki}/Handbook"));
    let (sub, page) = (format!("{guide}/Sub.md"), format!("{handbook}.md"));
    alice.check("MKCOL", &guide, &[], StatusCode::CREATED).await;
    alice
        .check("PUT", &sub, b"sub\n", StatusCode::CREATED)
        .await;
    alice
        .check("PUT", &page, b"handbook\n", StatusCode::CREATED)
        .await;

    // The lock of the note is looked at first, though nothing is locked at `Handbook/`.
    let bobs = bob.lock(&page).await;
    mv_past_lock(alice, &guide, &handbook, &page).await;
    bob.unlock(&page, &bobs).await;

    // Without a lock the name is still the other page's, in any case of its letters.
    let handbook_in_capitals = format!("{wiki}/HANDBOOK");
    for taken in [&handbook, &handbook_in_capitals] {
        alice.mv(&guide, taken, StatusCode::CONFLICT).await;
    }
    assert!(alice.text_at(&page).await.contains("handbook"));
    assert!(alice.text_at(&sub).await.contains("sub"));

    // Nor may it be one that only the caller sees there: `Draft.md`, listed by its title.
    let (draft, titled) = (format!("{wiki}/Draft"), b"---\ntitle: Final\n---\nfinal\n");
    let written = format!("{draft}.md");
    alice
        .check("PUT", &written, titled, StatusCode::CREATED)
        .await;
    let listed = format!("{wiki}/Final.md");
    assert!(bob.text_at(&listed).await.contains("final"));
    alice.mv(&guide, &draft, StatusCode::CONFLICT).await;
    assert!(alice.text_at(&written).await.contains("final"));

    let free = format!("{wiki}/Manual");
    alice.mv(&guide, &free, StatusCode::CREATED).await;
    assert!(
        alice
            .text_at(&format!("{free}/Sub.md"))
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
    let (alice, bob) = (Mount::new(&ts, &alice), Mount::new(&ts, &bob));
    let (note, folder) = (format!("{wiki}/Note.md"), format!("{wiki}/Handbook"));
    let page = format!("{folder}.md");
    alice
        .check("PUT", &note, b"note\n", StatusCode::CREATED)
        .await;
    alice
        .check("PUT", &page, b"handbook\n", StatusCode::CREATED)
        .await;

    // The page has no folder yet, but a client may lock what it is about to write there.
    let below = format!("{folder}/New.md");
    let bobs = bob.lock(&below).await;
    mv_past_lock(alice, &note, &page, &below).await;
    bob.unlock(&below, &bobs).await;

    alice
        .check("MKCOL", &folder, &[], StatusCode::CREATED)
        .await;
    let bobs = bob.lock(&folder).await;
    mv_past_lock(alice, &note, &page, &folder).await;
    assert!(alice.text_at(&page).await.contains("handbook"));
    assert!(alice.text_at(&note).await.contains("note"));
    bob.unlock(&folder, &bobs).await;

    alice.mv(&note, &page, StatusCode::NO_CONTENT).await;
    assert!(alice.text_at(&page).await.contains("note"));
    ts.teardown().await;
}

/// A page is given its first child, and that a lock, at any time, so what is in the way of
/// trashing or moving the page does not depend on the folder being shown.
#[tokio::test]
async fn dav_vault_r3_lock_below_a_page_without_a_folder_keeps_the_page() {
    let ts = Setup::native().start().await.init_basic().await;
    let (wiki, alice, bob) = shared(&ts, "wikis", "Shared").await;
    let (alice, bob) = (Mount::new(&ts, &alice), Mount::new(&ts, &bob));
    let (page, below) = (format!("{wiki}/Guide.md"), format!("{wiki}/Guide/New.md"));
    alice
        .check("PUT", &page, b"guide\n", StatusCode::CREATED)
        .await;
    let bobs = bob.lock(&below).await;

    let refused = alice.send_hdr("DELETE", &page, &[], &[]).await;
    assert_locked(&refused, "DELETE", &below);
    let renamed = format!("{wiki}/Manual.md");
    mv_past_lock(alice, &page, &renamed, &below).await;
    assert!(alice.text_at(&page).await.contains("guide"));

    bob.unlock(&below, &bobs).await;
    alice
        .check("DELETE", &page, &[], StatusCode::NO_CONTENT)
        .await;
    ts.teardown().await;
}

/// Front matter with a new `title:` renames the page, and with it the folder: what a `MOVE`
/// may not do past a lock, neither may a `PUT` nor an editor's atomic save.
#[tokio::test]
async fn dav_vault_r3_title_in_front_matter_does_not_rename_a_page_past_a_lock() {
    let ts = Setup::native().start().await.init_basic().await;
    let (wiki, alice, bob) = shared(&ts, "wikis", "Shared").await;
    let (alice, bob) = (Mount::new(&ts, &alice), Mount::new(&ts, &bob));
    let (folder, page) = (format!("{wiki}/Guide"), format!("{wiki}/Guide.md"));
    let below = format!("{folder}/Sub.md");
    alice
        .check("MKCOL", &folder, &[], StatusCode::CREATED)
        .await;
    alice
        .check("PUT", &below, b"sub\n", StatusCode::CREATED)
        .await;

    let renaming = b"---\ntitle: Manual\n---\nrenamed\n";
    let temporary = format!("{wiki}/.Guide.md.tmp");
    alice
        .check("PUT", &temporary, renaming, StatusCode::CREATED)
        .await;
    // Below the page as it is called, and at either name it would have.
    for locked in [
        below.clone(),
        format!("{wiki}/Manual.md"),
        format!("{wiki}/Manual/New.md"),
    ] {
        let bobs = bob.lock(&locked).await;
        let refused = alice.send_hdr("PUT", &page, &[], renaming).await;
        assert_locked(&refused, "PUT", &locked);
        mv_past_lock(alice, &temporary, &page, &locked).await;
        // A `PUT` that leaves the title renames nothing.
        let unchanged = b"---\ntitle: Guide\n---\nkept\n";
        alice
            .check("PUT", &page, unchanged, StatusCode::NO_CONTENT)
            .await;
        assert!(alice.text_at(&page).await.contains("kept"));
        bob.unlock(&locked, &bobs).await;
    }

    // The holder of the locks renames the page by submitting their tokens, both ways.
    let done = StatusCode::NO_CONTENT;
    let alices = alice.lock(&below).await;
    let submitted = format!("<{below}> ({alices})");
    let holds = [("if", submitted.as_str())];
    alice.check_hdr("PUT", &page, &holds, renaming, done).await;
    let (renamed, moved_along) = (format!("{wiki}/Manual.md"), format!("{wiki}/Manual/Sub.md"));
    assert!(bob.text_at(&renamed).await.contains("renamed"));
    assert!(bob.text_at(&moved_along).await.contains("sub"));

    let alices = alice.lock(&moved_along).await;
    let submitted = format!("<{moved_along}> ({alices})");
    let saved = b"---\ntitle: Handbook\n---\nsaved\n";
    alice.check("PUT", &temporary, saved, done).await;
    let onto = ("destination", renamed.as_str());
    alice
        .check_hdr("MOVE", &temporary, &[onto], &[], StatusCode::LOCKED)
        .await;
    let holds = [onto, ("if", submitted.as_str())];
    alice.check_hdr("MOVE", &temporary, &holds, &[], done).await;
    let handbook = format!("{wiki}/Handbook.md");
    assert!(bob.text_at(&handbook).await.contains("saved"));
    ts.teardown().await;
}

/// A new `title:` that is another page's name would list the page there: the next save of
/// `Handbook.md` would be of the page that came first, which is not the one that was read.
#[tokio::test]
async fn dav_vault_r3_title_in_front_matter_does_not_take_the_name_of_another_page() {
    let ts = Setup::native().start().await.init_basic().await;
    let (wiki, alice, _bob) = shared(&ts, "wikis", "Shared").await;
    let alice = Mount::new(&ts, &alice);
    let at = |name: &str| format!("{wiki}/{name}.md");
    let (guide, handbook) = (at("Guide"), at("Handbook"));
    let (created, done) = (StatusCode::CREATED, StatusCode::NO_CONTENT);
    let taken = StatusCode::CONFLICT;
    alice.check("PUT", &guide, b"guide\n", created).await;
    alice.check("PUT", &handbook, b"handbook\n", created).await;
    // Listed as `Final.md`, and `Draft.md` too for the client that wrote it.
    let titled = b"---\ntitle: Final\n---\nfinal\n";
    alice.check("PUT", &at("Draft"), titled, created).await;

    let temporary = format!("{wiki}/.Guide.md.tmp");
    let to_guide = [("destination", guide.as_str())];
    for title in ["Handbook", "HANDBOOK", "attachments", "Draft"] {
        let renaming = format!("---\ntitle: {title}\n---\nrenamed\n");
        let renaming = renaming.as_bytes();
        alice.check("PUT", &guide, renaming, taken).await;
        // The name is taken whichever version the client read, so this is no `412`.
        let any = [("if-match", "*")];
        alice.check_hdr("PUT", &guide, &any, renaming, taken).await;
        let put = alice.send("PUT", &temporary, renaming).await;
        assert!(
            put.status.is_success(),
            "PUT {temporary} ({title}): {}",
            put.text()
        );
        alice
            .check_hdr("MOVE", &temporary, &to_guide, &[], taken)
            .await;
    }
    for (path, text) in [(&guide, "guide"), (&handbook, "handbook")] {
        assert!(alice.text_at(path).await.contains(text), "{path}");
    }

    // Titles may repeat all the same, and a page saved as it was read is not renamed.
    for (name, title) in [("New", "Handbook"), ("Blank", "''"), ("Blank2", "''")] {
        let text = format!("---\ntitle: {title}\n---\nsecond\n");
        alice
            .check("PUT", &at(name), text.as_bytes(), created)
            .await;
    }
    for name in ["Handbook%20%282%29", "page", "page%20%282%29"] {
        let read = alice.text_at(&at(name)).await;
        assert!(read.contains("second"), "{name}: {read}");
        alice.check("PUT", &at(name), read.as_bytes(), done).await;
    }
    let free = b"---\ntitle: Manual\n---\nrenamed\n";
    alice.check("PUT", &guide, free, done).await;
    assert!(alice.text_at(&at("Manual")).await.contains("renamed"));
    ts.teardown().await;
}

/// For the client that wrote it `Draft.md` is the page listed as `Final.md`. A page moved
/// there replaces that one and is listed at `Draft.md`, so a lock at either is in the way.
#[tokio::test]
async fn dav_vault_r3_note_moved_onto_an_alias_meets_the_locks_of_the_name_it_takes() {
    let ts = Setup::native().start().await.init_basic().await;
    let (wiki, alice, bob) = shared(&ts, "wikis", "Shared").await;
    let (alice, bob) = (Mount::new(&ts, &alice), Mount::new(&ts, &bob));
    let at = |name: &str| format!("{wiki}/{name}");
    let (note, draft) = (at("Note.md"), at("Draft.md"));
    let created = StatusCode::CREATED;
    alice.check("PUT", &note, b"note\n", created).await;
    let titled = b"---\ntitle: Final\n---\nfinal\n";
    alice.check("PUT", &draft, titled, created).await;

    for name in ["Draft.md", "Draft/New.md", "Final.md", "Final/New.md"] {
        let bobs = bob.lock(&at(name)).await;
        mv_past_lock(alice, &note, &draft, &at(name)).await;
        bob.unlock(&at(name), &bobs).await;
    }
    let bobs = bob.lock(&draft).await;
    let onto = [("destination", draft.as_str())];
    let refused = alice.send_hdr("COPY", &note, &onto, &[]).await;
    assert_locked(&refused, "COPY", &draft);
    bob.unlock(&draft, &bobs).await;

    alice.mv(&note, &draft, StatusCode::NO_CONTENT).await;
    assert!(bob.text_at(&draft).await.contains("note"));
    bob.check("GET", &at("Final.md"), &[], StatusCode::NOT_FOUND)
        .await;
    ts.teardown().await;
}
