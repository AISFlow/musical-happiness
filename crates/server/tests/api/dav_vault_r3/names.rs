//! Names of notes: such as differ only in the case of their letters, and the second name an
//! alias gives a note. A `PUT` of `Untitled.md` to a board is listed as `1-Untitled.md`, and
//! is `Untitled.md` too for the client that wrote it.

use reqwest::StatusCode;

use super::locks::shared;
use super::moves::editor;
use crate::common::Setup;
use crate::dav_vault_helpers::{LOCK_XML, Mount, PROPPATCH_XML, enc, private};

/// Whether a `PROPFIND` of `folder` lists the note or folder `name`.
async fn is_listed(dav: Mount<'_>, folder: &str, name: &str) -> bool {
    let listed = dav.propfind(folder, "1").await.text();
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
    let dav = Mount::new(&ts, &tok);
    let folder = |name: &str| format!("{base}/{}", enc(name));
    dav.check("MKCOL", &folder("Проект"), &[], StatusCode::CREATED)
        .await;
    let exists = StatusCode::METHOD_NOT_ALLOWED;
    dav.check("MKCOL", &folder("проект"), &[], exists).await;
    private(&ts, "wikis", "Other").await;
    let taken = StatusCode::PRECONDITION_FAILED;
    dav.mv(&folder("Other"), &folder("ПРОЕКТ"), taken).await;
    // A container is not in the way of its own name.
    dav.mv(&folder("Проект"), &folder("проект"), StatusCode::CREATED)
        .await;

    let first = format!("{}/{}", folder("проект"), enc("План.md"));
    let second = format!("{}/{}", folder("проект"), enc("план.md"));
    dav.check("PUT", &first, b"first\n", StatusCode::CREATED)
        .await;
    dav.check("PUT", &second, b"second\n", StatusCode::CREATED)
        .await;
    // The second is listed under a name of its own; its writer finds it where it was put.
    assert!(dav.text_at(&second).await.contains("second"));
    dav.check("PUT", &second, b"second v2\n", StatusCode::NO_CONTENT)
        .await;
    assert!(dav.text_at(&second).await.contains("second v2"));
    assert!(dav.text_at(&first).await.contains("first"));
    ts.teardown().await;
}

/// Within a container a name that is another's but for the case of its letters is refused
/// where it is asked for: the item would be listed as `план (2)`.
#[tokio::test]
async fn dav_vault_r3_moves_copies_and_folders_do_not_take_a_name_that_differs_in_case() {
    let ts = Setup::native().start().await.init_basic().await;
    let (base, tok) = editor(&ts).await;
    let dav = Mount::new(&ts, &tok);
    private(&ts, "wikis", "Names").await;
    private(&ts, "wikis", "Other").await;
    let wiki = format!("{base}/Names");
    let at = |name: &str| format!("{wiki}/{}", enc(name));
    let (page, note, folder) = (at("План.md"), at("Note.md"), at("Guide"));
    dav.check("PUT", &page, b"plan\n", StatusCode::CREATED)
        .await;
    dav.check("PUT", &note, b"note\n", StatusCode::CREATED)
        .await;
    dav.check("MKCOL", &folder, &[], StatusCode::CREATED).await;
    let elsewhere = format!("{base}/Other/Note.md");
    dav.check("PUT", &elsewhere, b"note\n", StatusCode::CREATED)
        .await;

    let taken = StatusCode::CONFLICT;
    let copied = [at("план.md"), at("GUIDE.md"), at("Attachments.md")];
    for dst in &copied {
        let to_dst = [("destination", dst.as_str())];
        dav.mv(&note, dst, taken).await;
        dav.mv(&elsewhere, dst, taken).await;
        dav.check_hdr("COPY", &note, &to_dst, &[], taken).await;
        dav.check_hdr("COPY", &elsewhere, &to_dst, &[], taken).await;
    }
    dav.mv(&folder, &at("план"), taken).await;
    let exists = StatusCode::METHOD_NOT_ALLOWED;
    for name in ["план", "guide", "Attachments"] {
        dav.check("MKCOL", &at(name), &[], exists).await;
    }
    assert!(dav.text_at(&page).await.contains("plan"));
    assert!(is_listed(dav, &wiki, "Note.md").await, "Note.md stays");

    // The page's own name gives it its folder, and a new case of that is no other's.
    dav.check("MKCOL", &at("План"), &[], StatusCode::CREATED)
        .await;
    dav.check("MKCOL", &at("план"), &[], exists).await;
    dav.mv(&page, &at("план.md"), StatusCode::CREATED).await;
    assert!(is_listed(dav, &wiki, "план.md").await, "renamed");
    dav.mv(&at("план"), &at("ПЛАН"), StatusCode::CREATED).await;
    assert!(
        is_listed(dav, &wiki, "ПЛАН.md").await,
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
    let dav = Mount::new(&ts, &tok);
    private(&ts, "wikis", "Names").await;
    private(&ts, "wikis", "Other").await;
    let wiki = format!("{base}/Names");
    let at = |name: &str| format!("{wiki}/{}", enc(name));
    let (long, longer) = ("n".repeat(80), "n".repeat(90));
    let (guide, folder) = (at("Guide.md"), at("Guide"));
    let (created, taken) = (StatusCode::CREATED, StatusCode::CONFLICT);
    // `Guide` comes before the pages whose names it is moved to.
    dav.check("PUT", &guide, b"guide\n", created).await;
    dav.check("MKCOL", &folder, &[], created).await;
    for name in ["Handbook_1.md", &format!("{long}.md")] {
        dav.check("PUT", &at(name), b"another\n", created).await;
    }
    // Listed as `Final.md`, and `Draft.md` too for the client that wrote it.
    let titled = b"---\ntitle: Final\n---\nfinal\n";
    dav.check("PUT", &at("Draft.md"), titled, created).await;
    let elsewhere = format!("{base}/Other/Note.md");
    dav.check("PUT", &elsewhere, b"note\n", created).await;

    for name in ["Handbook#1", "Handbook%1", " Handbook_1", &longer, " Draft"] {
        let dst = at(&format!("{name}.md"));
        let to_dst = [("destination", dst.as_str())];
        dav.mv(&guide, &dst, taken).await;
        dav.mv(&folder, &at(name), taken).await;
        dav.mv(&elsewhere, &dst, taken).await;
        dav.check_hdr("COPY", &guide, &to_dst, &[], taken).await;
        dav.check_hdr("COPY", &elsewhere, &to_dst, &[], taken).await;
    }
    for (name, text) in [("Guide.md", "guide"), ("Handbook_1.md", "another")] {
        assert!(dav.text_at(&at(name)).await.contains(text), "{name}");
    }

    // A name rewritten to a free one is given, and one that is there is replaced.
    dav.mv(&guide, &at("Manual#1.md"), created).await;
    assert!(is_listed(dav, &wiki, "Manual_1.md").await, "renamed");
    dav.mv(&at("Manual_1"), &at("Manual%1"), created).await;
    assert!(is_listed(dav, &wiki, "Manual_1").await, "its own");
    let replaced = StatusCode::NO_CONTENT;
    dav.mv(&at("Final.md"), &at("Handbook_1.md"), replaced)
        .await;
    assert!(dav.text_at(&at("Handbook_1.md")).await.contains("final"));
    ts.teardown().await;
}

/// The number that tells a page from another of its title is no part of the title. A page
/// moved to another folder by the name it is listed at is listed so there too.
#[tokio::test]
async fn dav_vault_r3_numbered_name_is_kept_in_another_folder() {
    let ts = Setup::native().start().await.init_basic().await;
    let (base, tok) = editor(&ts).await;
    let dav = Mount::new(&ts, &tok);
    private(&ts, "wikis", "Names").await;
    let at = |name: &str| format!("{base}/Names/{}", enc(name));
    let created = StatusCode::CREATED;
    dav.check("MKCOL", &at("Sub"), &[], created).await;
    let below = format!("{}/Twin.md", at("Sub"));
    for (path, text) in [(&at("Twin.md"), "one"), (&below, "below")] {
        dav.check("PUT", path, text.as_bytes(), created).await;
    }
    let second = b"---\ntitle: Twin\n---\ntwo\n";
    dav.check("PUT", &at("Second.md"), second, created).await;

    let moved = format!("{}/{}", at("Sub"), enc("Twin (2).md"));
    dav.mv(&at("Twin (2).md"), &moved, created).await;
    assert!(dav.text_at(&moved).await.contains("two"));
    assert!(dav.text_at(&below).await.contains("below"));
    ts.teardown().await;
}

/// An entry of a journal is listed by its moment and its title, so a new title may give it
/// the name of another entry of the same minute; units and chapters are named as pages are.
#[tokio::test]
async fn dav_vault_r3_entries_and_units_do_not_take_a_rewritten_name() {
    let ts = Setup::native().start().await.init_basic().await;
    let (base, tok) = editor(&ts).await;
    let dav = Mount::new(&ts, &tok);
    private(&ts, "journals", "Journal").await;
    private(&ts, "courses", "Course").await;
    let (created, taken) = (StatusCode::CREATED, StatusCode::CONFLICT);
    let entry = |name: &str| format!("{base}/Journal/{name}");
    let (first, second) = (
        entry("2026-12-18-0900-First.md"),
        entry("2026-12-18-0900-Second.md"),
    );
    for path in [&first, &second] {
        dav.check("PUT", path, b"entry\n", created).await;
    }
    dav.mv(&first, &entry("Second.md"), taken).await;
    dav.mv(&first, &entry("Third.md"), created).await;
    let third = "2026-12-18-0900-Third.md";
    assert!(is_listed(dav, &entry(""), third).await, "renamed");

    let at = |name: &str| format!("{base}/Course/{}", enc(name));
    for unit in ["Unit.md", "Unit_1.md"] {
        dav.check("PUT", &at(unit), b"unit\n", created).await;
    }
    for chapter in ["Part", "Part_1"] {
        dav.check("MKCOL", &at(chapter), &[], created).await;
    }
    dav.mv(&at("Unit.md"), &at("Unit#1.md"), taken).await;
    dav.mv(&at("Part"), &at("Part#1"), taken).await;
    ts.teardown().await;
}

/// A chapter of a course is a folder without a note, so it is in the way of a chapter, and
/// not of a unit of its name.
#[tokio::test]
async fn dav_vault_r3_chapter_does_not_take_the_name_of_another_in_another_case() {
    let ts = Setup::native().start().await.init_basic().await;
    let (base, tok) = editor(&ts).await;
    let dav = Mount::new(&ts, &tok);
    private(&ts, "courses", "Course").await;
    let at = |name: &str| format!("{base}/Course/{}", enc(name));
    let created = StatusCode::CREATED;
    dav.check("MKCOL", &at("Введение"), &[], created).await;
    dav.check("MKCOL", &at("Outro"), &[], created).await;

    let exists = StatusCode::METHOD_NOT_ALLOWED;
    dav.check("MKCOL", &at("введение"), &[], exists).await;
    let (outro, taken) = (at("Outro"), StatusCode::CONFLICT);
    dav.mv(&outro, &at("введение"), taken).await;
    dav.check("PUT", &at("Введение.md"), b"unit\n", created)
        .await;
    dav.mv(&outro, &at("OUTRO"), created).await;
    assert!(is_listed(dav, &at(""), "OUTRO").await, "renamed");
    ts.teardown().await;
}

/// The name a client wrote a note under and the one it is listed at are one lock, whichever
/// of them the lock is taken by and whichever the write comes by.
#[tokio::test]
async fn dav_vault_r3_note_has_one_lock_under_its_two_names() {
    let ts = Setup::native().start().await.init_basic().await;
    let (board, alice, bob) = shared(&ts, "boards", "Shared").await;
    let (alice, bob) = (Mount::new(&ts, &alice), Mount::new(&ts, &bob));
    let (alias, listed) = (
        format!("{board}/Untitled.md"),
        format!("{board}/1-Untitled.md"),
    );
    alice
        .check("PUT", &alias, b"v1\n", StatusCode::CREATED)
        .await;
    assert!(is_listed(bob, &board, "1-Untitled.md").await);
    let moved = format!("{board}/Moved.md");
    let added = format!("{board}/Other.md");
    bob.check("PUT", &added, b"other\n", StatusCode::CREATED)
        .await;
    let other = format!("{board}/2-Other.md");

    // Taken at the listed name, met at the alias; then the other way round.
    let locked = StatusCode::LOCKED;
    for (holder, at, writer, by) in [(bob, &listed, alice, &alias), (alice, &alias, bob, &listed)] {
        let token = holder.lock(at).await;
        writer.check("PUT", by, b"v2\n", locked).await;
        writer.check("DELETE", by, &[], locked).await;
        writer.check("LOCK", by, LOCK_XML, locked).await;
        writer.check("PROPPATCH", by, PROPPATCH_XML, locked).await;
        writer.mv(by, &moved, locked).await;
        let onto = [("destination", by.as_str())];
        writer.check_hdr("COPY", &other, &onto, &[], locked).await;
        let discovered = writer.propfind(by, "0").await.text();
        assert!(
            discovered.contains("<D:activelock>"),
            "{by} shows the lock: {discovered}"
        );
        holder.unlock(at, &token).await;
    }

    // The holder may use either name, for the write, the token and giving the lock back.
    let token = alice.lock(&alias).await;
    alice.check("PUT", &listed, b"v2\n", locked).await;
    let done = StatusCode::NO_CONTENT;
    for (request, tagged) in [(&listed, &alias), (&alias, &listed)] {
        let submitted = format!("<{tagged}> ({token})");
        let holds = [("if", submitted.as_str())];
        alice.check_hdr("PUT", request, &holds, b"v2\n", done).await;
    }
    alice.unlock(&listed, &token).await;
    bob.check("PUT", &listed, b"v3\n", done).await;
    ts.teardown().await;
}

/// A client locks the path it is about to write, writes, and unlocks that path. The note is
/// listed elsewhere from the `PUT` on, and the lock is on it there.
#[tokio::test]
async fn dav_vault_r3_lock_taken_before_a_note_is_written_follows_it_to_where_it_is_listed() {
    let ts = Setup::native().start().await.init_basic().await;
    let (board, alice, bob) = shared(&ts, "boards", "Shared").await;
    let (alice, bob) = (Mount::new(&ts, &alice), Mount::new(&ts, &bob));
    let (alias, listed) = (format!("{board}/New.md"), format!("{board}/1-New.md"));
    let token = alice.lock(&alias).await;
    let submitted = format!("({token})");
    let holds = [("if", submitted.as_str())];
    let (created, done) = (StatusCode::CREATED, StatusCode::NO_CONTENT);
    alice
        .check_hdr("PUT", &alias, &holds, b"v1\n", created)
        .await;

    for by_bob in ["PUT", "DELETE"] {
        bob.check(by_bob, &listed, b"bob\n", StatusCode::LOCKED)
            .await;
    }
    alice
        .check("PUT", &alias, b"v2\n", StatusCode::LOCKED)
        .await;
    alice.check_hdr("PUT", &alias, &holds, b"v2\n", done).await;
    let refreshed = [("if", submitted.as_str()), ("timeout", "Second-7200")];
    alice
        .check_hdr("LOCK", &alias, &refreshed, &[], StatusCode::OK)
        .await;
    alice.unlock(&alias, &token).await;
    bob.check("PUT", &listed, b"bob\n", done).await;

    // Trashed by the same name, the note is gone and the lock is still given back by it.
    let token = alice.lock(&alias).await;
    let submitted = format!("({token})");
    let holds = [("if", submitted.as_str())];
    alice.check_hdr("DELETE", &alias, &holds, &[], done).await;
    let gone = alice.send("GET", &alias, &[]).await.status;
    assert_eq!(gone, StatusCode::NOT_FOUND, "GET {alias}");
    alice.unlock(&alias, &token).await;
    ts.teardown().await;
}
