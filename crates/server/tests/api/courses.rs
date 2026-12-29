//! Courses through HTTP, roles, collaborative rooms, and archive export/import.

use std::io::{Cursor, Write as _};
use std::time::Duration;

use fvoci_model::{CHAPTERS_PER_COURSE, ContainerKind, UNITS_PER_COURSE, Unit, UnitKind, UnitNode};
use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::board_broadcasts::WorkspaceSocket;
use crate::boards::another_workspace;
use crate::common::{Client, PASSWORD, Setup, TEST_WORKSPACE_ID, TEST_WS, TestServer};
use crate::export::import;
use crate::files::{upload, uploaded_id};
use crate::rooms::{PATIENCE, Peer, give, lines_of, paragraphs};
use crate::steps::Steps;

/// The steps of a server, in which `{at}` is the workspace that courses are made in.
fn steps_of(th: &TestServer) -> Steps {
    let mut steps = Steps::of(th);
    steps.name("at", TEST_WS);
    steps
}

/// Makes a course of the first user in `{at}`: `{course}` in the steps from then on,
/// with its units at `{units}`.
async fn create_course(steps: &mut Steps, course_type: &str, title: &str) -> String {
    let made = json!({"visibility": course_type, "title": title});
    steps.name("made", made.to_string());
    let course = "POST {at}/courses {made} => 201 | course=/id";
    steps.run(course).await;
    steps.name("units", steps.filled("{at}/courses/{course}/units"));
    steps.named("course").to_owned()
}

/// Makes a chapter or a unit of the course `{course}`, as the first user.
async fn create_item(steps: &mut Steps, kind: &str, parent_id: &str, title: &str) -> Unit {
    let made = json!({"kind": kind, "parentId": parent_id, "title": title});
    steps.name("made", made.to_string());
    steps.run("POST {units} {made} => 201").await.json()
}

/// Writes the body of a unit of `{course}` as the first user, who read the unit as it
/// is given: `{unit}` in the steps from then on.
async fn write_unit_body(steps: &mut Steps, unit: &Unit, body: &Value) -> Unit {
    let written = json!({"readAt": unit.updated_at, "body": body});
    steps.name("written", written.to_string());
    steps.name("unit", &unit.id);
    let written = "PATCH {units}/{unit} {written} => 200";
    steps.run(written).await.json()
}

fn body_of(unit: &Unit) -> Option<Value> {
    unit.body.as_ref().map(|body| body.document().0.clone())
}

async fn unit_holds(client: &Client, path: &str, body: &Value) {
    let deadline = tokio::time::Instant::now() + PATIENCE;
    loop {
        let held = body_of(&client.get(path).await.ok_json());
        if held.as_ref() == Some(body) {
            return;
        }
        let in_time = tokio::time::Instant::now() < deadline;
        assert!(in_time, "the unit holds {held:?}, not {body}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// Full HTTP outline lifecycle: chapters, units, bodies, conflict checks, moves, trash,
/// undelete, and problem documentation pages.
#[tokio::test]
async fn course_outline_crud_move_trash_and_problem_pages() {
    let th = Setup::local_mode().start().await.init_basic().await;
    let mut steps = steps_of(&th);
    create_course(&mut steps, "private", "Rust 101").await;
    let listed = r#"GET {ws}/courses => 200 | len 1
    | /0 has {"id": "{course}", "kind": "course", "title": "Rust 101"}"#;
    steps.run(listed).await;

    let ch1 = create_item(&mut steps, "chapter", "", "Week 1").await;
    let ch2 = create_item(&mut steps, "chapter", "", "Week 2").await;
    let u1 = create_item(&mut steps, "unit", &ch1.id, "Ownership").await;
    let u2 = create_item(&mut steps, "unit", &ch1.id, "Borrowing").await;
    assert_eq!((ch1.kind, u1.kind), (UnitKind::Chapter, UnitKind::Unit));
    for (name, item) in [("ch1", &ch1), ("ch2", &ch2), ("u1", &u1), ("u2", &u2)] {
        steps.name(name, &item.id);
    }
    steps.name("read", u1.updated_at.to_string());
    steps.name("chread", ch1.updated_at.to_string());

    // Patch unit title and body; stale readAt returns 409; chapter refuses body.
    let updated = r#"PATCH {units}/{u1} {"readAt": {read}, "body": {says hello}} => 200"#;
    let updated: Unit = steps.run(updated).await.json();
    assert_eq!(body_of(&updated), Some(paragraphs(&["hello"])));
    let asked = r#"
PATCH {units}/{u1} {"readAt": {read}, "body": {says stale}} => 409
PATCH {units}/{ch1} {"body": {says nope}} => 400 | at /body
PATCH {units}/{ch1} {"body": null, "readAt": {chread}} => 400 | at /body
# Move u2 into ch2 and check the outline.
POST {units}/{u2}/move {"parentId": "{ch2}"} => 200
GET {units} => 200"#;
    let tree: Vec<UnitNode> = steps.run(asked).await.json();
    assert_eq!(tree.len(), 4);
    let moved = tree.iter().find(|n| n.id == u2.id);
    assert_eq!(moved.map(|n| n.parent_id.as_str()), Some(ch2.id.as_str()));

    let asked = r#"
# Deleting chapter 1 deletes u1 with it; trash lists ch1 with childCount = 1.
DELETE {units}/{ch1} => 204
GET {ws}/courses/{course}/trash/units => 200 | len 1
    | /0 has {"id": "{ch1}", "kind": "chapter", "below": 1}
# Undelete chapter 1 -> both ch1 and u1 come back.
POST {units}/{ch1}/restore {} => 200
GET {units}/{u1} => 200"#;
    let read_u1: Unit = steps.run(asked).await.json();
    assert_eq!(read_u1.parent_id, ch1.id);

    let asked = "
# Delete u2 separately, then delete ch2, then undelete u2 -> top level.
DELETE {units}/{u2} => 204
DELETE {units}/{ch2} => 204
POST {units}/{u2}/restore {} => 200";
    let restored: Unit = steps.run(asked).await.json();
    assert_eq!(restored.parent_id, "");

    // Problem documentation pages exist for both limits (served at the server root).
    let http = reqwest::Client::new();
    for path in ["/problems/too-many-units", "/problems/too-many-chapters"] {
        let page = http.get(format!("{}{path}", th.base_url)).send().await;
        let page = page.expect("problem page fetched");
        assert_eq!(page.status(), StatusCode::OK, "{path}");
        let body = page.text().await.expect("problem text");
        assert!(body.contains(path), "{path}: {body}");
    }
    th.teardown().await;
}

/// Open courses are read and searched without joining by workspace members (not guests),
/// viewers get read-only collab rooms, guests see only invited courses, and removed
/// members are evicted from open unit rooms.
#[tokio::test]
async fn open_course_and_workspace_roles_control_access_search_and_rooms() {
    let th = Setup::native().start().await.init_basic().await;
    let mut steps = steps_of(&th);

    // 1) Open course: unjoined member reads, searches, and gets a read-only room.
    create_course(&mut steps, "open", "Open Course").await;
    let open_unit = create_item(&mut steps, "unit", "", "OpenSyllableKeyword").await;
    write_unit_body(&mut steps, &open_unit, &paragraphs(&["open lesson body"])).await;
    let asked = r#"
member: GET {units} => 200
member: GET {units}/{unit} => 200
member: PATCH {units}/{unit} {"title": "no write"} => 403
member: GET {ws}/search?q=OpenSyllableKeyword&kind=unit => 200
    | /0 has {"id": "{unit}", "kind": "unit", "containerKind": "course"}"#;
    steps.run(asked).await;

    let mut unjoined = Peer::connect(&th.client2, 301).await;
    let joined = unjoined.joined(TEST_WORKSPACE_ID, &open_unit.id).await;
    assert_eq!(joined["mode"], json!("read"), "{joined}");
    unjoined.write("unjoined cannot write").await;
    let nack = unjoined.text("docNack").await;
    assert_eq!(nack["reason"], json!("document_read_only"), "{nack}");
    unjoined.leave().await;

    let asked = r#"
# Join gives default `commenter` role (comments allowed, unit patch forbidden);
# raising `minimumRole` to `editor` lets joiners edit; leaving returns to read-only.
member: POST {ws}/containers/{course}/join {} => 200 | /role is "commenter"
member: PATCH {units}/{unit} {"title": "still commenter"} => 403
PATCH {ws}/containers/{course} {"minimumRole": "editor"} => 200
member: POST {ws}/containers/{course}/join {} => 200
member: PATCH {units}/{unit} {"title": "OpenSyllableKeyword"} => 200
member: POST {ws}/containers/{course}/leave {} => 204
member: PATCH {units}/{unit} {"title": "left"} => 403"#;
    steps.run(asked).await;

    th.teardown().await;
}

/// Viewers get read-only collab rooms, removed members are evicted from open unit rooms,
/// and guests see only the course they were invited to.
#[tokio::test]
async fn course_roles_and_guest_isolation_control_rooms_and_lists() {
    let th = Setup::native().start().await.init_basic().await;
    let mut steps = steps_of(&th);
    steps.name("user", th.client2.me().await.id);
    create_course(&mut steps, "open", "Open Course").await;
    let open_unit = create_item(&mut steps, "unit", "", "OpenSyllableKeyword").await;
    steps.name("open", format!("{}/{}", steps.named("units"), open_unit.id));

    // Private course: viewer gets read-only room; removal kicks from room.
    let private = create_course(&mut steps, "private", "Private Course").await;
    let p_unit = create_item(&mut steps, "unit", "", "Lesson 1").await;
    write_unit_body(&mut steps, &p_unit, &paragraphs(&["start"])).await;

    give(&th, &private, steps.named("user"), "viewer").await;
    let mut peer2 = Peer::connect(&th.client2, 302).await;
    let joined = peer2.joined(TEST_WORKSPACE_ID, &p_unit.id).await;
    assert_eq!(joined["mode"], json!("read"), "{joined}");
    peer2.write("viewer blocked").await;
    let nack = peer2.text("docNack").await;
    assert_eq!(nack["reason"], json!("document_read_only"), "{nack}");
    peer2.joined(TEST_WORKSPACE_ID, &p_unit.id).await;

    // Removing user2 from the course evicts them from the room.
    let removed = "DELETE {ws}/containers/{course}/members/{user} => 204";
    steps.run(removed).await;
    let left = peer2.text("docLeft").await;
    assert_eq!(left["reason"], json!("not_found"), "{left}");
    let refused = peer2.join(TEST_WORKSPACE_ID, &p_unit.id).await;
    assert_eq!(refused["reason"], json!("not_found"), "{refused}");

    // 3) Guest sees ONLY the invited course (not the open course, not uninvited private ones).
    let guest_id = crate::guests::guest_of_the_workspace(&th).await;
    let invited = create_course(&mut steps, "private", "Invited Course").await;
    let inv_unit = create_item(&mut steps, "unit", "", "InvitedUnit").await;
    crate::references::let_read(&th.client, &invited, &guest_id).await;
    steps.name("unit", &inv_unit.id);
    let asked = r#"
# The guest sees only the invited course.
member: GET {ws}/courses => 200 | /*/id is ["{course}"]
member: GET {open} => 404
member: GET {units}/{unit} => 200
member: GET {ws}/search?q=OpenSyllableKeyword => 200 | is []"#;
    steps.run(asked).await;
    let mut guest_peer = Peer::connect(&th.client2, 303).await;
    let refused = guest_peer.join(TEST_WORKSPACE_ID, &open_unit.id).await;
    assert_eq!(refused["reason"], json!("not_found"), "{refused}");
    let ok = guest_peer.joined(TEST_WORKSPACE_ID, &inv_unit.id).await;
    assert_eq!(ok["mode"], json!("read"), "{ok}");
    guest_peer.leave().await;

    th.teardown().await;
}

/// Two connections co-edit one unit via `joinDoc`:
/// (a) two users in a shared workspace, and
/// (b) two sessions of one account in their personal space.
/// Chapters refuse `joinDoc` with `not_found`.
#[tokio::test]
async fn two_connections_coedit_a_unit_in_workspace_and_in_own_space() {
    let th = Setup::native().start().await.init_basic().await;
    let mut steps = steps_of(&th);
    let user2 = th.client2.me().await.id;

    // (a) Shared workspace: two users co-edit a unit; chapter refuses joinDoc.
    let course = create_course(&mut steps, "private", "Collab Course").await;
    let chapter = create_item(&mut steps, "chapter", "", "Chapter 1").await;
    let unit = create_item(&mut steps, "unit", &chapter.id, "Unit 1").await;
    write_unit_body(&mut steps, &unit, &paragraphs(&["seed"])).await;
    let unit_path = steps.filled("{units}/{unit}");
    give(&th, &course, &user2, "editor").await;

    let mut one = Peer::connect(&th.client, 501).await;
    let mut two = Peer::connect(&th.client2, 502).await;
    let ch_refused = one.join(TEST_WORKSPACE_ID, &chapter.id).await;
    let refused = (&ch_refused["type"], &ch_refused["reason"]);
    // Chapters have no collab room.
    let no_room = (&json!("docRefused"), &json!("not_found"));
    assert_eq!(refused, no_room, "no room: {ch_refused}");
    one.joined(TEST_WORKSPACE_ID, &unit.id).await;
    two.joined(TEST_WORKSPACE_ID, &unit.id).await;
    one.write("from user one").await;
    two.write("from user two").await;
    for peer in [&mut one, &mut two] {
        peer.text("docAck").await;
        peer.settle().await;
    }
    let merged = one.body().expect("merged body");
    assert_eq!(two.body(), Some(merged.clone()));
    assert_eq!(lines_of(Some(&merged)).len(), 3, "{merged}");
    one.leave().await;
    two.leave().await;
    unit_holds(&th.client2, &unit_path, &merged).await;
    // Automatic body version saving works because BlockType::Unit is in WITH_ROOM.
    let versions = th.app.store().body_versions(&unit.id).await;
    let versions = versions.expect("body versions");
    assert!(!versions.is_empty(), "automatic version saved on unit");

    // (b) Personal space: two separate sessions of the same user co-edit a unit.
    let own = crate::own_space::own_workspace(&th.client).await.id;
    steps.name("at", format!("/w/{own}"));
    create_course(&mut steps, "private", "Self Study").await;
    let own_unit = create_item(&mut steps, "unit", "", "Note 1").await;
    write_unit_body(&mut steps, &own_unit, &paragraphs(&["solo seed"])).await;
    let own_unit_path = steps.filled("{units}/{unit}");

    let mut session_b = th.anonymous();
    let logged_in = session_b.login("user1@sample.com", PASSWORD).await;
    assert!(logged_in.status.is_success(), "{}", logged_in.text());

    let mut tab_a = Peer::connect(&th.client, 601).await;
    let mut tab_b = Peer::connect(&session_b, 602).await;
    tab_a.joined(&own, &own_unit.id).await;
    tab_b.joined(&own, &own_unit.id).await;
    tab_a.write("from tab a").await;
    tab_b.write("from tab b").await;
    for peer in [&mut tab_a, &mut tab_b] {
        peer.text("docAck").await;
        peer.settle().await;
    }
    let own_merged = tab_a.body().expect("own merged body");
    assert_eq!(tab_b.body(), Some(own_merged.clone()));
    assert_eq!(lines_of(Some(&own_merged)).len(), 3, "{own_merged}");
    tab_a.leave().await;
    tab_b.leave().await;
    unit_holds(&session_b, &own_unit_path, &own_merged).await;

    th.teardown().await;
}

fn archive_of(lines: &[Value]) -> Vec<u8> {
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default();
    writer.start_file("version.json", options).expect("start");
    let version = br#"{"version":0,"date":1}"#;
    writer.write_all(version).expect("write");
    let started = writer.start_file("c0/container.jsonl", options);
    started.expect("start");
    for line in lines {
        let line = format!("{line}\n");
        writer.write_all(line.as_bytes()).expect("write");
    }
    writer.finish().expect("finish").into_inner()
}

fn course_line(id: &str, title: &str) -> Value {
    json!({"type": "container", "data": {
        "id": id, "workspaceId": TEST_WORKSPACE_ID, "visibility": "private", "kind": "course",
        "title": title, "createdAt": 1, "updatedAt": 1,
    }})
}

fn block_line(id: &str, course: &str, parent: &str, kind: &str, body: Option<Value>) -> Value {
    let mut data = json!({
        "id": id, "containerId": course, "parentId": parent, "type": kind,
        "title": id, "createdAt": 1, "updatedAt": 1,
    });
    if let Some(body) = body {
        data["body"] = body;
    }
    json!({"type": "block", "data": data})
}

/// Exporting a course and importing it into another workspace preserves chapters, units,
/// bodies, and files; malformed course archives are refused and store nothing.
#[tokio::test]
async fn course_export_and_import_roundtrip_and_invalid_archives_refused() {
    let ts = Setup::native().start().await.init_basic().await;
    let client = &ts.client;
    let mut steps = steps_of(&ts);

    let course = create_course(&mut steps, "private", "Algorithms").await;
    let ch = create_item(&mut steps, "chapter", "", "Sorting").await;
    let u1 = create_item(&mut steps, "unit", &ch.id, "Quicksort").await;
    let u2 = create_item(&mut steps, "unit", "", "Overview").await;
    let trashed = create_item(&mut steps, "unit", "", "Dropped").await;
    steps.name("trashed", &trashed.id);
    steps.run("DELETE {units}/{trashed} => 204").await;

    let pic = uploaded_id(&upload(client, &course, "diagram.png", b"png-bytes").await);
    let doc = uploaded_id(&upload(client, &course, "notes.pdf", b"%PDF-notes").await);
    let body = json!({"type": "doc", "content": [
        {"type": "paragraph", "content": [{"type": "text", "text": "partition"}]},
        {"type": "image", "attrs": {"fileId": pic}},
        {"type": "file", "attrs": {"fileId": doc}},
    ]});
    write_unit_body(&mut steps, &u1, &body).await;

    let exported = "GET {ws}/containers/{course}/archive/export => 200";
    let exported = steps.run(exported).await;

    let me = client.me().await.id;
    let other = another_workspace(&ts, &me).await;
    steps.name("at", format!("/w/{other}"));
    import(client, &other, &exported.body).await.check_ok();

    let courses = steps.run("GET {at}/courses => 200").await;
    let courses: Vec<fvoci_model::Container> = courses.json();
    assert_eq!(courses.len(), 1);
    let imported = &courses[0];
    let made = (imported.kind, imported.title.as_str());
    assert_eq!(made, (ContainerKind::Course, "Algorithms"));
    steps.name("imported", &imported.id);
    let tree = "GET {at}/courses/{imported}/units => 200";
    let tree: Vec<UnitNode> = steps.run(tree).await.json();
    assert_eq!(tree.len(), 3, "trashed unit stays behind: {tree:?}");
    let titled = |title: &str| tree.iter().find(|n| n.title == title).expect("a copy");
    let (ch_copy, u1_copy, u2_copy) = (titled("Sorting"), titled("Quicksort"), titled("Overview"));
    let placed = |node: &UnitNode| (node.kind, node.parent_id.clone());
    assert_eq!(placed(ch_copy), (UnitKind::Chapter, String::new()));
    assert_eq!(placed(u1_copy), (UnitKind::Unit, ch_copy.id.clone()));
    assert_eq!(placed(u2_copy), (UnitKind::Unit, String::new()));
    assert_ne!(u1_copy.id, u1.id);
    assert_ne!(u2_copy.id, u2.id);

    steps.name("copy", &u1_copy.id);
    let read_u1 = "GET {at}/courses/{imported}/units/{copy} => 200";
    let read_u1: Unit = steps.run(read_u1).await.json();
    let imported_body = body_of(&read_u1).expect("imported body");
    for (idx, original, expected_bytes) in
        [(1, &pic, &b"png-bytes"[..]), (2, &doc, &b"%PDF-notes"[..])]
    {
        let new_file = imported_body["content"][idx]["attrs"]["fileId"].as_str();
        let new_file = new_file.expect("copied fileId");
        assert_ne!(new_file, original);
        steps.name("file", new_file);
        let bytes = "GET {at}/containers/{imported}/files/{file} => 200";
        assert_eq!(steps.run(bytes).await.body, expected_bytes);
    }
    ts.teardown().await;
}

/// Malformed course archives are refused before storing anything.
#[tokio::test]
async fn invalid_course_archives_are_refused_and_store_nothing() {
    let ts = Setup::native().start().await.init_basic().await;
    let client = &ts.client;
    let me = client.me().await.id;
    let clean_ws = another_workspace(&ts, &me).await;
    let block = |id: &str, parent: &str, kind: &str| block_line(id, "c1", parent, kind, None);
    let many = |prefix: &str, kind: &str, most: u32| -> Vec<Value> {
        let each = (0..=most).map(|i| block(&format!("{prefix}{i}"), "", kind));
        each.collect()
    };
    let below_unit = vec![block("u1", "", "unit"), block("u2", "u1", "unit")];
    let below_chapter = vec![block("ch1", "", "chapter"), block("ch2", "ch1", "chapter")];
    let illegal = Some(paragraphs(&["illegal"]));
    let with_body = vec![block_line("ch1", "c1", "", "chapter", illegal)];
    let chapters = many("ch", "chapter", CHAPTERS_PER_COURSE);
    let units = many("u", "unit", UNITS_PER_COURSE);
    let bad_archives = [
        ("unit below unit", "Bad", below_unit, None),
        ("chapter below chapter", "Bad", below_chapter, None),
        ("chapter with body", "Bad", with_body, None),
        ("card on course", "Bad", vec![block("k1", "", "card")], None),
        (
            "too many chapters",
            "TooManyCh",
            chapters,
            Some("too_many_chapters"),
        ),
        ("too many units", "TooManyU", units, Some("too_many_units")),
    ];
    for (label, title, blocks, expected_reason) in bad_archives {
        let lines = std::iter::once(course_line("c1", title)).chain(blocks);
        let zip = archive_of(&lines.collect::<Vec<Value>>());
        let refused = import(client, &clean_ws, &zip).await;
        refused.check_bad_request();
        if let Some(reason) = expected_reason {
            let told = refused.text();
            assert_eq!(refused.error_reason(), reason, "{label}: {told}");
        }
    }
    // The refused archives stored nothing.
    let mut steps = steps_of(&ts);
    steps.name("clean", &clean_ws);
    steps.run("GET /w/{clean}/courses => 200 | is []").await;

    ts.teardown().await;
}

/// Deleting a chapter flushes unwritten edits of its child units into trash and evicts
/// their rooms; privatizing an open course evicts unjoined workers from open unit rooms
/// and hides it from search, while open-course block changes broadcast to unjoined workers.
#[tokio::test]
async fn deleting_chapter_and_privatizing_open_course_evict_unit_rooms() {
    let th = Setup::native().start().await.init_basic().await;
    let mut steps = steps_of(&th);
    let user2 = th.client2.me().await.id;

    // 1) Deleting a chapter while a writer edits a child unit flushes edits and sends docLeft.
    create_course(&mut steps, "private", "Flush Course").await;
    let ch = create_item(&mut steps, "chapter", "", "Ch 1").await;
    let u = create_item(&mut steps, "unit", &ch.id, "U 1").await;
    write_unit_body(&mut steps, &u, &paragraphs(&["seed"])).await;
    let mut writer = Peer::connect(&th.client, 701).await;
    writer.joined(TEST_WORKSPACE_ID, &u.id).await;
    writer.write_acked("unflushed edit").await;
    let wanted = writer.body();
    steps.name("chapter", &ch.id);
    steps.run("DELETE {units}/{chapter} => 204").await;
    let left = writer.text("docLeft").await;
    assert_eq!(left["reason"], json!("not_found"), "{left}");
    let trashed = th.app.store().get_deleted_block(&u.id).await;
    let trashed = trashed.expect("unit in trash").block.body;
    // Unwritten room edits are flushed before the chapter is deleted.
    let flushed = trashed.map(|b| b.document().0.clone());
    assert_eq!(flushed, wanted, "flushed before the deletion");

    // 2) Open course broadcasts blockChanged to unjoined worker, and privatizing evicts room.
    create_course(&mut steps, "open", "Open Room Course").await;
    let unit = create_item(&mut steps, "unit", "", "OpenUnitToken").await;
    steps.name("unit", &unit.id);
    let mut listener =
        WorkspaceSocket::subscribe(&th, &th.client2, TEST_WORKSPACE_ID, &user2).await;
    let mut reader = Peer::connect(&th.client2, 702).await;
    let joined = reader.joined(TEST_WORKSPACE_ID, &unit.id).await;
    assert_eq!(joined["mode"], json!("read"), "{joined}");
    let renamed = r#"PATCH {units}/{unit} {"title": "OpenUnitToken updated"} => 200"#;
    steps.run(renamed).await;
    let told = listener.expect("blockChanged", "/block/id", &unit.id).await;
    assert_eq!(told["block"]["type"], json!("unit"), "{told}");
    let private = r#"PATCH {ws}/containers/{course} {"visibility": "private"} => 200"#;
    steps.run(private).await;
    let evicted = reader.text("docLeft").await;
    assert_eq!(evicted["reason"], json!("not_found"), "{evicted}");
    // The privatized course is hidden from search.
    let hidden = "member: GET {ws}/search?q=OpenUnitToken => 200 | is []";
    steps.run(hidden).await;

    th.teardown().await;
}
