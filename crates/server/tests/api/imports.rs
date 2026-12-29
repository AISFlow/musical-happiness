//! Imports through an upload in parts: the archive
//! is sent as a file is, imported by naming the upload, held to the limits of an
//! archive, and nothing of the upload stays behind.

use std::io::{Cursor, Write as _};
use std::path::PathBuf;

use ContainerVisibility::{Open, Private};
use fvoci_model::{Block, BlockType, Container, ContainerVisibility, new_id};
use fvoci_server::storage::FaultyOp;
use fvoci_store::LooseState;
use reqwest::StatusCode;
use serde_json::{Value, json};
use zip::CompressionMethod::{Deflated, Stored};

use crate::common::TEST_WS;
use crate::common::{ApiResponse, Client, ROOT_WORKSPACE_ID, Setup, TEST_WORKSPACE_ID, TestServer};
use crate::export::{boards_of, import, import_upload, put_part};

/// The smallest part size, so that an archive of two parts stays small.
const PART: usize = 5 * 1024 * 1024;

/// The largest `container.jsonl` an import reads.
const JSONL_LIMIT: usize = 64 * 1024 * 1024;

/// The entry that says which version an archive is of.
const VERSION: (&str, &[u8]) = ("version.json", br#"{"version":0,"date":1}"#);

/// The directory under which staged TUS archive imports are kept.
fn uploads_dir(ts: &TestServer) -> PathBuf {
    ts.app.config().tmp_dir().join("tus-imports")
}

/// What is in a directory, by name; nothing if it is not there.
fn entries(directory: &std::path::Path) -> Vec<String> {
    let name = |entry: std::io::Result<std::fs::DirEntry>| {
        let name = entry.expect("an entry").file_name();
        name.to_string_lossy().into_owned()
    };
    std::fs::read_dir(directory).map_or_default(|read| read.map(name).collect())
}

/// What is staged of the imports, by name.
fn staged(ts: &TestServer) -> Vec<String> {
    entries(&uploads_dir(ts))
}

/// Opens a TUS upload of an archive of `size` bytes into `workspace_id`.
async fn open_import(client: &Client, workspace_id: &str, size: usize) -> ApiResponse {
    crate::uploads::tus_create_import(client, workspace_id, "archive.fvoci", size).await
}

/// The identifier of an upload that was opened.
fn upload_id(response: &ApiResponse) -> String {
    response.check_created();
    response.header("fvoci-upload-id")
}

/// Imports the archive into the second workspace, as the first user.
async fn import_of(ts: &TestServer, archive: &[u8]) -> ApiResponse {
    import(&ts.client, TEST_WORKSPACE_ID, archive).await
}

/// Imports the upload into the second workspace, as the first user.
async fn import_named(ts: &TestServer, upload: &str) -> ApiResponse {
    import_upload(&ts.client, TEST_WORKSPACE_ID, upload).await
}

/// The boards of the second workspace that `wanted` says of, as the first user is
/// listed them.
async fn boards_where(ts: &TestServer, wanted: impl Fn(&Container) -> bool) -> Vec<Container> {
    let boards = boards_of(ts).await.into_iter();
    boards.filter(wanted).collect()
}

/// A card of the board, made by the first user: its identifier.
async fn card_of(ts: &TestServer, board: &str) -> String {
    let path = format!("{TEST_WS}/boards/{board}/cards");
    let made = ts.client.post(&path, &json!({"title": "Card"})).await;
    let card: Value = made.created_json();
    card["id"].as_str().expect("card id").to_owned()
}

/// An attachment of the card that holds the file.
fn attachment(board: &str, card: &str, file_id: &str) -> Block {
    Block {
        id: new_id(),
        parent_id: card.to_owned(),
        container_id: board.to_owned(),
        block_type: BlockType::Attachment,
        fields: serde_json::from_value(json!({"fileId": file_id})).expect("an object"),
        created_at: 1,
        updated_at: 1,
        ..Block::default()
    }
}

/// What the export of the board answers the first user: its archive.
async fn exported(ts: &TestServer, board: &str) -> ApiResponse {
    let path = format!("{TEST_WS}/containers/{board}/archive/export");
    ts.client.get(&path).await
}

/// Bytes that do not compress, so that an archive holding them is as large as they are.
fn incompressible(size: usize) -> Vec<u8> {
    let mut state: u64 = 0x2545_f491_4f6c_dd1d;
    let next = |_| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state.to_le_bytes()[0]
    };
    (0..size).map(next).collect()
}

/// The line of a private board of the second workspace in a `container.jsonl`.
fn board_line(id: &str, title: &str) -> Value {
    json!({"type": "container", "data": {
        "id": id, "workspaceId": TEST_WORKSPACE_ID, "visibility": "private", "title": title, "createdAt": 1, "updatedAt": 1,
    }})
}

/// A ZIP of the entries, each a name and what it holds, written with `method`.
fn zip_of(method: zip::CompressionMethod, entries: &[(&str, &[u8])]) -> Vec<u8> {
    let options = zip::write::SimpleFileOptions::default().compression_method(method);
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, content) in entries {
        writer.start_file(*name, options).expect("start");
        writer.write_all(content).expect("write");
    }
    writer.finish().expect("finish").into_inner()
}

/// An archive of version 0 with one board and the given entries beside its
/// `container.jsonl`, each written with `method`.
fn archive_with(entries: &[(&str, &[u8])], method: zip::CompressionMethod) -> Vec<u8> {
    archive_of(&board_line("b1", "Limits"), entries, method)
}

/// An archive of version 0 with one board, the line `board` of its `container.jsonl`, and
/// the given entries beside it.
fn archive_of(board: &Value, entries: &[(&str, &[u8])], method: zip::CompressionMethod) -> Vec<u8> {
    let line = format!("{board}\n");
    let mut all = vec![VERSION, ("b1/container.jsonl", line.as_bytes())];
    all.extend_from_slice(entries);
    zip_of(method, &all)
}

/// An archive of version 0 whose one directory holds a `container.jsonl` of the lines.
fn archive_of_lines(directory: &str, lines: &str) -> Vec<u8> {
    let name = format!("{directory}/container.jsonl");
    zip_of(Deflated, &[VERSION, (&name, lines.as_bytes())])
}

/// An archive of two parts is imported whole, and its upload leaves nothing on the
/// disk.
#[tokio::test]
async fn an_archive_in_parts_is_imported_and_leaves_nothing() {
    let setup = Setup::native().configure(|config| config.upload_part_bytes = 5 * 1024 * 1024);
    let ts = setup.start().await.init_basic().await;
    let board = ts.create_board(TEST_WORKSPACE_ID, Open).await;
    // A file is at most a part when sent whole: two of them make an archive of two.
    let data = incompressible(PART);
    let mut attachments = Vec::new();
    let card_id = card_of(&ts, &board.id).await;
    for half in data.chunks(PART / 2 + 1024) {
        let response = crate::files::upload(&ts.client, &board.id, "half.bin", half).await;
        response.check_created();
        let file_id = crate::files::uploaded_id(&response);
        attachments.push(attachment(&board.id, &card_id, &file_id));
    }
    crate::blocks::insert(&ts.client, &board.id, &attachments).await;
    let archive = exported(&ts, &board.id).await.body;
    assert!(archive.len() > PART, "the archive comes in two parts");

    let before = boards_of(&ts).await.len();
    import_of(&ts, &archive).await.check_ok();
    assert_eq!(boards_of(&ts).await.len(), before + 1, "the board is made");
    assert_eq!(staged(&ts), [""; 0], "nothing stays");

    // An import that fails leaves nothing either.
    import_of(&ts, b"not an archive").await.check_bad_request();
    assert_eq!(staged(&ts), [""; 0], "nothing stays");
    ts.teardown().await;
}

/// A board in an archive names its workspace with `workspaceId`: it is imported into the
/// target workspace whatever `workspaceId` the archive names, refused when `workspaceId`
/// is not a string, and unknown keys are ignored rather than mapped to `workspaceId`.
#[tokio::test]
async fn an_archive_board_validates_workspace_id_and_ignores_unknown_keys() {
    let ts = Setup::native().start().await.init_basic().await;
    let board = json!({"type": "container", "data": {
        "id": "b1", "workspaceId": ROOT_WORKSPACE_ID, "visibility": "private", "title": "Imported board",
        "createdAt": 1, "updatedAt": 1,
    }});
    let archive = archive_of(&board, &[], Deflated);
    import_of(&ts, &archive).await.check_ok();
    let imported = boards_where(&ts, |board| board.title == "Imported board").await;
    assert_eq!(imported.len(), 1, "{imported:?}");
    assert_eq!(imported[0].workspace_id, TEST_WORKSPACE_ID);

    let invalid = json!({"type": "container", "data": {
        "id": "b2", "workspaceId": 5, "visibility": "private", "title": "Numbered", "createdAt": 1, "updatedAt": 1,
    }});
    let archive = archive_of(&invalid, &[], Deflated);
    let refused = import_of(&ts, &archive).await;
    refused.check_bad_request();
    let detail = refused.error_message();
    let of_the_line = detail.starts_with("invalid container in archive line 1");
    assert!(of_the_line, "workspaceId: {detail}");

    // An unknown workspace-like key is ignored rather than aliased to `workspaceId`.
    let unknown_key = json!({"type": "container", "data": {
        "id": "b3", "legacyWorkspaceId": 5, "visibility": "private", "title": "Unknown key ignored",
        "createdAt": 1, "updatedAt": 1,
    }});
    let archive = archive_of(&unknown_key, &[], Deflated);
    import_of(&ts, &archive).await.check_ok();
    let imported = boards_where(&ts, |board| board.title == "Unknown key ignored").await;
    assert_eq!(imported.len(), 1, "{imported:?}");
    assert_eq!(imported[0].workspace_id, TEST_WORKSPACE_ID);
    ts.teardown().await;
}

/// A board of an archive that says it is a wiki is made a wiki; one that the store would
/// not take (a wiki that is a template) is refused, and nothing of the archive is
/// stored, the boards before it neither. The kind `board`, which an export writes, is
/// taken.
#[tokio::test]
async fn an_archive_makes_its_wiki_a_wiki_and_refuses_a_template_wiki_whole() {
    let ts = Setup::native().start().await.init_basic().await;
    let board_of = |kind: &str, template: bool| {
        json!({"type": "container", "data": {
            "id": "b1", "workspaceId": TEST_WORKSPACE_ID, "visibility": "private", "kind": kind,
            "isTemplate": template, "title": format!("Archived {kind}"), "createdAt": 1,
            "updatedAt": 1,
        }})
    };
    let archive = |kind: &str| archive_of(&board_of(kind, false), &[], Deflated);
    let archived = || boards_where(&ts, |board| board.title.starts_with("Archived"));
    // A board first and the wiki after it: the board is not stored before the refusal.
    let wiki_line = format!("{}\n", board_of("wiki", true)).into_bytes();
    let wiki: [(&str, &[u8]); 1] = [("b2/container.jsonl", &wiki_line)];
    let board_then_wiki = archive_of(&board_of("board", false), &wiki, Deflated);
    let refused = import_of(&ts, &board_then_wiki).await;
    refused.check_bad_request();
    // It is said of the archive, and of no member of the request, which has none of it.
    assert_eq!(refused.refused_place(), None, "{}", refused.text());
    let stored = archived().await;
    assert!(stored.is_empty(), "a board of a refused archive is stored");
    import_of(&ts, &archive("board")).await.check_ok();
    import_of(&ts, &archive("wiki")).await.check_ok();
    let stored = archived().await;
    let titles: Vec<&str> = stored.iter().map(|board| board.title.as_str()).collect();
    assert_eq!(titles, ["Archived board"]);
    let wikis = ts.client.get(&format!("{TEST_WS}/wikis")).await.value();
    let wikis = wikis.as_array().expect("a list");
    assert_eq!(wikis.len(), 1);
    assert_eq!(wikis[0]["title"], json!("Archived wiki"));
    assert_eq!(wikis[0]["kind"], json!("wiki"));
    ts.teardown().await;
}

/// An upload of an archive is held to what an import takes, and is imported only into
/// its workspace, by `importArchive`; one of a file is completed only by `completeUpload`.
#[tokio::test]
async fn an_upload_of_an_archive_is_kept_to_its_purpose() {
    let setup = Setup::native().configure(|config| config.max_import_bytes = 1000);
    let ts = setup.start().await.init_basic().await;
    let config = ts.client.get("/client-config").await;
    assert_eq!(config.value()["maxImportBytes"], json!(1000));

    let response = open_import(&ts.client, TEST_WORKSPACE_ID, 1001).await;
    response.check_status(StatusCode::PAYLOAD_TOO_LARGE);
    let problem = response.value();
    assert_eq!(problem["type"], "/problems/archive-too-large", "{problem}");
    assert_eq!(problem["reason"], "archive_too_large", "{problem}");
    assert_eq!(problem["limit"], 1000, "{problem}");

    let archive = archive_with(&[], Stored);
    let id = upload_id(&open_import(&ts.client, TEST_WORKSPACE_ID, archive.len()).await);
    let head = crate::uploads::tus_head(&ts.client, TEST_WORKSPACE_ID, &id).await;
    head.check_ok();
    assert_eq!(head.header("upload-offset"), "0");
    assert_eq!(head.header("upload-length"), archive.len().to_string());

    // Incomplete import: refused, and the upload stays open for the missing bytes.
    import_named(&ts, &id).await.check_bad_request();
    let part = put_part(&ts.client, TEST_WORKSPACE_ID, &id, 1, &archive).await;
    part.check_status(StatusCode::NO_CONTENT);
    // Under another workspace the upload is not there, as one that does not exist.
    let response = import_upload(&ts.client, ROOT_WORKSPACE_ID, &id).await;
    response.check_not_found();
    assert_eq!(response.error_message(), "upload not found");
    let response = import_upload(&ts.client2, TEST_WORKSPACE_ID, &id).await;
    response.check_status(StatusCode::NOT_FOUND);

    import_named(&ts, &id).await.check_ok();
    let again = import_named(&ts, &id).await;
    again.check_status(StatusCode::NOT_FOUND);

    // An upload of a file is not imported.
    let board = ts.create_board(TEST_WORKSPACE_ID, Open).await;
    let response =
        crate::uploads::tus_create_file(&ts.client, TEST_WORKSPACE_ID, &board.id, "a.bin", 3).await;
    let file_upload = upload_id(&response);
    let response = import_named(&ts, &file_upload).await;
    response.check_bad_request();
    assert_eq!(response.refused_at(), "/uploadId");
    ts.teardown().await;
}

/// An archive over a limit of what it unpacks to is 413 with the limit, and nothing of
/// it is stored. An entry that is too large says so by its reason; the count of the
/// entries has none.
#[tokio::test]
async fn an_archive_over_its_limits_stores_nothing() {
    let setup = Setup::native().configure(|config| config.max_file_bytes = 1000);
    let ts = setup.start().await.init_basic().await;
    let before = boards_of(&ts).await.len();

    let file = vec![7; 1001];
    let too_large_file = archive_with(&[("b1/large.bin", &file)], Deflated);
    let response = import_of(&ts, &too_large_file).await;
    response.check_status(StatusCode::PAYLOAD_TOO_LARGE);
    let problem = response.check_problem();
    let kind = "/problems/archive-entry-too-large";
    assert_eq!(problem["type"], kind, "{problem}");
    assert_eq!(problem["reason"], "archive_entry_too_large", "{problem}");
    assert_eq!(problem["limit"], 1000, "{problem}");

    let names: Vec<String> = (0..10_000).map(|index| format!("b1/{index}.bin")).collect();
    let many: Vec<(&str, &[u8])> = names.iter().map(|name| (name.as_str(), &b""[..])).collect();
    let too_many = archive_with(&many, Stored);
    let response = import_of(&ts, &too_many).await;
    response.check_status(StatusCode::PAYLOAD_TOO_LARGE);
    let problem = response.check_problem();
    assert_eq!(problem["limit"], json!(10_000));
    assert_eq!(problem.get("reason"), None, "{problem}");

    // An end record that declares fewer entries than the archive has changes nothing:
    // the entries are counted by their headers before the directory is read.
    let mut forged = too_many.clone();
    let end = forged.windows(4).rposition(|four| four == b"PK\x05\x06");
    let end = end.expect("an end record");
    forged[end + 8..end + 12].copy_from_slice(&[5, 0, 5, 0]);
    let response = import_of(&ts, &forged).await;
    response.check_status(StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(response.value()["limit"], json!(10_000));

    let spaces = vec![b' '; JSONL_LIMIT + 1];
    let large_jsonl = zip_of(Deflated, &[VERSION, ("b1/container.jsonl", &spaces)]);
    let response = import_of(&ts, &large_jsonl).await;
    response.check_status(StatusCode::PAYLOAD_TOO_LARGE);
    let problem = response.check_problem();
    assert_eq!(problem["reason"], "archive_entry_too_large", "{problem}");
    assert_eq!(problem["limit"], JSONL_LIMIT, "{problem}");

    assert_eq!(boards_of(&ts).await.len(), before, "no board was made");
    assert_eq!(staged(&ts), [""; 0], "nothing stays");
    ts.teardown().await;
}

/// What an import that gave up leaves: no board, no object marked as being written, and
/// no staging directory.
async fn assert_given_up(ts: &TestServer, boards_before: usize, why: &str) {
    assert_eq!(boards_of(ts).await.len(), boards_before, "no board ({why})");
    let housekeeping = ts.app.housekeeping();
    let loose = housekeeping.store().loose_objects().await;
    let loose = loose.expect("listed").into_iter();
    let writing: Vec<_> = loose
        .filter(|object| object.state == LooseState::Writing)
        .collect();
    assert_eq!(writing, [], "nothing is being written ({why})");
    let staging = entries(&ts.app.config().tmp_dir()).into_iter();
    let staging: Vec<String> = staging
        .filter(|name| name.starts_with("import-stage-"))
        .collect();
    assert_eq!(staging, [""; 0], "no staging directory ({why})");
}

/// An import whose second file cannot be written, or would take the organization past
/// its storage, gives up the first one too, and leaves nothing.
#[tokio::test]
async fn an_import_whose_second_file_fails_leaves_nothing() {
    let setup = Setup::native().configure(|config| {
        config.max_file_bytes = 1000;
        config.max_org_storage_bytes = 1500;
    });
    let ts = setup.start().await.init_basic().await;
    let before = boards_of(&ts).await.len();
    let pair =
        |file: &[u8]| archive_with(&[("b1/first.bin", file), ("b1/second.bin", file)], Stored);

    let two = pair(&incompressible(400));
    let faults = ts.app.files().faults();
    let faults = faults.expect("a test's storage takes faults");
    faults.fail_after(FaultyOp::Write, 1, 1);
    let response = import_of(&ts, &two).await;
    assert!(response.status.is_server_error(), "{}", response.text());
    assert_given_up(&ts, before, "a write failed").await;

    let past_the_room = pair(&incompressible(800));
    let response = import_of(&ts, &past_the_room).await;
    response.check_status(StatusCode::INSUFFICIENT_STORAGE);
    assert_eq!(response.check_problem()["reason"], json!("storage_full"));
    assert_given_up(&ts, before, "past the storage").await;
    ts.teardown().await;
}

/// The open uploads of a user hold back at most twice the larger of the two limits, a
/// file's and an archive's, and an archive counts toward it as a file does.
#[tokio::test]
async fn the_share_of_a_user_is_twice_the_larger_limit() {
    let setup = Setup::native().configure(|config| {
        config.max_file_bytes = 1000;
        config.max_import_bytes = 2000;
        config.max_pending_upload_bytes = 100_000;
    });
    let ts = setup.start().await.init_basic().await;
    let board = ts.create_board(TEST_WORKSPACE_ID, Open).await;
    let open_file = |size: usize| {
        crate::uploads::tus_create_file(&ts.client, TEST_WORKSPACE_ID, &board.id, "a.bin", size)
    };
    open_file(1000).await.check_created();
    open_file(1000).await.check_created();
    let opened = open_import(&ts.client, TEST_WORKSPACE_ID, 2000).await;
    opened.check_created();
    let response = open_file(1).await;
    response.check_status(StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(response.error_reason(), "uploads_pending");
    let response = open_import(&ts.client, TEST_WORKSPACE_ID, 1).await;
    response.check_status(StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(response.error_reason(), "uploads_pending");
    ts.teardown().await;
}

/// With the files in S3, an archive's parts are still kept on the server's disk (the
/// import reads it at random), and its files go to the bucket.
#[tokio::test]
#[ignore = "needs an S3-compatible server: set FVOCI_S3_TEST_ENDPOINT and FVOCI_S3_TEST_BUCKET"]
async fn with_s3_an_archive_is_received_on_the_disk() {
    let ts = crate::uploads::s3_server().await;
    let board = ts.create_board(TEST_WORKSPACE_ID, Open).await;
    let card_id = card_of(&ts, &board.id).await;
    let response = crate::files::upload(&ts.client, &board.id, "a.bin", b"in the bucket").await;
    response.check_created();
    let file_id = crate::files::uploaded_id(&response);
    let attachment = attachment(&board.id, &card_id, &file_id);
    crate::blocks::insert_one(&ts.client, &attachment).await;
    let archive = exported(&ts, &board.id).await.body;

    let id = upload_id(&open_import(&ts.client, TEST_WORKSPACE_ID, archive.len()).await);
    let uploads = ts.app.store().uploads_to_clean_up(i64::MAX, 0).await;
    let mut uploads = uploads.expect("the uploads are read").into_iter();
    let opened = uploads.find(|upload| upload.id == id);
    let opened = opened.expect("the upload is open");
    assert_eq!(opened.multipart_id, "", "no multipart upload in the bucket");
    let part = put_part(&ts.client, TEST_WORKSPACE_ID, &id, 1, &archive).await;
    part.check_status(StatusCode::NO_CONTENT);
    let on_the_disk = uploads_dir(&ts).join(format!("{id}.archive")).exists();
    assert!(on_the_disk, "the staged archive is on the disk");

    let before = boards_of(&ts).await.len();
    import_named(&ts, &id).await.check_ok();
    let boards = boards_of(&ts).await;
    assert_eq!(boards.len(), before + 1, "the board is made");
    assert_eq!(staged(&ts), [""; 0], "nothing stays");
    ts.teardown().await;
}

/// A `version.json` at the root that is too large to be one is no archive of this
/// server's (400); one inside a board's directory is a file like any other.
#[tokio::test]
async fn a_large_version_json_is_no_archive() {
    let ts = Setup::native().start().await.init_basic().await;
    let mut version = VERSION.1.to_vec();
    version.resize(65 * 1024, b' ');
    let large_root = zip_of(Deflated, &[("version.json", &version)]);
    import_of(&ts, &large_root).await.check_bad_request();

    let nested = archive_with(&[("b1/version.json", &version)], Deflated);
    import_of(&ts, &nested).await.check_ok();
    ts.teardown().await;
}

/// A user runs one import at a time and the server `max_concurrent_imports` (2): over
/// either, the import is 429 with a reason, and the upload stays to be imported again.
#[tokio::test]
async fn imports_run_one_per_user_and_two_on_the_server() {
    let ts = Setup::native().start().await.init_basic().await;
    let board = ts.create_board(TEST_WORKSPACE_ID, Private).await;
    let archive = exported(&ts, &board.id).await;
    archive.check_ok();
    let me = ts.client.me().await;
    let (first, root) = (&ts.client, ROOT_WORKSPACE_ID);
    let opened = upload_id(&open_import(first, root, archive.body.len()).await);
    let part = put_part(first, root, &opened, 1, &archive.body).await;
    part.check_no_content();

    let mine = ts.app.start_import(&me.id).expect("a place for user1");
    let response = import_upload(first, root, &opened).await;
    response.check_status(StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(response.error_reason(), "import_running");
    drop(mine);
    let one = ts.app.start_import(&new_id()).expect("a place");
    let other = ts.app.start_import(&new_id()).expect("another place");
    let response = import_upload(first, root, &opened).await;
    response.check_status(StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(response.error_reason(), "server_imports_busy");
    // Another user's upload is not there for whoever names it, full server or not.
    let response = import_upload(&ts.client2, root, &opened).await;
    response.check_not_found();

    drop(one);
    drop(other);
    import_upload(first, root, &opened).await.check_ok();
    ts.teardown().await;
}

/// Native archives with duplicate `(dir, "container.jsonl")` or duplicate `(dir, filename)`
/// entries are rejected with 400 before staging any files or creating boards.
#[tokio::test]
async fn duplicate_entries_in_native_archive_are_refused_with_400() {
    let ts = Setup::native().start().await.init_basic().await;
    let before = boards_of(&ts).await.len();
    let board = board_line("b1", "Dup");

    // Case 1: duplicate `(dir, "container.jsonl")` via normalized path alias.
    let line = format!("{board}\n");
    let line = line.as_bytes();
    let twice = [
        VERSION,
        ("b1/container.jsonl", line),
        ("./b1/container.jsonl", line),
    ];
    let dup_jsonl = zip_of(zip::CompressionMethod::default(), &twice);
    import_of(&ts, &dup_jsonl).await.check_bad_request();

    // Case 2: duplicate `(dir, "photo.png")` via normalized path alias.
    let twice: [(&str, &[u8]); 2] = [("b1/photo.png", b"one"), ("./b1/photo.png", b"two")];
    let dup_file = archive_of(&board, &twice, Deflated);
    import_of(&ts, &dup_file).await.check_bad_request();

    assert_eq!(boards_of(&ts).await.len(), before, "zero boards created");
    let loose = ts.app.store().loose_objects().await.expect("loose");
    assert_eq!(loose, Vec::new(), "zero orphan staged objects");
    ts.teardown().await;
}

fn oversized_after_rename_native_zip() -> Vec<u8> {
    // Build a valid body (~4,194,007 bytes <= 4 MiB) with 1 text node + 12 short-ID images
    // (`"1.png"` -> 47-char `<secret>.png`, adding +504 bytes > 4 MiB after rename!).
    let big_text = "a".repeat(fvoci_model::BODY_MAX_BYTES - 900);
    let mut content = vec![json!({
        "type": "paragraph",
        "content": [{ "type": "text", "text": big_text }]
    })];
    for _ in 0..12 {
        content.push(json!({ "type": "image", "attrs": { "fileId": "1.png" } }));
    }
    let doc = json!({ "type": "doc", "content": content });
    let fits = fvoci_model::Body::parse(doc.clone()).is_ok();
    assert!(fits, "pre-rename body fits within BODY_MAX_BYTES");

    let card = json!({"type": "block", "data": {
        "id": "c1", "containerId": "b2", "parentId": "", "type": "card", "title": "Big",
        "fields": {}, "body": doc, "createdAt": 1, "updatedAt": 1,
    }});
    let first = format!("{}\n", board_line("b1", "Valid First"));
    let second = format!("{}\n{card}\n", board_line("b2", "Overflow Second"));
    let entries: [(&str, &[u8]); 4] = [
        VERSION,
        ("b1/container.jsonl", first.as_bytes()),
        ("b2/container.jsonl", second.as_bytes()),
        ("b2/1.png", b"\x89PNG\r\n\x1a\n"),
    ];
    zip_of(Deflated, &entries)
}

/// When renaming short placeholder file IDs or cross-board references pushes a block's
/// serialized body past `BODY_MAX_BYTES`, native import and staged Notion import reject
/// with 400, roll back all boards in the transaction, and clean up staged files.
#[tokio::test]
async fn body_exceeding_max_bytes_after_file_rename_is_rejected_and_rolled_back() {
    let ts = Setup::native().start().await.init_basic().await;
    let before = boards_of(&ts).await.len();
    let native_zip = oversized_after_rename_native_zip();

    import_of(&ts, &native_zip).await.check_bad_request();
    let boards = boards_of(&ts).await.len();
    assert_eq!(
        boards, before,
        "multi-board transaction rolled back completely"
    );
    let loose = ts.app.store().loose_objects().await.expect("loose");
    let doomed_only = loose.into_iter().all(|obj| obj.attempts == 0);
    assert!(doomed_only, "staged native files cleaned up on rollback");

    // Staged Notion ZIP import: Markdown page near 4 MiB with local images (`asset00001.png` -> 47 chars).
    let md_images = "![](p.png)\n\n".repeat(20);
    let md_text = "b".repeat(fvoci_model::BODY_MAX_BYTES - 1500);
    let md = format!("# Big Page\n\n{md_text}\n\n{md_images}");
    let page = ("Page 11111111111111111111111111111111.md", md.as_bytes());
    let notion_zip = zip_of(Stored, &[page, ("p.png", b"\x89PNG\r\n\x1a\n")]);
    let importer_id = ts.client.me().await.id;
    let request = fvoci_server::app::TusCreateRequest {
        purpose: fvoci_model::UploadPurpose::Import,
        container_id: String::new(),
        workspace_id: TEST_WORKSPACE_ID.to_owned(),
        filename: fvoci_model::CleanFilename::parse("notion.zip").expect("name"),
        size: u64::try_from(notion_zip.len()).expect("size"),
        content_type: "application/zip".to_owned(),
    };
    let upload = ts.app.create_tus_upload(&importer_id, request).await;
    let upload = upload.expect("upload created");
    let part = put_part(&ts.client, TEST_WORKSPACE_ID, &upload.id, 1, &notion_zip).await;
    part.check_status(StatusCode::NO_CONTENT);
    let archive_path = uploads_dir(&ts).join(format!("{}.archive", upload.id));
    let notion = fvoci_server::app::ImportFormat::Notion;
    let done = ts
        .app
        .import_upload_with_format(&upload, &archive_path, notion);
    // The staged Notion import whose body is past `BODY_MAX_BYTES` after the rename.
    let err = done
        .await
        .expect_err("the staged Notion import is rejected");
    assert_eq!(err.kind(), fvoci_server::error::ErrorKind::BadRequest);
    let wikis = ts
        .client
        .get(&format!("/w/{TEST_WORKSPACE_ID}/wikis"))
        .await;
    let wikis: Vec<Value> = wikis.ok_json();
    assert!(wikis.is_empty(), "staged wiki rolled back");
    assert_eq!(
        boards_of(&ts).await.len(),
        before,
        "staged import rolled back"
    );

    ts.teardown().await;
}

/// The line of the second user's membership, as an editor, of the board `b1`.
fn member_line(user: &str) -> String {
    let member = json!({
        "type": "containerMember",
        "data": {"containerId": "b1", "userId": user, "role": "editor"}
    });
    format!("{member}\n")
}

/// `container × containerMember` amplification (>64 containers per `container.jsonl`
/// or >10,000 member lines) is rejected immediately with 413 `archive_too_large` and
/// leaves zero DB rows, files, or upload temp residue.
#[tokio::test]
async fn native_archive_container_member_amplification_is_rejected_with_413_and_zero_residue() {
    let ts = Setup::native().start().await.init_basic().await;
    let user2_id = ts.client2.me().await.id;
    let before_boards = boards_of(&ts).await.len();
    let store = ts.app.store();
    let before_files = store.count_rows("files").await.expect("files");

    // 1. 65 container lines in one `container.jsonl` (> MAX_CONTAINERS_PER_ENTRY = 64) -> 413.
    let line = |idx: i32| format!("{}\n", board_line(&format!("b{idx}"), "Amplify"));
    let lines_65: String = (0..65).map(line).collect();
    let too_many_containers = archive_of_lines("b0", &lines_65);
    let r1 = import_of(&ts, &too_many_containers).await;
    assert_eq!(r1.status, StatusCode::PAYLOAD_TOO_LARGE, "{}", r1.text());
    // The reason of the amplification of containers.
    assert_eq!(r1.error_reason(), "archive_too_large", "containers");

    // 2. 10,001 `containerMember` lines in one `container.jsonl` (> MAX_MEMBER_LINES = 10_000) -> 413.
    let members = member_line(&user2_id).repeat(10_001);
    let many_members = format!("{}\n{members}", board_line("b1", "Members"));
    let too_many_members = archive_of_lines("b1", &many_members);
    let r2 = import_of(&ts, &too_many_members).await;
    assert_eq!(r2.status, StatusCode::PAYLOAD_TOO_LARGE, "{}", r2.text());
    // The reason of the amplification of member lines.
    assert_eq!(r2.error_reason(), "archive_too_large", "member lines");

    let boards = boards_of(&ts).await.len();
    assert_eq!(boards, before_boards, "zero containers created");
    let files = store.count_rows("files").await.expect("files");
    assert_eq!(files, before_files, "zero files created");
    assert!(staged(&ts).is_empty(), "zero upload temp files");
    let loose = store.loose_objects().await.expect("loose");
    assert!(loose.is_empty(), "zero loose_objects residue");
    ts.teardown().await;
}

/// 1,000 duplicate `containerMember` lines deduplicate to a single membership (`200 OK`),
/// normal export/import round-trips cleanly, and a view of a version 1 archive with a
/// key that no view has is rejected with `400 Bad Request`.
#[tokio::test]
async fn native_archive_deduplicates_members_round_trips_and_rejects_retired_v1_view_keys() {
    let ts = Setup::native().start().await.init_basic().await;
    let user2_id = ts.client2.me().await.id;

    // 1,000 duplicate `containerMember` lines for `user2_id` -> 200 OK with 1 membership for user2.
    let members = member_line(&user2_id).repeat(1_000);
    let dup_jsonl = format!("{}\n{members}", board_line("b1", "Deduped Board"));
    let dup_archive = archive_of_lines("b1", &dup_jsonl);
    import_of(&ts, &dup_archive).await.check_ok();
    let created = boards_where(&ts, |b| b.title == "Deduped Board").await;
    let created = created.first().expect("deduped board imported");
    let members = format!("{TEST_WS}/containers/{}/members", created.id);
    let members: Vec<Value> = ts.client.get(&members).await.ok_json();
    let of_user2 = |m: &&Value| m["userId"].as_str() == Some(user2_id.as_str());
    let memberships = members.iter().filter(of_user2).count();
    // 1,000 duplicate member lines produce a single membership.
    assert_eq!(memberships, 1, "a single membership: {members:?}");

    // Normal export -> import round-trip.
    let exported = exported(&ts, &created.id).await;
    exported.check_ok();
    let before_rt = boards_of(&ts).await.len();
    import_of(&ts, &exported.body).await.check_ok();
    assert_eq!(boards_of(&ts).await.len(), before_rt + 1);

    // Any unknown key outside `SHARED_VIEW_MEMBERS` on a view block is rejected with 400,
    // and oversized unknown keys are truncated so 400 problem details stay bounded.
    let oversized_ascii = "k".repeat(65_536);
    let oversized_utf8 = "가".repeat(1_024);
    let retired = "cardOrder hiddenOptionIds visibleOptionIds collapsedOptionIds kanbanCalculations \
        defaultPropertyIds groupById sortOptions datePropertyId unknownCustomField";
    let oversized = [oversized_ascii.as_str(), oversized_utf8.as_str()];
    for unknown_key in retired.split(' ').chain(oversized) {
        let view = json!({"type": "block", "data": {"id": "v1", "containerId": "b1", "type": "view", "title": "Board", "fields": {unknown_key: []}, "createdAt": 1, "updatedAt": 1}});
        let bad_jsonl = format!("{}\n{view}\n", board_line("b1", "Legacy View"));
        let bad_archive = archive_of_lines("b1", &bad_jsonl);
        let resp = import_of(&ts, &bad_archive).await;
        resp.check_bad_request();
        assert!(resp.body.len() < 1024, "body len {}", resp.body.len());
    }

    ts.teardown().await;
}

/// The times an archive gives its board, its cards and their edits are not kept: at
/// either end of `i64` (which PostgreSQL would keep as `infinity`), past the last time a
/// JavaScript `Date` holds, or before the epoch, the import is made at the server's now
/// and no card is marked edited.
#[tokio::test]
async fn an_archives_times_at_and_past_the_ends_are_made_now() {
    let ts = Setup::native().start().await.init_basic().await;
    let ends = [i64::MAX, i64::MIN, fvoci_model::MAX_TIME_MILLIS + 1, -1];
    let places = ["board", "card", "edited"].into_iter();
    for (place, value) in places.flat_map(|place| ends.map(|value| (place, value))) {
        let at = |here: &str, otherwise: i64| if place == here { value } else { otherwise };
        let board = json!({"type": "container", "data": {
            "id": "b1", "workspaceId": TEST_WORKSPACE_ID, "visibility": "private", "title": "T",
            "createdAt": at("board", 1), "updatedAt": 1,
        }});
        let card = json!({"type": "block", "data": {
            "id": "c1", "containerId": "b1", "parentId": "", "type": "card", "title": "C",
            "fields": {}, "createdAt": at("card", 1), "updatedAt": 1, "editedAt": at("edited", 0),
        }});
        let bytes = archive_of_lines("b1", &format!("{board}\n{card}\n"));
        let before = fvoci_server::auth::now_millis();
        let answer = import_of(&ts, &bytes).await;
        let taken = answer.status == StatusCode::OK;
        assert!(taken, "{place} {value}: {}", answer.text());
        let now = before..=fvoci_server::auth::now_millis();
        let board_id = answer.value()["containerIds"][0]
            .as_str()
            .map(str::to_owned);
        let board_id = board_id.expect("the board made");
        let made = boards_where(&ts, |board| board.id == board_id).await;
        let made = made.first().expect("the board is listed").created_at;
        let made_now = now.contains(&made);
        assert!(
            made_now,
            "{place} {value}: the board is made now, not at {made}"
        );
        let blocks = crate::blocks::blocks_of(&ts.client, &board_id).await;
        let cards = blocks.iter();
        let cards: Vec<&Block> = cards
            .filter(|block| block.block_type == BlockType::Card)
            .collect();
        assert_eq!(cards.len(), 1, "{place} {value}: the card");
        let (created, edited) = (cards[0].created_at, cards[0].edited_at);
        let untouched = now.contains(&created) && edited == 0;
        // The card is made now and not edited.
        assert!(untouched, "{place} {value}: the card: {created} {edited}");
    }
    ts.teardown().await;
}
