//! Archive export and import.
use std::io::{Cursor, Read as _, Write as _};
use std::time::Duration;

use crate::blocks::child_of;
use crate::common::ROOT_WS;
use crate::common::TEST_WS;
use crate::common::{ApiResponse, Client, ROOT_WORKSPACE_ID, Setup, TEST_WORKSPACE_ID, TestServer};
use crate::files::{attach, key_of, save_raw_file_record, uploaded_id};
use fvoci_model::{Block, BlockType, Container, ContainerVisibility, new_id};
use fvoci_server::auth::secret::new_secret;
use reqwest::StatusCode;
use serde_json::{Value, json};
use zip::write::SimpleFileOptions;

type Zip = zip::ZipArchive<Cursor<Vec<u8>>>;

/// The header of an archive this server reads.
const VERSION_0: &str = r#"{"version":0,"date":1}"#;

/// The identifier of the first card of `board_id` of the test workspace.
pub(crate) async fn first_card_id(client: &Client, board_id: &str) -> String {
    let path = format!("{TEST_WS}/boards/{board_id}/cards");
    let cards: Vec<Value> = client.get(&path).await.ok_json();
    let id = cards[0]["id"].as_str();
    id.expect("a card has an id").to_owned()
}

/// The first card of `board_id` of the test workspace as `getCard` answers it, its body
/// with it.
async fn first_card(client: &Client, board_id: &str) -> Value {
    let id = first_card_id(client, board_id).await;
    client.get(&format!("{TEST_WS}/cards/{id}")).await.ok_json()
}

/// Makes a card of the test workspace as the first user, and returns it.
async fn make_card(ts: &TestServer, board: &Container, card: Value) -> fvoci_model::Card {
    let path = format!("{TEST_WS}/boards/{}/cards", board.id);
    ts.client.post(&path, &card).await.created_json()
}

/// Uploads a file to a board of the test workspace as the first user.
async fn upload(ts: &TestServer, board: &Container, name: &str, bytes: &[u8]) -> String {
    uploaded_id(&crate::files::upload(&ts.client, &board.id, name, bytes).await)
}

fn file_path(board: &Container, file_id: &str) -> String {
    format!("{TEST_WS}/containers/{}/files/{file_id}", board.id)
}

/// An attachment of the card that names `file`, or no file.
fn attachment(board: &Container, card_id: &str, file: Option<&str>) -> Block {
    let named = file.map(|file| ("fileId".to_owned(), json!(file)));
    let card = Block {
        id: card_id.to_owned(),
        container_id: board.id.clone(),
        ..Block::default()
    };
    Block {
        fields: named.into_iter().collect(),
        ..child_of(&card, BlockType::Attachment, "")
    }
}

/// `blocks` stored by the application layer as they are, as an older server may have
/// left them: an attachment route takes only a file recorded on the board.
async fn stored_as_they_are(ts: &TestServer, blocks: &mut [Block]) {
    let user_id = ts.stranger().await;
    let quietly = fvoci_server::app::ChangeNotification::Suppress;
    let stored = ts.app.insert_blocks_unchecked(blocks, &user_id, quietly);
    stored.await.expect("the blocks are stored");
}

/// `GET /containers/{id}/archive/export` for a board.
pub(crate) async fn export_board(client: &Client, board: &Container) -> ApiResponse {
    let (workspace_id, id) = (&board.workspace_id, &board.id);
    let path = format!("/w/{workspace_id}/containers/{id}/archive/export");
    client.get(&path).await
}

/// The archive of a board, as the first user has it.
async fn exported(ts: &TestServer, board: &Container) -> Vec<u8> {
    let response = export_board(&ts.client, board).await;
    response.check_ok();
    response.body
}

/// Imports archive bytes into a workspace via TUS v1.0.0 (`purpose=import`) + `importArchive`.
pub(crate) async fn import(client: &Client, workspace_id: &str, bytes: &[u8]) -> ApiResponse {
    let opened =
        crate::uploads::tus_create_import(client, workspace_id, "archive.fvoci", bytes.len()).await;
    if opened.status != StatusCode::CREATED {
        return opened;
    }
    let upload_id = opened.header("fvoci-upload-id");
    let mut offset = 0usize;
    let slices: Vec<&[u8]> = if bytes.is_empty() {
        vec![&[]]
    } else {
        bytes.chunks(fvoci_model::BLOB_PART_BYTES).collect()
    };
    for part in slices {
        let sent = tus_patch(client, workspace_id, &upload_id, offset, part).await;
        if sent.status != StatusCode::NO_CONTENT {
            return sent;
        }
        offset += part.len();
    }
    import_upload(client, workspace_id, &upload_id).await
}

/// `importArchive` of an upload.
pub(crate) async fn import_upload(
    client: &Client,
    workspace_id: &str,
    upload_id: &str,
) -> ApiResponse {
    let path = format!("/w/{workspace_id}/archive/import");
    client.post(&path, &json!({"uploadId": upload_id})).await
}

/// Sends a TUS v1.0.0 `PATCH` slice at `offset` with `Upload-Checksum: sha256 <base64>`.
pub(crate) async fn tus_patch(
    client: &Client,
    workspace_id: &str,
    upload_id: &str,
    offset: usize,
    bytes: &[u8],
) -> ApiResponse {
    let cs = crate::uploads::tus_checksum(bytes);
    crate::uploads::tus_patch(client, workspace_id, upload_id, offset, bytes, Some(&cs)).await
}

/// Compatibility alias sending a single full-body TUS `PATCH` at offset 0.
pub(crate) async fn put_part(
    client: &Client,
    workspace_id: &str,
    upload_id: &str,
    _n: usize,
    bytes: &[u8],
) -> ApiResponse {
    tus_patch(client, workspace_id, upload_id, 0, bytes).await
}

/// Makes a board with one card for the first client.
pub(crate) async fn board_with_card(ts: &TestServer, workspace_id: &str) -> Container {
    let open = ContainerVisibility::Open;
    let board = ts.create_board(workspace_id, open).await;
    let card = crate::blocks::new_block(&board.id, BlockType::Card, "a card for export");
    crate::blocks::insert_in(&ts.client, workspace_id, &board.id, &[card]).await;
    board
}

/// The boards of a workspace that the first client sees.
pub(crate) async fn boards_of(ts: &TestServer) -> Vec<Container> {
    boards_in(ts, TEST_WORKSPACE_ID).await
}

async fn boards_in(ts: &TestServer, workspace_id: &str) -> Vec<Container> {
    let path = format!("/w/{workspace_id}/boards");
    ts.client.get(&path).await.ok_json()
}

/// Imports the archive of one board as the first user, and returns the board it makes.
async fn imported(ts: &TestServer, workspace_id: &str, archive: &[u8]) -> Container {
    let before = boards_in(ts, workspace_id).await;
    let response = import(&ts.client, workspace_id, archive).await;
    response.check_ok();
    let mut boards = boards_in(ts, workspace_id).await;
    boards.retain(|board| before.iter().all(|old| old.id != board.id));
    assert_eq!(boards.len(), 1, "one board was made");
    boards.remove(0)
}

fn unzip(archive: &[u8]) -> Zip {
    zip::ZipArchive::new(Cursor::new(archive.to_vec())).expect("a zip")
}

/// The names of the entries, sorted.
fn names_in(archive: &Zip) -> Vec<String> {
    let names = archive.file_names();
    let names = names.map(|name| name.expect("an entry's name").into_owned());
    let mut names: Vec<String> = names.collect();
    names.sort_unstable();
    names
}

fn content_of(archive: &mut Zip, entry: &str) -> Vec<u8> {
    let mut content = Vec::new();
    let mut entry = archive.by_name(entry).expect("the entry is there");
    entry.read_to_end(&mut content).expect("the entry is read");
    content
}

/// The lines of the board's `container.jsonl` in an archive. The first is the board's own.
fn lines_of(archive: &mut Zip, board: &Container) -> Vec<Value> {
    let lines = content_of(archive, &format!("{}/container.jsonl", board.id));
    let lines = serde_json::Deserializer::from_slice(&lines).into_iter();
    lines.map(|line| line.expect("a JSON line")).collect()
}

/// A ZIP of `entries`, by name and content, stored as they are.
fn zip_of(entries: &[(&str, &str)]) -> Vec<u8> {
    let stored = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, content) in entries {
        writer.start_file(*name, stored).expect("start");
        writer.write_all(content.as_bytes()).expect("write");
    }
    writer.finish().expect("finish").into_inner()
}

/// The line of a board in an archive, with `more` members.
fn board_line(id: &str, more: Value) -> Value {
    let mut board = json!({"id": id, "workspaceId": TEST_WORKSPACE_ID, "visibility": "private",
        "title": id, "createdAt": 1, "updatedAt": 1});
    let members = board.as_object_mut().expect("an object");
    members.extend(serde_json::from_value::<fvoci_model::JsonMap>(more).expect("an object"));
    json!({"type": "container", "data": board})
}

/// The line of a block in an archive, titled by its identifier.
fn block_line(board_id: &str, id: &str, parent_id: &str, block_type: &str) -> Value {
    json!({"type": "block", "data": {
        "id": id, "containerId": board_id, "parentId": parent_id, "type": block_type,
        "title": id, "createdAt": 1, "updatedAt": 1,
    }})
}

fn jsonl(lines: &[Value]) -> String {
    let ended = |line: &Value| [line.to_string(), "\n".to_owned()];
    lines.iter().flat_map(ended).collect()
}

/// An archive of version 0 of the board `b1`, of these lines.
fn archive_of(lines: &[Value]) -> Vec<u8> {
    zip_of(&[
        ("version.json", VERSION_0),
        ("b1/container.jsonl", &jsonl(lines)),
    ])
}

/// Exporting a single board and re-importing it preserves its card; one without blocks
/// comes back as a board without blocks.
#[tokio::test]
async fn export_single_board_round_trips() {
    let ts = Setup::native().start().await.init_basic().await;
    let open = ContainerVisibility::Open;
    let empty = ts.create_board(TEST_WORKSPACE_ID, open).await;
    let with_card = board_with_card(&ts, TEST_WORKSPACE_ID).await;
    for (board, expected) in [(empty, vec![]), (with_card, vec!["a card for export"])] {
        let copy = imported(&ts, ROOT_WORKSPACE_ID, &exported(&ts, &board).await).await;
        let blocks = ts.app.blocks_for_container(&copy.id).await;
        let blocks = blocks.expect("the imported blocks");
        let mut titles: Vec<&str> = blocks.iter().map(|block| block.title.as_str()).collect();
        titles.retain(|title| !title.is_empty());
        assert_eq!(titles, expected, "of {} blocks", blocks.len());
        assert_eq!(blocks.is_empty(), expected.is_empty(), "without blocks");
    }
    ts.teardown().await;
}

/// A view stored with a member no view has any more (`cardOrder`, as a board stored
/// before may hold) leaves the server without it: `getBoardViews`, `getBoardView` and
/// the archive, which the server then imports, as it refuses an archive with it.
#[tokio::test]
async fn a_view_stored_with_a_retired_member_leaves_without_it_and_round_trips() {
    let ts = Setup::native().start().await.init_basic().await;
    let board = board_with_card(&ts, TEST_WORKSPACE_ID).await;
    let views = format!("{TEST_WS}/boards/{}/views", board.id);
    let view = json!({"title": "Old", "viewType": "board"});
    let made: Value = ts.client.post(&views, &view).await.created_json();
    let view_id = made["view"]["id"].as_str().expect("a view");
    let set = "jsonb_set(fields, '{cardOrder}', '[\"a\"]')";
    let statement = format!("UPDATE blocks SET fields = {set} WHERE id = '{view_id}'");
    let stored = ts.app.store().system().execute_unchecked(&statement).await;
    stored.expect("the old member stored");

    let listed: Vec<Value> = ts.client.get(&views).await.ok_json();
    let mut listed = listed.iter();
    let old = listed.find(|view| view["id"] == view_id);
    let old = old.expect("the view is listed");
    assert_eq!(old["fields"].get("cardOrder"), None, "getBoardViews");
    let one: Value = ts.client.get(&format!("{views}/{view_id}")).await.ok_json();
    assert_eq!(one["fields"].get("cardOrder"), None, "getBoardView");
    assert_eq!(one["title"], "Old");
    imported(&ts, ROOT_WORKSPACE_ID, &exported(&ts, &board).await).await;
    ts.teardown().await;
}

/// An archive export carries the expected binary download and attachment headers. Its body
/// is a ZIP of version 0 with the container's directory, where the lines of
/// `container.jsonl` keep the contract's field name: a block and a member name their
/// container `containerId`, never `boardId`.
#[tokio::test]
async fn export_has_the_download_headers_and_the_lines_of_the_board() {
    let ts = Setup::native().start().await.init_basic().await;
    let board = board_with_card(&ts, TEST_WORKSPACE_ID).await;
    let response = export_board(&ts.client, &board).await;
    response.check_ok();
    let content_type = response.header("content-type");
    assert_eq!(content_type, "application/octet-stream");
    let encoding = response.header("content-transfer-encoding");
    assert_eq!(encoding, "binary", "transfer encoding");
    let disposition = response.header("content-disposition");
    let named = disposition.strip_prefix("attachment; filename=\"archive-");
    let named = named.unwrap_or_else(|| panic!("disposition: {disposition}"));
    let extension = std::path::Path::new(named).extension();
    assert!(extension.is_some_and(|ext| ext == "fvoci"), "{disposition}");

    let mut zip = unzip(&response.body);
    let version = content_of(&mut zip, "version.json");
    let version: Value = serde_json::from_slice(&version).expect("JSON");
    assert_eq!(version["version"], 0, "{version}");
    let lines = lines_of(&mut zip, &board);
    for kind in ["container", "block", "containerMember"] {
        let mut of_kind = lines.iter().filter(|line| line["type"] == kind).peekable();
        assert!(of_kind.peek().is_some(), "a {kind} line: {lines:?}");
        for line in of_kind.filter(|_| kind != "container") {
            assert_eq!(line["data"]["containerId"], board.id, "{line}");
            assert!(line["data"].get("boardId").is_none(), "{line}");
        }
    }
    ts.teardown().await;
}

/// Export of a board is allowed for members and refused for non-members and anonymous
/// clients, and so is that of a workspace, a ZIP. Any signed-in user may import; an
/// anonymous one may not.
#[tokio::test]
async fn who_may_export_and_import() {
    let ts = Setup::native().start().await.init_basic().await;
    let board = board_with_card(&ts, TEST_WORKSPACE_ID).await;
    let archive = exported(&ts, &board).await;
    let nobody = ts.anonymous();
    export_board(&ts.client2, &board).await.check_forbidden();
    export_board(&nobody, &board).await.check_unauthorized();

    board_with_card(&ts, ROOT_WORKSPACE_ID).await;
    let workspace = format!("{ROOT_WS}/archive/export");
    let response = ts.client.get(&workspace).await;
    response.check_ok();
    unzip(&response.body);
    nobody.get(&workspace).await.check_unauthorized();

    let response = import(&ts.client2, ROOT_WORKSPACE_ID, &archive).await;
    response.check_ok();
    let response = import(&nobody, ROOT_WORKSPACE_ID, &archive).await;
    response.check_unauthorized();
    ts.teardown().await;
}

/// A hostile ZIP whose entry name escapes its directory is imported harmlessly: the file
/// name is reduced to its base, so nothing is written outside the uploads root, and the
/// orphan image (no board directory matches it) is skipped.
#[tokio::test]
async fn import_of_a_traversing_entry_is_harmless() {
    let ts = Setup::native().start().await.init_basic().await;
    let evil = ("board1/../../../evil.txt", "pwned");
    let bytes = zip_of(&[("version.json", VERSION_0), evil]);
    let response = import(&ts.client, ROOT_WORKSPACE_ID, &bytes).await;
    response.check_ok();
    ts.teardown().await;
}

/// What is no archive, one of a version this server does not read (ZIP version 1, 2, or 3,
/// line-based non-ZIP) or that names no version, one with retired lines and members, or with
/// an entry that cannot be read (here its checksum does not match) is refused before
/// anything of it is stored. Retired shapes are not normalized through a legacy
/// compatibility path.
#[tokio::test]
async fn archives_that_cannot_be_read_are_refused() {
    let ts = Setup::native().start().await.init_basic().await;
    let board = board_line("b1", json!({}));
    let lines = jsonl(std::slice::from_ref(&board));
    let headed = |header: &str| zip_of(&[("version.json", header), ("b1/container.jsonl", &lines)]);
    let former = json!({"type": "block", "data": {"id": "b1", "type": "board", "title": "Former",
        "createdAt": 1, "updatedAt": 1}});
    let former = format!("{{\"version\":1,\"date\":1}}\n{former}\n");
    let mut retired_board = board.clone();
    retired_board["type"] = json!("board");
    let legacy_flag = concat!("scheme", "Admin");
    let member = |kind: &str| {
        let member = json!({"containerId": "b1", "userId": "u1", (legacy_flag): true});
        archive_of(&[board.clone(), json!({"type": kind, "data": member})])
    };
    let with_option = |option: Value| {
        let status =
            json!({"id": "status", "name": "Status", "type": "select", "options": [option]});
        archive_of(&[board_line("b1", json!({"cardProperties": [status]}))])
    };
    let retired_color = concat!("prop", "ColorRed");
    let picture = ("b1/picture.png", "the bytes of a picture");
    let mut broken = zip_of(&[
        ("version.json", VERSION_0),
        ("b1/container.jsonl", &lines),
        picture,
    ]);
    let at = broken.windows(5).position(|window| window == b"bytes");
    broken[at.expect("the stored content")] = b'B';

    let before = boards_of(&ts).await.len();
    for (what, bytes) in [
        ("no zip", b"this is not a zip file".to_vec()),
        ("an empty zip", zip_of(&[])),
        (
            "version 99 alone",
            zip_of(&[("version.json", r#"{"version":99,"date":1}"#)]),
        ),
        ("version 1", headed(r#"{"version":1,"date":1}"#)),
        ("version 2", headed(r#"{"version":2,"date":1}"#)),
        ("version 3", headed(r#"{"version":3,"date":1}"#)),
        ("an empty header", headed("{}")),
        ("a header without version", headed(r#"{"date":1}"#)),
        ("a null version", headed(r#"{"version":null}"#)),
        ("an array for a header", headed("[0]")),
        ("no version.json", zip_of(&[("b1/container.jsonl", &lines)])),
        ("non-zip jsonl", former.into_bytes()),
        ("legacy board line", archive_of(&[retired_board])),
        ("legacy boardMember line", member("boardMember")),
        ("legacy containerMember flags", member("containerMember")),
        (
            "retired option value key",
            with_option(json!({"id": "o1", "value": "Open", "color": "red"})),
        ),
        (
            "retired option color prefix",
            with_option(json!({"id": "o1", "label": "Open", "color": retired_color})),
        ),
        ("a broken entry", broken),
    ] {
        let response = import(&ts.client, TEST_WORKSPACE_ID, &bytes).await;
        assert_eq!(response.status, StatusCode::BAD_REQUEST, "{what}");
        response.check_bad_request();
        let problem = response.problem_type();
        assert_eq!(problem, "/problems/bad-request", "{what}");
        assert_eq!(boards_of(&ts).await.len(), before, "{what}: no board made");
    }
    // The same board under version 0, its date left out, is an archive; and so is one with
    // an option of today.
    imported(&ts, TEST_WORKSPACE_ID, &headed(r#"{"version":0}"#)).await;
    let option = with_option(json!({"id": "o1", "label": "Open", "color": "red"}));
    imported(&ts, TEST_WORKSPACE_ID, &option).await;
    ts.teardown().await;
}

/// Two blocks that name the same file: it is written once, as an entry has a name of its
/// own. Found when an export of such a board failed. A third block's own file is
/// exported too.
#[tokio::test]
async fn export_of_a_board_whose_blocks_share_a_file() {
    let ts = Setup::native().start().await.init_basic().await;
    let board = board_with_card(&ts, TEST_WORKSPACE_ID).await;
    let card_id = first_card_id(&ts.client, &board.id).await;
    let shared = upload(&ts, &board, "shared.png", b"x").await;
    let own = upload(&ts, &board, "own.png", b"x").await;
    let naming = |file: &str| attachment(&board, &card_id, Some(file));
    crate::blocks::insert_one(&ts.client, &naming(&shared)).await;
    // Another block shares the file, and a third has one that only it shows.
    stored_as_they_are(&ts, &mut [naming(&shared), naming(&own)]).await;

    let mut files = names_in(&unzip(&exported(&ts, &board).await));
    files.retain(|name| !name.ends_with("/container.jsonl") && name != "version.json");
    let mut expected = [shared, own].map(|file| format!("{}/{file}", board.id));
    expected.sort_unstable();
    assert_eq!(files, expected, "one entry for each file");
    ts.teardown().await;
}

/// An archive carries the files that the images and file blocks of bodies show, and an
/// import points the bodies at the board's new files, under the names they were uploaded
/// with. An image block without a file, which an export used to answer with 500, is
/// exported as it is.
#[tokio::test]
async fn an_archive_carries_the_files_of_bodies() {
    let ts = Setup::native().start().await.init_basic().await;
    for kind in ["image", "file"] {
        let private = ContainerVisibility::Private;
        let board = ts.create_board(TEST_WORKSPACE_ID, private).await;
        let file_id = upload(&ts, &board, "picture.png", b"png").await;
        let body =
            json!({"type": "doc", "content": [{"type": kind, "attrs": {"fileId": file_id}}]});
        let card = make_card(&ts, &board, json!({"title": "Card", "body": body})).await;
        stored_as_they_are(&ts, &mut [attachment(&board, &card.id, None)]).await;

        let archive = exported(&ts, &board).await;
        let mut zip = unzip(&archive);
        let entries = names_in(&zip);
        let entry = format!("{}/{file_id}", board.id);
        assert!(entries.contains(&entry), "the {kind}'s file: {entries:?}");
        // The board's line records the original upload file name under `fileNames`.
        let names = &lines_of(&mut zip, &board)[0]["data"]["fileNames"];
        assert_eq!(names, &json!({ file_id.as_str(): "picture.png" }));

        let copy = imported(&ts, TEST_WORKSPACE_ID, &archive).await;
        let node = first_card(&ts.client, &copy.id).await["body"]["content"][0].clone();
        assert_eq!(node["type"], kind, "still the same node");
        let new_file = node["attrs"]["fileId"].as_str().expect("names a file");
        assert_ne!(new_file, file_id, "a file of the new board");
        let path = file_path(&copy, new_file);
        let file = ts.client.get(&path).await;
        file.check_ok();
        assert_eq!(file.body, b"png", "with the content of the old one");
        // Under the name it was uploaded with, which a file block shows, not its stored name.
        let info: Value = ts.client.get(&format!("{path}/info")).await.ok_json();
        assert_eq!(info["name"], "picture.png", "{info}");
    }
    ts.teardown().await;
}

/// An imported comment whose body shows an image is pointed at the new board's file
/// without being edited: it says no `editedAt` and has no versions, as the archive
/// carries none.
#[tokio::test]
async fn an_imported_comment_with_an_image_is_not_edited() {
    let ts = Setup::native().start().await.init_basic().await;
    let private = ContainerVisibility::Private;
    let board = ts.create_board(TEST_WORKSPACE_ID, private).await;
    let file_id = upload(&ts, &board, "picture.png", b"png").await;
    let card = make_card(&ts, &board, json!({"title": "Card"})).await;
    let image = json!({"type": "image", "attrs": {"fileId": file_id}});
    let comment = json!({"body": {"type": "doc", "content": [image]}});
    let comments_of = |board: &Container, card_id: &str| {
        format!("{TEST_WS}/boards/{}/cards/{card_id}/comments", board.id)
    };
    let path = comments_of(&board, &card.id);
    ts.client.post(&path, &comment).await.check_created();

    let copy = imported(&ts, TEST_WORKSPACE_ID, &exported(&ts, &board).await).await;
    let path = comments_of(&copy, &first_card_id(&ts.client, &copy.id).await);
    let comments: Vec<Value> = ts.client.get(&path).await.ok_json();
    let [comment] = comments.as_slice() else {
        panic!("one comment: {comments:?}");
    };
    let new_file = comment["body"]["content"][0]["attrs"]["fileId"].as_str();
    let new_file = new_file.expect("the image names a file");
    assert_ne!(new_file, file_id, "a file of the new board");
    assert_eq!(comment.get("editedAt"), None, "not edited: {comment}");
    let id = comment["id"].as_str().expect("an id");
    let versions = ts.client.get(&format!("{path}/{id}/versions")).await;
    assert_eq!(versions.ok_json::<Value>(), json!([]));
    let file = ts.client.get(&file_path(&copy, new_file)).await;
    file.check_ok();
    ts.teardown().await;
}

/// An attachment block may name its file as a client wrote it. A name that cannot be a
/// stored name gets no entry, so the archive is exported and read back.
#[tokio::test]
async fn an_archive_reads_back_whatever_an_attachment_names() {
    let ts = Setup::native().start().await.init_basic().await;
    let board = board_with_card(&ts, TEST_WORKSPACE_ID).await;
    let card_id = first_card_id(&ts.client, &board.id).await;
    let mut images = ["container.jsonl", "x/container.jsonl", "version.json"]
        .map(|file| attachment(&board, &card_id, Some(file)));
    stored_as_they_are(&ts, &mut images).await;
    imported(&ts, TEST_WORKSPACE_ID, &exported(&ts, &board).await).await;
    ts.teardown().await;
}

/// A workspace's archive of two boards: the first is fine, the second has a card and the
/// given blocks below it.
pub(crate) fn two_board_archive(second_blocks: &[Value]) -> Vec<u8> {
    let board = |id: &str, card: &str| {
        let card = block_line(id, card, "", "card");
        vec![board_line(id, json!({})), card]
    };
    let mut second = board("b2", "c2");
    second.extend_from_slice(second_blocks);
    zip_of(&[
        ("version.json", VERSION_0),
        ("b1/container.jsonl", &jsonl(&board("b1", "c1"))),
        ("b2/container.jsonl", &jsonl(&second)),
    ])
}

/// An archive with a block the server refuses stores nothing, of its other board neither:
/// every board is read and checked before the first is stored. A comment is on a card, not
/// on the board itself or on another comment. The second board of two holds a block of a
/// type no new block has, as an export of a board that an older server stored can, or a
/// card whose fields are over the limit of a card, as a card stored before the limit
/// can be.
#[tokio::test]
async fn an_archive_with_a_refused_block_stores_nothing() {
    let ts = Setup::native().start().await.init_basic().await;
    let before = boards_of(&ts).await.len();
    let line = |id: &str, parent: &str, kind: &str| block_line("b1", id, parent, kind);
    for blocks in [
        vec![line("c1", "", "comment")],
        vec![
            line("k1", "", "card"),
            line("c1", "k1", "comment"),
            line("c2", "c1", "comment"),
        ],
    ] {
        let lines = [vec![board_line("b1", json!({}))], blocks].concat();
        let response = import(&ts.client, TEST_WORKSPACE_ID, &archive_of(&lines)).await;
        response.check_error(
            StatusCode::BAD_REQUEST,
            "the parent of a comment is a card of the board, a page of the wiki or a unit of the course",
        );
        assert_eq!(boards_of(&ts).await.len(), before, "no board was made");
    }

    let mut oversized = block_line("b2", "c3", "", "card");
    oversized["data"]["fields"] = json!({"note": "x".repeat(70_000)});
    let unknown = block_line("b2", "t2", "c2", "text");
    let page = block_line("b2", "p2", "", "page");
    for (block, says) in [
        (unknown, "unknown variant `text`"),
        (page, "a page is a block of a wiki, not of a board"),
        (oversized, "block fields size limit exceeded"),
    ] {
        let archive = two_board_archive(&[block]);
        let response = import(&ts.client, TEST_WORKSPACE_ID, &archive).await;
        response.check_bad_request();
        let message = response.error_message();
        assert!(message.contains(says), "the refusal says {says}: {message}");
        assert_eq!(boards_of(&ts).await.len(), before, "no board was made");
    }
    // Without such a block, both boards are made.
    let response = import(&ts.client, TEST_WORKSPACE_ID, &two_board_archive(&[])).await;
    response.check_ok();
    assert_eq!(boards_of(&ts).await.len(), before + 2, "both boards");
    ts.teardown().await;
}

/// An archive is written whole to a temporary file before it is sent, so the answer
/// says its length; nothing of the file is left once it is sent.
#[tokio::test]
async fn an_export_is_sent_with_its_length_and_leaves_nothing() {
    let ts = Setup::native().start().await.init_basic().await;
    let board = board_with_card(&ts, TEST_WORKSPACE_ID).await;
    // Whoever has the whole archive finds nothing of it held: the place of the export
    // is free for the next one, and the file goes when the sent stream is dropped,
    // which the end of the body does not wait for.
    for _ in 0..2 {
        let sent = export_board(&ts.client, &board).await;
        sent.check_ok();
        let length = sent.header("Content-Length");
        assert_eq!(length, sent.body.len().to_string(), "the archive's length");
        let removed = || temporary_archives(&ts) == 0;
        until("the temporary archive is removed", removed).await;
    }

    // What a stopped server left is removed when it starts.
    let exports = ts.app.config().tmp_dir().join("exports");
    std::fs::create_dir_all(&exports).expect("the directory is made");
    std::fs::write(exports.join("stopped.fvoci"), b"half").expect("written");
    let removed = ts.app.sweep_temporary_files().await;
    assert_eq!(removed.expect("the sweep runs"), 1);
    let left = temporary_archives(&ts);
    assert_eq!(left, 0, "the left-over archive is gone");
    ts.teardown().await;
}

/// A file larger than what the archive writer gathers at a time is written across
/// several pieces of its entry, and comes back whole.
#[tokio::test]
async fn a_large_file_is_whole_in_the_archive() {
    let ts = Setup::native().start().await.init_basic().await;
    let open = ContainerVisibility::Open;
    let board = ts.create_board(TEST_WORKSPACE_ID, open).await;
    let data: Vec<u8> = (0..5 * 1024 * 1024 / 2)
        .map(|index: usize| u8::try_from(index % 251).expect("below 251"))
        .collect();
    let file_id = upload(&ts, &board, "large.bin", &data).await;
    attach(&ts.client, &board.id, &file_id).await;
    let mut zip = unzip(&exported(&ts, &board).await);
    let content = content_of(&mut zip, &format!("{}/{file_id}", board.id));
    assert!(content == data, "the file is whole in the archive");
    ts.teardown().await;
}

/// A user runs one export at a time and the server `max_concurrent_exports` (2): over
/// either, an export of a board or of a workspace is 429 with a reason. An export holds
/// its place until it is sent
/// (`app::download`'s tests).
#[tokio::test]
async fn exports_run_one_per_user_and_two_on_the_server() {
    let ts = Setup::native().start().await.init_basic().await;
    let board = board_with_card(&ts, TEST_WORKSPACE_ID).await;
    let me = ts.client.me().await;
    let workspace_export = format!("{TEST_WS}/archive/export");
    let refused = |response: &ApiResponse, reason: &str| {
        response.check_status(StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(response.error_reason(), reason, "{}", response.text());
    };

    let mine = ts.app.start_export(&me.id).expect("a place for user1");
    refused(&export_board(&ts.client, &board).await, "export_running");
    refused(&ts.client.get(&workspace_export).await, "export_running");
    let other = ts.app.start_export(&new_id()).expect("a place for another");
    let response = ts.client2.get(&workspace_export).await;
    refused(&response, "server_exports_busy");
    // Who may not export the board is told so first: a full server says nothing of it.
    export_board(&ts.client2, &board).await.check_forbidden();

    drop(mine);
    drop(other);
    exported(&ts, &board).await;
    // The place of a sent export is given back.
    let given_back = || ts.app.start_export(&me.id).is_ok();
    until("the place is given back", given_back).await;
    exported(&ts, &board).await;
    ts.client2.get(&workspace_export).await.check_ok();
    ts.teardown().await;
}

/// A board with three attachments of 6 MiB that do not compress (a request takes 8 MiB at
/// most), so that its archive is larger than what the connection's buffers take in.
async fn board_with_large_archive(ts: &TestServer) -> Container {
    let open = ContainerVisibility::Open;
    let board = ts.create_board(TEST_WORKSPACE_ID, open).await;
    let mut state: u64 = 0x2545_f491_4f6c_dd1d;
    for index in 0..3 {
        let data: Vec<u8> = (0..6 * 1024 * 1024)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                state.to_le_bytes()[0]
            })
            .collect();
        let file_id = upload(ts, &board, &format!("noise{index}.bin"), &data).await;
        attach(&ts.client, &board.id, &file_id).await;
    }
    board
}

/// The temporary archives in the exports directory.
fn temporary_archives(ts: &TestServer) -> usize {
    std::fs::read_dir(ts.app.config().tmp_dir().join("exports")).map_or(0, Iterator::count)
}

/// Asks for a board's archive on a connection of its own that takes little (a small
/// receive buffer, whatever the host's defaults), and reads nothing of the answer.
async fn stalled_download(ts: &TestServer, board_id: &str) -> tokio::net::TcpStream {
    let address: std::net::SocketAddr = ts
        .base_url
        .trim_start_matches("http://")
        .parse()
        .expect("the test server listens on an address");
    let socket = tokio::net::TcpSocket::new_v4().expect("a socket");
    socket
        .set_recv_buffer_size(16 * 1024)
        .expect("a small receive buffer");
    let mut stream = socket.connect(address).await.expect("connected");
    let request = format!(
        "GET /api/v1/w/{TEST_WORKSPACE_ID}/containers/{board_id}/archive/export HTTP/1.1\r\nHost: localhost\r\n\
         Authorization: Bearer {}\r\nX-Requested-With: XMLHttpRequest\r\n\r\n",
        ts.client.token
    );
    tokio::io::AsyncWriteExt::write_all(&mut stream, request.as_bytes())
        .await
        .expect("the request is sent");
    stream
}

/// Waits for `done`, up to a minute: enough for a machine under any load, and only a
/// test that fails anyway waits that long.
async fn until(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
    while !done() {
        assert!(tokio::time::Instant::now() < deadline, "{what}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// A client that takes nothing for `export_stall_seconds` has the file removed, then the
/// place given back, and its connection broken short of the archive's end. Only what must
/// happen is waited
/// for, so the outcome does not depend on how busy the machine is; that the place is held
/// while a download goes on is `app::download`'s test, on the paused clock.
#[tokio::test]
async fn a_download_that_takes_nothing_is_given_up() {
    let setup = Setup::native().configure(|config| config.export_stall_seconds = 1);
    let ts = setup.start().await.init_basic().await;
    let board = board_with_large_archive(&ts).await;
    let me = ts.client.me().await;
    // The head of the answer comes once the archive is written and its place taken.
    let mut stalled = stalled_download(&ts, &board.id).await;
    let mut head = Vec::new();
    let mut buffer = vec![0; 64 * 1024];
    while !head.windows(4).any(|window| window == b"\r\n\r\n") {
        let read = tokio::time::timeout(
            Duration::from_secs(60),
            tokio::io::AsyncReadExt::read(&mut stalled, &mut buffer),
        )
        .await
        .expect("the answer comes")
        .expect("read");
        assert!(read > 0, "the answer has a head");
        head.extend_from_slice(&buffer[..read]);
    }
    let head_text = String::from_utf8_lossy(&head).into_owned();
    assert!(head_text.starts_with("HTTP/1.1 200"), "{head_text}");
    let head_end = head_text.find("\r\n\r\n").expect("the end of the head") + 4;
    let length: usize = head_text
        .lines()
        .find_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.eq_ignore_ascii_case("content-length")
                .then(|| value.trim().parse().ok())?
        })
        .expect("the archive's length");

    let given_back = || ts.app.start_export(&me.id).is_ok();
    until("the place is given back", given_back).await;
    assert_eq!(temporary_archives(&ts), 0, "the file went before the place");

    // What came after the head is of the archive.
    let mut received = head.len() - head_end;
    let ended = tokio::time::timeout(Duration::from_secs(60), async {
        loop {
            match tokio::io::AsyncReadExt::read(&mut stalled, &mut buffer).await {
                Ok(0) | Err(_) => break,
                Ok(read) => received += read,
            }
        }
    })
    .await;
    assert!(ended.is_ok(), "the connection is broken");
    assert!(
        received < length,
        "{received} bytes of an archive of {length}"
    );
}

/// A board whose card shows a file there is and one whose object is gone, its record
/// kept, and whose attachment names a file of no record.
struct MissingFiles {
    board: Container,
    present: String,
    gone: String,
    unrecorded: String,
}

async fn board_with_missing_files(ts: &TestServer) -> MissingFiles {
    let private = ContainerVisibility::Private;
    let board = ts.create_board(TEST_WORKSPACE_ID, private).await;
    let present = upload(ts, &board, "here.png", b"here").await;
    let gone = upload(ts, &board, "gone.png", b"gone").await;
    let record = ts.app.store().get_file_record(&board.id, &gone).await;
    let record = record.expect("the record of the file whose object goes");
    let deleted = ts.app.files().delete(&record.path).await;
    deleted.expect("its object goes");
    let unrecorded = format!("{}.png", new_secret());
    let body = json!({"type": "doc", "content": [
        {"type": "image", "attrs": {"fileId": present}},
        {"type": "image", "attrs": {"fileId": gone}},
    ]});
    let card = make_card(ts, &board, json!({"title": "Card", "body": body})).await;
    let naming = attachment(&board, &card.id, Some(&unrecorded));
    stored_as_they_are(ts, &mut [naming]).await;
    MissingFiles {
        board,
        present,
        gone,
        unrecorded,
    }
}

/// A file a block shows that is not there to be exported, its object gone or its record
/// never made, gets no entry: the board's line lists it in `missingFiles` and leaves it
/// out of `fileNames`. An import stores no file for it, also when an entry of its name
/// was put into the archive after all, and what showed it shows no file: an empty
/// paragraph in a body, the empty name in an attachment.
async fn a_missing_file_is_listed_and_imported_as_missing(ts: &TestServer) {
    let MissingFiles {
        board,
        present,
        gone,
        unrecorded,
    } = board_with_missing_files(ts).await;
    let id = &board.id;
    let archive = exported(ts, &board).await;
    let mut zip = unzip(&archive);
    let mut expected = vec![
        "version.json".to_owned(),
        format!("{id}/container.jsonl"),
        format!("{id}/{present}"),
    ];
    expected.sort_unstable();
    assert_eq!(names_in(&zip), expected, "no entry for a missing file");
    let line = lines_of(&mut zip, &board).remove(0);
    let names = json!({ present.as_str(): "here.png" });
    assert_eq!(line["data"]["fileNames"], names, "{line}");
    let missing = line["data"]["missingFiles"].clone();
    let mut missing: Vec<String> = serde_json::from_value(missing).expect("a list");
    missing.sort_unstable();
    let mut expected = [gone.as_str(), unrecorded.as_str()];
    expected.sort_unstable();
    assert_eq!(missing, expected, "{line}");

    // The same archive, and the same with an entry for the missing file put back.
    let with_entry = with_extra_entry(&archive, &format!("{id}/{gone}"));
    for archive in [archive, with_entry] {
        imported_without(ts, &archive, [&gone, &unrecorded]).await;
    }
}

/// Imports `archive` of [`board_with_missing_files`] and checks the new board: the
/// present file is shown and there, the missing ones neither shown nor recorded.
async fn imported_without(ts: &TestServer, archive: &[u8], missing: [&str; 2]) {
    let copy = imported(ts, TEST_WORKSPACE_ID, archive).await;
    let card = first_card(&ts.client, &copy.id).await;
    let content = &card["body"]["content"];
    assert_eq!(content[0]["type"], "image", "the present file: {content}");
    let present = content[0]["attrs"]["fileId"].as_str().expect("a file");
    let file = ts.client.get(&file_path(&copy, present)).await;
    file.check_ok();
    let shown = &content[1]["type"];
    assert_eq!(shown, "paragraph", "the missing file: {content}");
    let card_id = card["id"].as_str().expect("a card has an id");
    let path = format!("{TEST_WS}/boards/{}/cards/{card_id}/attachments", copy.id);
    let attachments: Vec<Value> = ts.client.get(&path).await.ok_json();
    assert_eq!(attachments[0]["fields"]["fileId"], "", "{attachments:?}");
    for name in missing {
        let missing = ts.app.store().get_file_record(&copy.id, name).await;
        assert!(missing.is_err(), "no record of {name}: {missing:?}");
    }
}

/// `archive` with one more entry, `name`, holding a few bytes.
fn with_extra_entry(archive: &[u8], name: &str) -> Vec<u8> {
    let mut source = unzip(archive);
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for index in 0..source.len() {
        let entry = source.by_index_raw(index).expect("an entry");
        writer.raw_copy_file(entry).expect("copied");
    }
    let options = SimpleFileOptions::default();
    writer.start_file(name, options).expect("start");
    writer.write_all(b"not the file").expect("write");
    writer.finish().expect("finish").into_inner()
}

#[tokio::test]
async fn a_missing_file_is_listed_in_the_archive_and_imported_as_missing() {
    let ts = Setup::native().start().await.init_basic().await;
    a_missing_file_is_listed_and_imported_as_missing(&ts).await;
    ts.teardown().await;
}

#[tokio::test]
#[ignore = "needs an S3-compatible server; see tests/storage.rs"]
async fn with_s3_a_missing_file_is_listed_in_the_archive_and_imported_as_missing() {
    let ts = crate::uploads::s3_server().await;
    a_missing_file_is_listed_and_imported_as_missing(&ts).await;
    ts.teardown().await;
}

/// A board, its card and the file its card shows, each named in decomposed Hangul as an
/// older server stored it; and the stored name of the file.
async fn seed_legacy_nfd_board(ts: &TestServer) -> (Container, String) {
    let title = "\u{1112}\u{116C}\u{110B}\u{1174}\u{1105}\u{1169}\u{11A8}";
    let board = Container {
        workspace_id: TEST_WORKSPACE_ID.to_owned(),
        visibility: ContainerVisibility::Open,
        title: title.to_owned(),
        ..Container::default()
    };
    let board: Container = ts.client.create_board(&board).await.created_json();
    let secret = new_secret();
    let stored_name = format!("{secret}.hwp");
    let path = key_of(ts, &board.id, &secret).await;
    let content = b"archive file bytes";
    let written = ts.app.files().write(&path, &mut &content[..]).await;
    written.expect("write file object");
    let name = format!("{title}.hwp");
    save_raw_file_record(ts, &board.id, &stored_name, path, 18, &name, ".hwp").await;
    let card = make_card(ts, &board, json!({"title": title})).await;
    // Attached as an older server left it, with no title of its own.
    let naming = attachment(&board, &card.id, Some(&stored_name));
    stored_as_they_are(ts, &mut [naming]).await;
    (board, stored_name)
}

/// Native `.fvoci` and Markdown `.zip` exports normalize legacy NFD filenames/titles to
/// NFC and read files directly without issuing any storage `HEAD` call.
#[tokio::test]
async fn exports_normalize_nfd_entries_and_avoid_storage_head_calls() {
    let setup = Setup::native().metrics_at("127.0.0.1:0");
    let ts = setup.start().await.init_basic().await;
    let (board, stored_name) = seed_legacy_nfd_board(&ts).await;

    // 1. Native `.fvoci` export carries NFC in `fileNames`.
    let mut zip = unzip(&exported(&ts, &board).await);
    let line = lines_of(&mut zip, &board).remove(0);
    let name = &line["data"]["fileNames"][&stored_name];
    assert_eq!(name, "회의록.hwp", "native export fileNames are NFC");

    // 2. Markdown `.zip` export entry names are NFC with zero Hangul Jamo.
    let path = format!("{TEST_WS}/containers/{}/markdown/export", board.id);
    let markdown = ts.client.get(&path).await;
    markdown.check_ok();
    let entries = names_in(&unzip(&markdown.body));
    let expected = "회의록/attachments/회의록.hwp".to_owned();
    assert!(entries.contains(&expected), "an NFC entry: {entries:?}");
    let jamo = |entry: &String| entry.contains(|c| ('\u{1100}'..='\u{11FF}').contains(&c));
    assert!(!entries.iter().any(jamo), "no Hangul Jamo: {entries:?}");

    // 3. Neither export issued any storage HEAD call.
    let metrics = crate::metrics::scrape(&ts).await;
    let heads = crate::files::local_file_op_count(&metrics, "head");
    assert_eq!(heads, 0.0, "0 storage HEAD calls: {metrics}");
    ts.teardown().await;
}
