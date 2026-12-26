//! Names of notes: such as differ only in the case of their letters, and the second name an
//! alias gives a note. A `PUT` of `Untitled.md` to a board is listed as `1-Untitled.md`, and
//! is `Untitled.md` too for the client that wrote it.

use reqwest::StatusCode;

use super::locks::{lock, shared, unlock};
use super::moves::{editor, text_at};
use super::{mv, new_container};
use crate::common::{Setup, TestServer};
use crate::dav_vault_helpers::{LOCK_XML, PROPPATCH_XML, check, check_hdr, enc, propfind, send};

/// Whether a `PROPFIND` of `folder` lists the note or folder `name`.
async fn is_listed(ts: &TestServer, folder: &str, name: &str, tok: &str) -> bool {
    let listed = propfind(ts, folder, tok, "1").await.text();
    ["", "/"]
        .iter()
        .any(|end| listed.contains(&format!("/{}{end}</D:href>", enc(name))))
}

/// The vault gives names out whatever the case of their letters, in every script. What a
/// request asks for is compared the same way: a name that would come out as another is
/// refused where a container is made or renamed, and found again where a note is.
#[tokio::test]
async fn dav_vault_r3_names_collide_whatever_the_case_of_letters_outside_ascii() {
    let ts = Setup::native().start().await.init_basic().await;
    let (base, tok) = editor(&ts).await;
    let folder = |name: &str| format!("{base}/{}", enc(name));
    check(
        &ts,
        "MKCOL",
        &folder("Проект"),
        &tok,
        &[],
        StatusCode::CREATED,
    )
    .await;
    let exists = StatusCode::METHOD_NOT_ALLOWED;
    check(&ts, "MKCOL", &folder("проект"), &tok, &[], exists).await;
    new_container(&ts, "wikis", "Other").await;
    let taken = StatusCode::PRECONDITION_FAILED;
    mv(&ts, &folder("Other"), &folder("ПРОЕКТ"), &tok, taken).await;
    // A container is not in the way of its own name.
    mv(
        &ts,
        &folder("Проект"),
        &folder("проект"),
        &tok,
        StatusCode::CREATED,
    )
    .await;

    let first = format!("{}/{}", folder("проект"), enc("План.md"));
    let second = format!("{}/{}", folder("проект"), enc("план.md"));
    check(&ts, "PUT", &first, &tok, b"first\n", StatusCode::CREATED).await;
    check(&ts, "PUT", &second, &tok, b"second\n", StatusCode::CREATED).await;
    // The second is listed under a name of its own; its writer finds it where it was put.
    assert!(text_at(&ts, &second, &tok).await.contains("second"));
    check(
        &ts,
        "PUT",
        &second,
        &tok,
        b"second v2\n",
        StatusCode::NO_CONTENT,
    )
    .await;
    assert!(text_at(&ts, &second, &tok).await.contains("second v2"));
    assert!(text_at(&ts, &first, &tok).await.contains("first"));
    ts.teardown().await;
}

/// Within a container a name that is another's but for the case of its letters is refused
/// where it is asked for: the item would be listed as `план (2)`.
#[tokio::test]
async fn dav_vault_r3_moves_copies_and_folders_do_not_take_a_name_that_differs_in_case() {
    let ts = Setup::native().start().await.init_basic().await;
    let (base, tok) = editor(&ts).await;
    new_container(&ts, "wikis", "Names").await;
    new_container(&ts, "wikis", "Other").await;
    let wiki = format!("{base}/Names");
    let at = |name: &str| format!("{wiki}/{}", enc(name));
    let (page, note, folder) = (at("План.md"), at("Note.md"), at("Guide"));
    check(&ts, "PUT", &page, &tok, b"plan\n", StatusCode::CREATED).await;
    check(&ts, "PUT", &note, &tok, b"note\n", StatusCode::CREATED).await;
    check(&ts, "MKCOL", &folder, &tok, &[], StatusCode::CREATED).await;
    let elsewhere = format!("{base}/Other/Note.md");
    check(&ts, "PUT", &elsewhere, &tok, b"note\n", StatusCode::CREATED).await;

    let taken = StatusCode::CONFLICT;
    let copied = [at("план.md"), at("GUIDE.md"), at("Attachments.md")];
    for dst in &copied {
        let to_dst = [("destination", dst.as_str())];
        mv(&ts, &note, dst, &tok, taken).await;
        mv(&ts, &elsewhere, dst, &tok, taken).await;
        check_hdr(&ts, "COPY", &note, &tok, &to_dst, &[], taken).await;
        check_hdr(&ts, "COPY", &elsewhere, &tok, &to_dst, &[], taken).await;
    }
    mv(&ts, &folder, &at("план"), &tok, taken).await;
    let exists = StatusCode::METHOD_NOT_ALLOWED;
    for name in ["план", "guide", "Attachments"] {
        check(&ts, "MKCOL", &at(name), &tok, &[], exists).await;
    }
    assert!(text_at(&ts, &page, &tok).await.contains("plan"));
    assert!(
        is_listed(&ts, &wiki, "Note.md", &tok).await,
        "Note.md stays"
    );

    // The page's own name gives it its folder, and a new case of that is no other's.
    check(&ts, "MKCOL", &at("План"), &tok, &[], StatusCode::CREATED).await;
    check(&ts, "MKCOL", &at("план"), &tok, &[], exists).await;
    mv(&ts, &page, &at("план.md"), &tok, StatusCode::CREATED).await;
    assert!(is_listed(&ts, &wiki, "план.md", &tok).await, "renamed");
    mv(&ts, &at("план"), &at("ПЛАН"), &tok, StatusCode::CREATED).await;
    assert!(
        is_listed(&ts, &wiki, "ПЛАН.md", &tok).await,
        "renamed by its folder"
    );
    ts.teardown().await;
}

/// The listing rewrites some names: `#` and `%` to `_`, no blanks in front, 80 characters.
/// A name that comes out as another item's is refused like that name itself. The page that
/// comes first would be listed by it, and the next save there would be of the wrong page.
#[tokio::test]
async fn dav_vault_r3_names_the_listing_rewrites_to_that_of_another_are_refused() {
    let ts = Setup::native().start().await.init_basic().await;
    let (base, tok) = editor(&ts).await;
    new_container(&ts, "wikis", "Names").await;
    new_container(&ts, "wikis", "Other").await;
    let wiki = format!("{base}/Names");
    let at = |name: &str| format!("{wiki}/{}", enc(name));
    let (long, longer) = ("n".repeat(80), "n".repeat(90));
    let (guide, folder) = (at("Guide.md"), at("Guide"));
    let (created, taken) = (StatusCode::CREATED, StatusCode::CONFLICT);
    // `Guide` comes before the pages whose names it is moved to.
    check(&ts, "PUT", &guide, &tok, b"guide\n", created).await;
    check(&ts, "MKCOL", &folder, &tok, &[], created).await;
    for name in ["Handbook_1.md", &format!("{long}.md")] {
        check(&ts, "PUT", &at(name), &tok, b"another\n", created).await;
    }
    // Listed as `Final.md`, and `Draft.md` too for the client that wrote it.
    let titled = b"---\ntitle: Final\n---\nfinal\n";
    check(&ts, "PUT", &at("Draft.md"), &tok, titled, created).await;
    let elsewhere = format!("{base}/Other/Note.md");
    check(&ts, "PUT", &elsewhere, &tok, b"note\n", created).await;

    for name in ["Handbook#1", "Handbook%1", " Handbook_1", &longer, " Draft"] {
        let dst = at(&format!("{name}.md"));
        let to_dst = [("destination", dst.as_str())];
        mv(&ts, &guide, &dst, &tok, taken).await;
        mv(&ts, &folder, &at(name), &tok, taken).await;
        mv(&ts, &elsewhere, &dst, &tok, taken).await;
        check_hdr(&ts, "COPY", &guide, &tok, &to_dst, &[], taken).await;
        check_hdr(&ts, "COPY", &elsewhere, &tok, &to_dst, &[], taken).await;
    }
    for (name, text) in [("Guide.md", "guide"), ("Handbook_1.md", "another")] {
        assert!(text_at(&ts, &at(name), &tok).await.contains(text), "{name}");
    }

    // A name rewritten to a free one is given, and one that is there is replaced.
    mv(&ts, &guide, &at("Manual#1.md"), &tok, created).await;
    assert!(is_listed(&ts, &wiki, "Manual_1.md", &tok).await, "renamed");
    mv(&ts, &at("Manual_1"), &at("Manual%1"), &tok, created).await;
    assert!(is_listed(&ts, &wiki, "Manual_1", &tok).await, "its own");
    let replaced = StatusCode::NO_CONTENT;
    mv(&ts, &at("Final.md"), &at("Handbook_1.md"), &tok, replaced).await;
    assert!(
        text_at(&ts, &at("Handbook_1.md"), &tok)
            .await
            .contains("final")
    );
    ts.teardown().await;
}

/// The number that tells a page from another of its title is no part of the title. A page
/// moved to another folder by the name it is listed at is listed so there too.
#[tokio::test]
async fn dav_vault_r3_numbered_name_is_kept_in_another_folder() {
    let ts = Setup::native().start().await.init_basic().await;
    let (base, tok) = editor(&ts).await;
    new_container(&ts, "wikis", "Names").await;
    let at = |name: &str| format!("{base}/Names/{}", enc(name));
    let created = StatusCode::CREATED;
    check(&ts, "MKCOL", &at("Sub"), &tok, &[], created).await;
    let below = format!("{}/Twin.md", at("Sub"));
    for (path, text) in [(&at("Twin.md"), "one"), (&below, "below")] {
        check(&ts, "PUT", path, &tok, text.as_bytes(), created).await;
    }
    let second = b"---\ntitle: Twin\n---\ntwo\n";
    check(&ts, "PUT", &at("Second.md"), &tok, second, created).await;

    let moved = format!("{}/{}", at("Sub"), enc("Twin (2).md"));
    mv(&ts, &at("Twin (2).md"), &moved, &tok, created).await;
    assert!(text_at(&ts, &moved, &tok).await.contains("two"));
    assert!(text_at(&ts, &below, &tok).await.contains("below"));
    ts.teardown().await;
}

/// An entry of a journal is listed by its moment and its title, so a new title may give it
/// the name of another entry of the same minute; units and chapters are named as pages are.
#[tokio::test]
async fn dav_vault_r3_entries_and_units_do_not_take_a_rewritten_name() {
    let ts = Setup::native().start().await.init_basic().await;
    let (base, tok) = editor(&ts).await;
    new_container(&ts, "journals", "Journal").await;
    new_container(&ts, "courses", "Course").await;
    let (created, taken) = (StatusCode::CREATED, StatusCode::CONFLICT);
    let entry = |name: &str| format!("{base}/Journal/{name}");
    let (first, second) = (
        entry("2026-12-18-0900-First.md"),
        entry("2026-12-18-0900-Second.md"),
    );
    for path in [&first, &second] {
        check(&ts, "PUT", path, &tok, b"entry\n", created).await;
    }
    mv(&ts, &first, &entry("Second.md"), &tok, taken).await;
    mv(&ts, &first, &entry("Third.md"), &tok, created).await;
    let third = "2026-12-18-0900-Third.md";
    assert!(is_listed(&ts, &entry(""), third, &tok).await, "renamed");

    let at = |name: &str| format!("{base}/Course/{}", enc(name));
    for unit in ["Unit.md", "Unit_1.md"] {
        check(&ts, "PUT", &at(unit), &tok, b"unit\n", created).await;
    }
    for chapter in ["Part", "Part_1"] {
        check(&ts, "MKCOL", &at(chapter), &tok, &[], created).await;
    }
    mv(&ts, &at("Unit.md"), &at("Unit#1.md"), &tok, taken).await;
    mv(&ts, &at("Part"), &at("Part#1"), &tok, taken).await;
    ts.teardown().await;
}

/// A chapter of a course is a folder without a note, so it is in the way of a chapter, and
/// not of a unit of its name.
#[tokio::test]
async fn dav_vault_r3_chapter_does_not_take_the_name_of_another_in_another_case() {
    let ts = Setup::native().start().await.init_basic().await;
    let (base, tok) = editor(&ts).await;
    new_container(&ts, "courses", "Course").await;
    let at = |name: &str| format!("{base}/Course/{}", enc(name));
    let created = StatusCode::CREATED;
    check(&ts, "MKCOL", &at("Введение"), &tok, &[], created).await;
    check(&ts, "MKCOL", &at("Outro"), &tok, &[], created).await;

    let exists = StatusCode::METHOD_NOT_ALLOWED;
    check(&ts, "MKCOL", &at("введение"), &tok, &[], exists).await;
    let (outro, taken) = (at("Outro"), StatusCode::CONFLICT);
    mv(&ts, &outro, &at("введение"), &tok, taken).await;
    check(&ts, "PUT", &at("Введение.md"), &tok, b"unit\n", created).await;
    mv(&ts, &outro, &at("OUTRO"), &tok, created).await;
    assert!(is_listed(&ts, &at(""), "OUTRO", &tok).await, "renamed");
    ts.teardown().await;
}

/// The name a client wrote a note under and the one it is listed at are one lock, whichever
/// of them the lock is taken by and whichever the write comes by.
#[tokio::test]
async fn dav_vault_r3_note_has_one_lock_under_its_two_names() {
    let ts = Setup::native().start().await.init_basic().await;
    let (board, alice, bob) = shared(&ts, "boards", "Shared").await;
    let (alias, listed) = (
        format!("{board}/Untitled.md"),
        format!("{board}/1-Untitled.md"),
    );
    check(&ts, "PUT", &alias, &alice, b"v1\n", StatusCode::CREATED).await;
    assert!(is_listed(&ts, &board, "1-Untitled.md", &bob).await);
    let moved = format!("{board}/Moved.md");
    let added = format!("{board}/Other.md");
    check(&ts, "PUT", &added, &bob, b"other\n", StatusCode::CREATED).await;
    let other = format!("{board}/2-Other.md");

    // Taken at the listed name, met at the alias; then the other way round.
    let locked = StatusCode::LOCKED;
    for (holder, at, writer, by) in [
        (&bob, &listed, &alice, &alias),
        (&alice, &alias, &bob, &listed),
    ] {
        let token = lock(&ts, at, holder).await;
        check(&ts, "PUT", by, writer, b"v2\n", locked).await;
        check(&ts, "DELETE", by, writer, &[], locked).await;
        check(&ts, "LOCK", by, writer, LOCK_XML, locked).await;
        check(&ts, "PROPPATCH", by, writer, PROPPATCH_XML, locked).await;
        mv(&ts, by, &moved, writer, locked).await;
        let onto = [("destination", by.as_str())];
        check_hdr(&ts, "COPY", &other, writer, &onto, &[], locked).await;
        let discovered = propfind(&ts, by, writer, "0").await.text();
        assert!(
            discovered.contains("<D:activelock>"),
            "{by} shows the lock: {discovered}"
        );
        unlock(&ts, at, holder, &token).await;
    }

    // The holder may use either name, for the write, the token and giving the lock back.
    let token = lock(&ts, &alias, &alice).await;
    check(&ts, "PUT", &listed, &alice, b"v2\n", locked).await;
    let done = StatusCode::NO_CONTENT;
    for (request, tagged) in [(&listed, &alias), (&alias, &listed)] {
        let submitted = format!("<{tagged}> ({token})");
        let holds = [("if", submitted.as_str())];
        check_hdr(&ts, "PUT", request, &alice, &holds, b"v2\n", done).await;
    }
    unlock(&ts, &listed, &alice, &token).await;
    check(&ts, "PUT", &listed, &bob, b"v3\n", done).await;
    ts.teardown().await;
}

/// A client locks the path it is about to write, writes, and unlocks that path. The note is
/// listed elsewhere from the `PUT` on, and the lock is on it there.
#[tokio::test]
async fn dav_vault_r3_lock_taken_before_a_note_is_written_follows_it_to_where_it_is_listed() {
    let ts = Setup::native().start().await.init_basic().await;
    let (board, alice, bob) = shared(&ts, "boards", "Shared").await;
    let (alias, listed) = (format!("{board}/New.md"), format!("{board}/1-New.md"));
    let token = lock(&ts, &alias, &alice).await;
    let submitted = format!("({token})");
    let holds = [("if", submitted.as_str())];
    let (created, done) = (StatusCode::CREATED, StatusCode::NO_CONTENT);
    check_hdr(&ts, "PUT", &alias, &alice, &holds, b"v1\n", created).await;

    for by_bob in ["PUT", "DELETE"] {
        check(&ts, by_bob, &listed, &bob, b"bob\n", StatusCode::LOCKED).await;
    }
    check(&ts, "PUT", &alias, &alice, b"v2\n", StatusCode::LOCKED).await;
    check_hdr(&ts, "PUT", &alias, &alice, &holds, b"v2\n", done).await;
    let refreshed = [("if", submitted.as_str()), ("timeout", "Second-7200")];
    check_hdr(&ts, "LOCK", &alias, &alice, &refreshed, &[], StatusCode::OK).await;
    unlock(&ts, &alias, &alice, &token).await;
    check(&ts, "PUT", &listed, &bob, b"bob\n", done).await;

    // Trashed by the same name, the note is gone and the lock is still given back by it.
    let token = lock(&ts, &alias, &alice).await;
    let submitted = format!("({token})");
    let holds = [("if", submitted.as_str())];
    check_hdr(&ts, "DELETE", &alias, &alice, &holds, &[], done).await;
    let gone = send(&ts, "GET", &alias, &alice, &[]).await.status;
    assert_eq!(gone, StatusCode::NOT_FOUND, "GET {alias}");
    unlock(&ts, &alias, &alice, &token).await;
    ts.teardown().await;
}
