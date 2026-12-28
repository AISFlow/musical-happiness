//! File upload, download and info.
use std::time::Duration;

use fvoci_model::{Block, BlockType, Card, Container, ContainerVisibility, JsonMap, new_id};
use fvoci_server::auth::secret::{SECRET_LENGTH, new_secret};
use reqwest::multipart::{Form, Part};
use reqwest::{Method, StatusCode};
use serde_json::{Value, json};

use crate::blocks::{blocks_of, blocks_of_in, child_of, insert_one, new_block};
use crate::common::TEST_WS;
use crate::common::{ApiResponse, Client, Setup, TEST_WORKSPACE_ID, TestServer};

mod serving;

/// What [`board_with_attachment`] uploads.
const HELLO: &[u8] = b"hello world, a file\n";

/// The name of a file nobody stored.
pub(crate) const UNKNOWN_FILE: &str = "7unknownunknownunknownunk12.png";

/// A time before every file of a test.
const LONG_AGO: &str = "Sat, 01 Jan 2000 00:00:00 GMT";

/// Uploads `data` under `filename` to a board of the test workspace as the given client.
pub(crate) async fn upload(
    client: &Client,
    board_id: &str,
    filename: &str,
    data: &[u8],
) -> ApiResponse {
    upload_in(client, TEST_WORKSPACE_ID, board_id, filename, data).await
}

/// Uploads `data` under `filename` to a board of a workspace as the given client.
pub(crate) async fn upload_in(
    client: &Client,
    workspace_id: &str,
    board_id: &str,
    filename: &str,
    data: &[u8],
) -> ApiResponse {
    let part = Part::bytes(data.to_vec())
        .file_name(filename.to_owned())
        .mime_str("application/octet-stream")
        .expect("a valid mime");
    let form = Form::new().part("file", part);
    let path = format!("/w/{workspace_id}/containers/{board_id}/files");
    Client::send(client.request(Method::POST, &path).multipart(form)).await
}

/// A key of the server's making for a file of `board_id` ([`fvoci_model::FileKey`]),
/// under the organization of the board, whichever it is.
pub(crate) async fn key_of(ts: &TestServer, board_id: &str, secret: &str) -> String {
    let org = ts
        .app
        .store()
        .system()
        .org_of_container(board_id)
        .await
        .expect("the board's organization");
    format!("{org}/{board_id}/{secret}")
}

/// The `fileId` of a successful upload.
pub(crate) fn uploaded_id(response: &ApiResponse) -> String {
    response.value()["fileId"]
        .as_str()
        .expect("the upload answers a fileId")
        .to_owned()
}

fn board_path(board: &Container) -> String {
    format!("{TEST_WS}/containers/{}", board.id)
}

fn file_path(board: &Container, file_id: &str) -> String {
    format!("{TEST_WS}/containers/{}/files/{file_id}", board.id)
}

/// `GET` with these headers.
async fn get_with(client: &Client, path: &str, headers: &[(&str, &str)]) -> ApiResponse {
    let request = client.request(Method::GET, path);
    let with = |request: reqwest::RequestBuilder, (name, value): &(&str, &str)| {
        request.header(*name, *value)
    };
    Client::send(headers.iter().fold(request, with)).await
}

/// Checks that `path` answers as a file that is not there, and so does its info.
async fn check_no_file(client: &Client, path: &str) {
    for path in [path.to_owned(), format!("{path}/info")] {
        let response = client.get(&path).await;
        response.check_error(StatusCode::NOT_FOUND, "file not found");
    }
}

/// The name in a file's info, for who may read it.
async fn name_in_info(client: &Client, path: &str) -> Value {
    let info = client.get(&format!("{path}/info")).await;
    info.ok_json::<Value>()["name"].clone()
}

async fn open_board(ts: &TestServer) -> Container {
    let open = ContainerVisibility::Open;
    ts.create_board(TEST_WORKSPACE_ID, open).await
}

/// A private board of the client's user.
async fn own_board(client: &Client) -> Container {
    client.create_board(&private_board()).await.created_json()
}

/// A private board to create in the test workspace.
fn private_board() -> Container {
    Container {
        workspace_id: TEST_WORKSPACE_ID.to_owned(),
        visibility: ContainerVisibility::Private,
        ..Container::default()
    }
}

/// The fields of an attachment that names `file_id`.
fn naming(file_id: &str) -> JsonMap {
    JsonMap::from_iter([("fileId".to_owned(), json!(file_id))])
}

/// Attaches the file to a new card of the board, and returns the card's identifier.
pub(crate) async fn attach(client: &Client, board_id: &str, file_id: &str) -> String {
    let card = insert_one(client, &new_block(board_id, BlockType::Card, "")).await;
    let attachment = Block {
        fields: naming(file_id),
        ..child_of(&card, BlockType::Attachment, "")
    };
    insert_one(client, &attachment).await;
    card.id
}

/// Makes an open board owned by the first client with one attachment block that refers
/// to an uploaded file, and returns the board and the file identifier.
async fn board_with_attachment(ts: &TestServer) -> (Container, String) {
    let board = open_board(ts).await;
    let file_id = uploaded_id(&upload(&ts.client, &board.id, "pic.png", HELLO).await);
    attach(&ts.client, &board.id, &file_id).await;
    (board, file_id)
}

/// Copies a board and returns the answer.
async fn duplicate(client: &Client, board: &Container, query: &str) -> Value {
    let path = format!("{}/duplicate{query}", board_path(board));
    client.post(&path, &json!({})).await.created_json()
}

/// The first attachment block of a board.
async fn attachment_of(client: &Client, workspace_id: &str, board_id: &str) -> Block {
    let blocks = blocks_of_in(client, workspace_id, board_id).await;
    let mut blocks = blocks.into_iter();
    let attachment = blocks.find(|block| block.block_type == BlockType::Attachment);
    attachment.expect("the board has an attachment block")
}

// -- upload ----------------------------------------------------------------------------

/// Uploading takes a session and the permission to edit the board. Who cannot see a board
/// gets 404, as for a board that does not exist; who can view it without edit permission
/// gets 403.
#[tokio::test]
async fn upload_file_permissions() {
    let ts = Setup::native().start().await.init_basic().await;
    let open = open_board(&ts).await;
    let private = own_board(&ts.client).await;
    let (admin, other, nobody) = (&ts.client, &ts.client2, &ts.anonymous());
    let unknown = new_id();
    for (who, client, board_id, expected) in [
        (
            "anonymous",
            nobody,
            open.id.as_str(),
            StatusCode::UNAUTHORIZED,
        ),
        (
            "anonymous, no board",
            nobody,
            "test-board-id",
            StatusCode::UNAUTHORIZED,
        ),
        (
            "admin, no board",
            admin,
            "not-valid-board",
            StatusCode::NOT_FOUND,
        ),
        (
            "admin, unknown board",
            admin,
            &unknown,
            StatusCode::NOT_FOUND,
        ),
        (
            "non-member, private",
            other,
            &private.id,
            StatusCode::NOT_FOUND,
        ),
        ("non-member, open", other, &open.id, StatusCode::FORBIDDEN),
        ("admin", admin, &open.id, StatusCode::CREATED),
    ] {
        let response = upload(client, board_id, "x.bin", &[1_u8; 64]).await;
        assert_eq!(response.status, expected, "{who}");
        match expected {
            StatusCode::NOT_FOUND => response.check_error(expected, "board not found"),
            StatusCode::CREATED => assert!(!uploaded_id(&response).is_empty(), "an id"),
            _ => response.check_status(expected),
        }
    }
    ts.teardown().await;
}

/// Uploading a file larger than the configured maximum size is rejected.
#[tokio::test]
async fn upload_file_reaching_the_max_file_size() {
    let setup = Setup::native().configure(|config| config.max_file_bytes = 1);
    let ts = setup.start().await.init_basic().await;
    let board = open_board(&ts).await;
    let response = upload(&ts.client, &board.id, "test.txt", b"test").await;
    response.check_request_entity_too_large();
    // Sending it in parts would not help: the file is over the limit of any upload.
    assert_eq!(response.error_reason(), "file_too_large");
    let problem = response.value();
    assert_eq!(problem["type"], "/problems/file-too-large", "{problem}");
    assert_eq!(problem["limit"], 1, "{problem}");
    ts.teardown().await;
}

/// The upload answers a generated name: a secret, not an identifier, plus the extension of
/// the base name, `.jpeg` as `.jpg`. A hostile name does not traverse out of the uploads
/// directory. A name that ends in a directory names no file: what would be kept of it is
/// blank, or a directory's own name. One longer than an upload in parts takes is refused as
/// that refuses it.
#[tokio::test]
async fn upload_names() {
    let ts = Setup::native().start().await.init_basic().await;
    let board = open_board(&ts).await;
    for (name, expected) in [
        ("picture.png", "png"),
        ("photo.JPEG", "jpg"),
        ("../../evil.sh", "sh"),
    ] {
        let response = upload(&ts.client, &board.id, name, b"x").await;
        response.check_created();
        let file_id = uploaded_id(&response);
        let (stem, extension) = file_id.split_once('.').expect("name has an extension");
        assert_eq!(extension, expected, "{name}: {file_id}");
        assert_eq!(stem.len(), SECRET_LENGTH, "a secret: {file_id}");
        assert!(!fvoci_model::is_id(stem), "and no identifier: {file_id}");
        assert!(!file_id.contains('/'), "no separators in the id: {file_id}");
    }

    let too_long = "가".repeat(1366);
    for name in [
        "dir/",
        "a/b/ ",
        "/",
        " ",
        r"dir\",
        ".",
        "..",
        "dir/..",
        r"dir\.",
        too_long.as_str(),
        "invoice\u{202E}fdp.exe",
    ] {
        let response = upload(&ts.client, &board.id, name, b"x").await;
        response.check_bad_request();
        assert_eq!(response.refused_at(), "parameter file", "{name:?}");
    }
    // A name in a directory is its last segment, and a long one is cut to 255 bytes.
    let longest = "가".repeat(255);
    for name in ["dir/a.txt", r"dir\a.txt", "...", longest.as_str()] {
        let response = upload(&ts.client, &board.id, name, b"x").await;
        response.check_created();
    }
    ts.teardown().await;
}

/// A download is offered under the name its file was uploaded with, also to who reads
/// the board by its public link; a reader that knows no `filename*` has it in ASCII. A
/// wrong token of the link reads nothing.
#[tokio::test]
async fn a_download_is_offered_under_the_name_of_the_upload() {
    let ts = Setup::local_mode().start().await.init_basic().await;
    let board = open_board(&ts).await;
    let file_id = uploaded_id(&upload(&ts.client, &board.id, "docs/분기 보고서.pdf", b"pdf").await);
    let link = format!("{}/public-link", board_path(&board));
    let shared = ts.client.post(&link, &json!({"enabled": true})).await;
    shared.check_ok();
    let shared = shared.value();
    let token = shared["token"].as_str().expect("the read token");
    let by_link = format!("/shared/{}/files/{file_id}?readToken=", board.id);
    let expected = "attachment; filename=\"_ _.pdf\"; \
                    filename*=UTF-8''%EB%B6%84%EA%B8%B0%20%EB%B3%B4%EA%B3%A0%EC%84%9C.pdf";
    for (client, path) in [
        (&ts.client, file_path(&board, &file_id)),
        (&ts.anonymous(), format!("{by_link}{token}")),
    ] {
        let response = client.get(&path).await;
        response.check_ok();
        assert_eq!(response.header("content-disposition"), expected, "{path}");
    }
    let wrong = ts.anonymous().get(&format!("{by_link}nope")).await;
    wrong.check_not_found();
    ts.teardown().await;
}

// -- download and info -----------------------------------------------------------------

/// A plain download returns the expected headers and file bytes. The info JSON says what a
/// client may know about a file, and neither where it is stored nor which board it is filed
/// under. A file nobody stored is not found, and nobody reads one without a session.
#[tokio::test]
async fn download_has_the_expected_headers_and_info_the_members_of_the_record() {
    let ts = Setup::native().start().await.init_basic().await;
    let (board, file_id) = board_with_attachment(&ts).await;
    let path = file_path(&board, &file_id);
    let response = ts.client.get(&path).await;
    response.check_ok();
    assert_eq!(response.body, HELLO, "the content");
    for (name, value) in [
        ("content-type", "application/octet-stream"),
        ("cache-control", "private, no-cache"),
        ("x-content-type-options", "nosniff"),
        ("x-frame-options", "DENY"),
        // A file opened as a document has no scripts and no origin.
        ("content-security-policy", "sandbox; frame-ancestors 'none'"),
        ("accept-ranges", "bytes"),
        ("content-length", "20"),
        // Saved under the name it was uploaded with, in both parameters.
        (
            "content-disposition",
            "attachment; filename=\"pic.png\"; filename*=UTF-8''pic.png",
        ),
    ] {
        assert_eq!(response.header(name), value, "{name}");
    }
    let last_modified = response.header("last-modified");
    assert!(!last_modified.is_empty(), "last modified is set");

    let info = ts.client.get(&format!("{path}/info")).await;
    let info = info.ok_json::<Value>();
    let members = info.as_object().expect("the info is an object").keys();
    let mut members: Vec<&str> = members.map(String::as_str).collect();
    members.sort_unstable();
    let expected = ["createdAt", "extension", "id", "name", "size"];
    assert_eq!(members, expected, "{info}");
    let id = info["id"].as_str().unwrap_or_default();
    assert!(fvoci_model::is_id(id), "the record's identifier: {info}");
    assert_eq!(info["name"], "pic.png", "the name it was uploaded with");
    assert_eq!(info["extension"], ".png", "the extension");

    check_no_file(&ts.client, &file_path(&board, UNKNOWN_FILE)).await;
    ts.anonymous().get(&path).await.check_unauthorized();
    ts.teardown().await;
}

/// A `Range` download returns 206 Partial Content with the bytes asked for. A range past the
/// end is a 416 with a `Content-Range` of `bytes */size`, and a problem that names the
/// header; an empty file has no ranges, and is answered whole.
#[tokio::test]
async fn download_with_a_range() {
    let ts = Setup::native().start().await.init_basic().await;
    let (board, file_id) = board_with_attachment(&ts).await;
    let path = file_path(&board, &file_id);
    let response = get_with(&ts.client, &path, &[("Range", "bytes=0-7")]).await;
    response.check_status(StatusCode::PARTIAL_CONTENT);
    assert_eq!(response.body, b"hello wo", "the first eight bytes");
    assert_eq!(response.header("content-range"), "bytes 0-7/20");
    assert_eq!(response.header("content-length"), "8", "the range length");

    // What is no range of bytes at all is the same problem, without a length.
    for (range, content_range) in [("bytes=1000-2000", "bytes */20"), ("lines=1-2", "")] {
        let response = get_with(&ts.client, &path, &[("Range", range)]).await;
        response.check_status(StatusCode::RANGE_NOT_SATISFIABLE);
        assert_eq!(response.header("content-range"), content_range);
        assert_eq!(response.problem_type(), "/problems/range-not-satisfiable");
        assert_eq!(response.refused_at(), "header Range");
        let disposition = response.header("content-disposition");
        assert_eq!(disposition, "", "an error is no download");
    }
    // A condition that does not hold: the file is as new as the answer.
    let response = get_with(&ts.client, &path, &[("If-Unmodified-Since", LONG_AGO)]).await;
    response.check_status(StatusCode::PRECONDITION_FAILED);
    assert_eq!(response.problem_type(), "/problems/precondition-failed");
    assert_eq!(response.refused_at(), "header If-Unmodified-Since");

    let empty = uploaded_id(&upload(&ts.client, &board.id, "empty.txt", b"").await);
    let path = file_path(&board, &empty);
    for range in ["bytes=-5", "bytes=0-", "bytes=0-10", "bytes=3-"] {
        let response = get_with(&ts.client, &path, &[("Range", range)]).await;
        response.check_ok();
        assert!(response.body.is_empty(), "{range}: the empty file");
    }
    ts.teardown().await;
}

// -- copying files on duplication ------------------------------------------------------

/// Duplicating a board copies its image file to a new name and the copy is downloadable,
/// including when duplicated into another workspace.
#[tokio::test]
async fn duplicating_a_board_copies_its_files() {
    let ts = Setup::native().start().await.init_basic().await;
    let (board, file_id) = board_with_attachment(&ts).await;
    let user_id = ts.client.me().await.id;
    let other = crate::boards::another_workspace(&ts, &user_id).await;
    let elsewhere = format!("?toWorkspace={other}");
    for (query, workspace) in [
        ("", TEST_WORKSPACE_ID),
        (elsewhere.as_str(), other.as_str()),
    ] {
        let copy = duplicate(&ts.client, &board, query).await;
        let copy_id = copy["containers"][0]["id"].as_str().expect("a new board");
        let image = attachment_of(&ts.client, workspace, copy_id).await;
        let name = image.attachment_file().expect("a copied file id");
        assert_ne!(name, file_id, "the copy has a new file id");
        assert_ne!(name, "", "the copy names a file ({workspace})");
        let path = format!("/w/{workspace}/containers/{copy_id}/files/{name}");
        let download = ts.client.get(&path).await;
        download.check_ok();
        assert_eq!(download.body, HELLO, "the copy has the content");
    }
    ts.teardown().await;
}

/// Duplicating a single card copies files referenced by canonical `fileId`, and ignores
/// retired `attachmentId` fields.
#[tokio::test]
async fn duplicating_a_card_copies_its_files() {
    let ts = Setup::native().start().await.init_basic().await;
    for legacy_only in [false, true] {
        let (board, file_id) = board_with_attachment(&ts).await;
        let attachment = attachment_of(&ts.client, TEST_WORKSPACE_ID, &board.id).await;
        if legacy_only {
            let store = ts.app.store();
            let stored = store.get_block(&attachment.id).await.expect("stored");
            let mut fields = stored.fields;
            fields.remove("fileId");
            fields.insert("attachmentId".to_owned(), json!(file_id));
            store
                .set_block_fields_unchecked(&attachment.id, &fields)
                .await
                .expect("attachmentId written");
        }
        let cards = format!("{TEST_WS}/boards/{}/cards", board.id);
        let path = format!("{cards}/{}/duplicate", attachment.parent_id);
        let copy: Card = ts.client.post(&path, &json!({})).await.created_json();
        let path = format!("{cards}/{}/attachments", copy.id);
        let attachments: Vec<Block> = ts.client.get(&path).await.ok_json();
        let copied = attachments.first().expect("a copied attachment block");
        if legacy_only {
            assert!(!copied.fields.contains_key("fileId"), "{copied:?}");
            continue;
        }
        let name = copied.attachment_file().expect("a copied file id");
        assert_ne!(name, file_id, "a copy of the attachment's file");
        ts.client.get(&file_path(&board, name)).await.check_ok();
    }
    ts.teardown().await;
}

// -- files are tied to their board --------------------------------------------------------

/// A new card of the board made by `client`, with an attachment of each of `fields`
/// below it, written through the app as no route writes them.
async fn attached_unchecked<const N: usize>(
    ts: &TestServer,
    client: &Client,
    board: &Container,
    fields: [JsonMap; N],
) {
    let card = insert_one(client, &new_block(&board.id, BlockType::Card, "")).await;
    let user_id = client.me().await.id;
    let quietly = fvoci_server::app::ChangeNotification::Suppress;
    for fields in fields {
        let mut attachment = Block {
            fields,
            ..child_of(&card, BlockType::Attachment, "")
        };
        ts.app
            .insert_block_unchecked(&mut attachment, &user_id, quietly)
            .await
            .expect("the attachment is stored");
    }
}

const SECRET: &[u8] = b"the first user's file\n";

/// The private board of the first user with an uploaded file, and a private board of
/// the second user who knows that file's name and has put it into an attachment block of
/// their own board.
struct ForeignFile {
    owner_board: Container,
    file_id: String,
    intruder_board: Container,
}

async fn foreign_file(ts: &TestServer) -> ForeignFile {
    let owner_board = own_board(&ts.client).await;
    let file_id = uploaded_id(&upload(&ts.client, &owner_board.id, "secret.png", SECRET).await);
    let intruder_board = own_board(&ts.client2).await;
    // `createCardAttachment` takes a file of the board only: write directly to the store
    // to verify cross-board file isolation during duplication and export.
    attached_unchecked(ts, &ts.client2, &intruder_board, [naming(&file_id)]).await;
    ForeignFile {
        owner_board,
        file_id,
        intruder_board,
    }
}

/// Cross-board file isolation: a file is given out through its own board, to a member and
/// by the read token of the shared board, and through no other. A member of another board
/// cannot fetch it through their own board's path even if they know its stored name.
#[tokio::test]
async fn a_file_is_given_out_through_its_own_board_only() {
    let ts = Setup::local_mode().start().await.init_basic().await;
    let fixture = foreign_file(&ts).await;
    let through_own_board = file_path(&fixture.intruder_board, &fixture.file_id);
    // Through another board the file is as missing as one that does not exist: the two
    // answers are the same, so nothing is learned about the files of other boards.
    let missing = file_path(&fixture.intruder_board, UNKNOWN_FILE);
    for route in [&through_own_board, &missing] {
        check_no_file(&ts.client2, route).await;
    }
    // The owner cannot be tricked into it either: the file is the other board's. And the
    // second user is no member of the owner's private board: for them it does not exist.
    let path = file_path(&fixture.owner_board, &fixture.file_id);
    for (client, route) in [(&ts.client, &through_own_board), (&ts.client2, &path)] {
        let response = client.get(route).await;
        response.check_error(StatusCode::NOT_FOUND, "board not found");
    }

    // The legitimate reads.
    let name = name_in_info(&ts.client, &path).await;
    assert_eq!(name, "secret.png", "the owner reads its info");
    let board_id = &fixture.owner_board.id;
    let token = ts.share(board_id).await;
    let shared = format!(
        "/shared/{board_id}/files/{}?readToken={token}",
        fixture.file_id
    );
    for (client, route) in [(&ts.client, &path), (&ts.anonymous(), &shared)] {
        let response = client.get(route).await;
        response.check_ok();
        assert_eq!(response.body, SECRET, "{route}");
    }
    ts.teardown().await;
}

/// The same tie holds where the server itself reads a file by name: duplicating a block
/// or a board does not copy another board's file into the duplicate, and an export does
/// not put it into the archive.
#[tokio::test]
async fn a_file_of_another_board_is_neither_copied_nor_exported() {
    let ts = Setup::native().start().await.init_basic().await;
    let board = foreign_file(&ts).await.intruder_board;
    let copy = duplicate(&ts.client2, &board, "").await;
    let copy_id = copy["containers"][0]["id"].as_str().expect("a copy");
    for block in blocks_of(&ts.client2, copy_id).await {
        if let Some(name) = block.attachment_file().filter(|name| !name.is_empty()) {
            let path = format!("{TEST_WS}/containers/{copy_id}/files/{name}");
            let response = ts.client2.get(&path).await;
            assert_ne!(response.body, SECRET, "{name} does not give it out");
        }
    }

    let path = format!("{}/archive/export", board_path(&board));
    let export = ts.client2.get(&path).await;
    export.check_ok();
    let archive = std::io::Cursor::new(export.body.clone());
    let mut archive = zip::ZipArchive::new(archive).expect("the export is an archive");
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index).expect("an entry");
        let mut content = Vec::new();
        std::io::Read::read_to_end(&mut entry, &mut content).expect("the entry is read");
        assert_ne!(content, SECRET, "the entry {index} is not the file");
    }
    ts.teardown().await;
}

/// A file stored on a template board, in the template layout `<workspace>/<board>/<name>`
/// with a record of its own, is scoped to that template's path like any other file: who may
/// read the template reads it there, and it cannot be fetched through an unrelated board.
#[tokio::test]
async fn a_template_file_is_given_out_through_its_template_only() {
    let ts = Setup::native().start().await.init_basic().await;
    let (board, _) = board_with_attachment(&ts).await;
    let copy = duplicate(&ts.client, &board, "?asTemplate=true").await;
    let template: Container =
        serde_json::from_value(copy["containers"][0].clone()).expect("the template board");
    let attachment = attachment_of(&ts.client, TEST_WORKSPACE_ID, &template.id).await;
    let file_id = attachment.attachment_file().expect("the template's file");
    assert_ne!(file_id, "", "the file was copied for the template");

    let path = file_path(&template, file_id);
    let download = ts.client.get(&path).await;
    download.check_ok();
    assert_eq!(download.body, HELLO, "the owner of the template reads it");
    let info = ts.client.get(&format!("{path}/info")).await;
    info.check_ok();
    let other_board = own_board(&ts.client2).await;
    check_no_file(&ts.client2, &file_path(&other_board, file_id)).await;
    ts.teardown().await;
}

/// A file in the storage that no record ties to a board is given out through no board,
/// whatever its place in the storage says. Before, such a file was served through any
/// board the requester could read. This server stores no file without a record; the
/// test plants one, in the directory of a board.
#[tokio::test]
async fn a_file_without_a_record_is_given_out_through_no_board() {
    let ts = Setup::native().start().await.init_basic().await;
    let board = own_board(&ts.client).await;
    let other = own_board(&ts.client).await;
    let secret = new_secret();
    let path = key_of(&ts, &board.id, &secret).await;
    let stored = ts.app.files().write(&path, &mut &b"an old file"[..]).await;
    stored.expect("the file is stored");
    for board in [&board, &other] {
        let route = file_path(board, &format!("{secret}.txt"));
        check_no_file(&ts.client, &route).await;
    }
    ts.teardown().await;
}

/// A block with an empty `fileId` does not stop duplication: the failure is logged and
/// the duplicate succeeds with the empty `fileId` preserved.
#[tokio::test]
async fn duplicating_a_board_with_an_empty_file_reference_works() {
    let ts = Setup::native().start().await.init_basic().await;
    let board = own_board(&ts.client).await;
    // `createCardAttachment` takes a file: the attachments that name none are written as
    // an older server let them be.
    let fields = [naming(""), JsonMap::new()];
    attached_unchecked(&ts, &ts.client, &board, fields).await;
    let copy = duplicate(&ts.client, &board, "").await;
    let copies = copy["blocks"].as_array().expect("the copied blocks");
    assert_eq!(copies.len(), 3, "all three blocks are copied: {copy}");
    let mut copies = copies.iter();
    let image = copies.find(|block| block["type"] == "attachment");
    let image = image.expect("the attachment block is copied");
    assert_eq!(image["fields"]["fileId"], "", "and still names no file");
    ts.teardown().await;
}

/// Uploading a file with a multi-byte UTF-8 leading character to a template board stores
/// it under a generated name while preserving the upload name in its metadata record.
#[tokio::test]
async fn a_file_whose_name_begins_with_a_wide_character_is_served() {
    let ts = Setup::native().start().await.init_basic().await;
    let template = Container {
        is_template: true,
        ..private_board()
    };
    let board: Container = ts.client.create_board(&template).await.created_json();
    let name = "사진.png";
    let file_id = uploaded_id(&upload(&ts.client, &board.id, name, b"wide").await);
    // No upload keeps its name, on a template either.
    assert!(file_id.is_ascii(), "the stored name is plain: {file_id}");
    let extension = file_id.split_once('.').map(|(_, extension)| extension);
    assert_eq!(extension, Some("png"), "with the extension: {file_id}");
    let path = file_path(&board, &file_id);
    let download = ts.client.get(&path).await;
    download.check_ok();
    assert_eq!(download.body, b"wide", "the file is served");
    assert_eq!(name_in_info(&ts.client, &path).await, name, "in the record");

    // An attachment block that names it: the board exports and duplicates.
    attach(&ts.client, &board.id, &file_id).await;
    let export = format!("{}/archive/export", board_path(&board));
    ts.client.get(&export).await.check_ok();
    let copy = duplicate(&ts.client, &board, "").await;
    let copy_id = copy["containers"][0]["id"].as_str().expect("a copy");
    let image = attachment_of(&ts.client, TEST_WORKSPACE_ID, copy_id).await;
    let copy_name = image.attachment_file().expect("a file name");
    assert!(!copy_name.is_empty(), "the copy names a file of its own");
    let path = format!("{TEST_WS}/containers/{copy_id}/files/{copy_name}");
    let copy = ts.client.get(&path).await;
    copy.check_ok();
    assert_eq!(copy.body, b"wide", "with the same content");
    ts.teardown().await;
}

// -- caching and conditional requests ----------------------------------------------------

/// Authorized file downloads expose a strong hashed `ETag` and real `Last-Modified`,
/// answer matching `If-None-Match` / `If-Modified-Since` with `304 Not Modified`,
/// and evaluate `If-Range` according to RFC 9110 §13.1.5.
#[tokio::test]
async fn download_revalidates_with_etag_and_if_range() {
    let ts = Setup::native().start().await.init_basic().await;
    let (board, file_id) = board_with_attachment(&ts).await;
    let url = file_path(&board, &file_id);
    let first = ts.client.get(&url).await;
    first.check_ok();
    let etag = first.header("etag");
    let last_modified = first.header("last-modified");
    let quoted = etag.starts_with('"') && etag.ends_with('"');
    assert!(quoted, "strong quoted ETag: {etag}");
    assert_eq!(etag.len(), 66, "quoted SHA-256 hex digest: {etag}");
    assert!(!etag.contains(&board.id), "no raw storage path: {etag}");
    assert!(!last_modified.is_empty(), "Last-Modified set");

    // Exact ETag, multi-ETag list, weak ETag, and a Last-Modified that matches or is yet to
    // come all return 304.
    let weak = format!("W/{etag}");
    for (header, value) in [
        ("If-None-Match", etag.as_str()),
        ("If-None-Match", &format!("\"other\", {etag}")),
        ("If-None-Match", &weak),
        ("If-Modified-Since", &last_modified),
        ("If-Modified-Since", "Wed, 10 Nov 2060 05:00:00 GMT"),
    ] {
        let res = get_with(&ts.client, &url, &[(header, value)]).await;
        res.check_status(StatusCode::NOT_MODIFIED);
        assert!(res.body.is_empty(), "{header}={value} returns empty body");
        assert_eq!(res.header("etag"), etag);
        assert_eq!(res.header("cache-control"), "private, no-cache");
    }
    // Per RFC 9110 §13.1.3, non-matching If-None-Match overrides If-Modified-Since.
    let both = [
        ("If-None-Match", "\"0000\""),
        ("If-Modified-Since", last_modified.as_str()),
    ];
    let mismatch = get_with(&ts.client, &url, &both).await;
    mismatch.check_ok();
    assert_eq!(mismatch.body, HELLO);

    // If-Range: strong ETag and matching HTTP-date honor Range; mismatch or weak ETag returns 200 full.
    let (partial, whole) = (StatusCode::PARTIAL_CONTENT, StatusCode::OK);
    for (if_range, status, body) in [
        (etag.as_str(), partial, &b"hello"[..]),
        (&last_modified, partial, b"hello"),
        ("\"stale\"", whole, HELLO),
        (&weak, whole, HELLO),
        (LONG_AGO, whole, HELLO),
    ] {
        let headers = [("Range", "bytes=0-4"), ("If-Range", if_range)];
        let res = get_with(&ts.client, &url, &headers).await;
        res.check_status(status);
        assert_eq!(res.body, body, "If-Range={if_range}");
    }
    ts.teardown().await;
}

/// An open board's files are readable by workspace members, while a private board's files
/// are hidden from non-members: revoking the access invalidates conditional downloads
/// immediately, and a previously valid `If-None-Match` or `If-Modified-Since` MUST NEVER be
/// answered with 304.
#[tokio::test]
async fn download_revoked_access_never_returns_304_with_cached_etag() {
    let ts = Setup::native().start().await.init_basic().await;
    let (board, file_id) = board_with_attachment(&ts).await;
    let url = file_path(&board, &file_id);
    let initial = ts.client2.get(&url).await;
    initial.check_ok();
    let etag = initial.header("etag");
    let last_modified = initial.header("last-modified");
    // Revoke client2's access by turning the board private.
    let private = json!({"visibility": "private"});
    let patched = ts.client.patch(&board_path(&board), &private).await;
    patched.check_ok();
    ts.client2.get(&url).await.check_not_found();
    for (header, value) in [
        ("If-None-Match", etag.as_str()),
        ("If-None-Match", "*"),
        ("If-Modified-Since", last_modified.as_str()),
    ] {
        let res = get_with(&ts.client2, &url, &[(header, value)]).await;
        assert_eq!(res.status, StatusCode::NOT_FOUND, "{header}={value}");
    }
    ts.teardown().await;
}

/// Uploads `data` and records it as the next version of the file, after `base`.
async fn add_version(ts: &TestServer, board: &Container, file_id: &str, base: i64, data: &[u8]) {
    let candidate = uploaded_id(&upload(&ts.client, &board.id, "doc.txt", data).await);
    let path = format!("{}/versions", file_path(board, file_id));
    let version = json!({"baseVersion": base, "fileId": candidate});
    ts.client.post(&path, &version).await.check_created();
}

/// Adding a new file version assigns a new `ETag`, so a client revalidating with the
/// old version's `If-None-Match` receives `200 OK` and the new bytes.
#[tokio::test]
async fn download_new_file_version_changes_etag_and_serves_new_bytes() {
    let ts = Setup::native().start().await.init_basic().await;
    let board = open_board(&ts).await;
    let file_id = uploaded_id(&upload(&ts.client, &board.id, "doc.txt", b"v1 content").await);
    let url = file_path(&board, &file_id);
    let v1 = ts.client.get(&url).await;
    v1.check_ok();
    assert_eq!(v1.body, b"v1 content");
    let etag_v1 = v1.header("etag");
    add_version(&ts, &board, &file_id, 1, b"v2 updated bytes").await;

    let unless =
        async |path: &str, etag: &str| get_with(&ts.client, path, &[("If-None-Match", etag)]).await;
    let v2 = unless(&url, &etag_v1).await;
    v2.check_ok();
    assert_eq!(v2.body, b"v2 updated bytes");
    let etag_v2 = v2.header("etag");
    assert_ne!(etag_v2, etag_v1, "new version must change ETag");
    // Historical version 1 keeps its original ETag and also revalidates cleanly.
    let version_1 = format!("{url}/versions/1");
    for (path, etag) in [(&url, &etag_v2), (&version_1, &etag_v1)] {
        let cached = unless(path, etag).await;
        cached.check_status(StatusCode::NOT_MODIFIED);
        assert_eq!(cached.body, b"");
    }
    ts.teardown().await;
}

/// Uploading a new file version (in a later second) updates `Last-Modified` so that
/// `If-Modified-Since: <v1>` returns `200 OK` with v2 bytes and `Range` + `If-Range: <v1>`
/// returns `200 OK` with the full v2 payload (never `206` with stale assumptions).
/// Restoring an older version also advances `Last-Modified`.
#[tokio::test]
async fn download_new_file_version_updates_last_modified_and_if_range() {
    let ts = Setup::native().start().await.init_basic().await;
    let board = open_board(&ts).await;
    let file_id = uploaded_id(&upload(&ts.client, &board.id, "doc.txt", b"v1 content").await);
    let url = file_path(&board, &file_id);
    let v1 = ts.client.get(&url).await;
    v1.check_ok();
    assert_eq!(v1.body, b"v1 content");
    let lm_v1 = v1.header("last-modified");
    assert!(!lm_v1.is_empty(), "v1 has Last-Modified");
    // Past HTTP-date 1-second granularity.
    let next_second = || tokio::time::sleep(Duration::from_millis(1_100));
    next_second().await;
    let payload = b"v2 updated bytes payload";
    add_version(&ts, &board, &file_id, 1, payload).await;
    let v2 = ts.client.get(&url).await;
    v2.check_ok();
    assert_eq!(v2.body, payload);
    let lm_v2 = v2.header("last-modified");
    assert_ne!(lm_v2, lm_v1, "v2 must update Last-Modified");

    let (range, since) = ("bytes=0-3", "If-Modified-Since");
    let (whole, partial) = (StatusCode::OK, StatusCode::PARTIAL_CONTENT);
    for (headers, status, body) in [
        (vec![(since, lm_v1.as_str())], whole, &payload[..]),
        (vec![("Range", range), ("If-Range", &lm_v1)], whole, payload),
        (
            vec![("Range", range), ("If-Range", &lm_v2)],
            partial,
            b"v2 u",
        ),
        (vec![(since, &lm_v2)], StatusCode::NOT_MODIFIED, b""),
    ] {
        let res = get_with(&ts.client, &url, &headers).await;
        assert_eq!((res.status, &res.body[..]), (status, body), "{headers:?}");
    }

    // Restoring v1 in a later second also advances Last-Modified.
    next_second().await;
    let restore = format!("{url}/versions/1/restore");
    let restored = ts.client.post(&restore, &json!({"baseVersion": 2})).await;
    restored.check_ok();
    let v3 = get_with(&ts.client, &url, &[(since, &lm_v2)]).await;
    v3.check_ok();
    assert_eq!(v3.body, b"v1 content");
    assert_ne!(v3.header("last-modified"), lm_v2, "v3 advances it too");
    ts.teardown().await;
}

// -- names in NFC ------------------------------------------------------------------------

/// A Korean file name as macOS writes it, decomposed, and as it is stored.
const DECOMPOSED: &str = "\u{1112}\u{116C}\u{110B}\u{1174}\u{1105}\u{1169}\u{11A8}.hwp";
const COMPOSED: &str = "회의록.hwp";

/// macOS NFD Korean filenames normalize to NFC on single upload (a 100-syllable name, 300
/// bytes in NFC, cut before its extension to 255) and on attachment block creation.
#[tokio::test]
async fn macos_nfd_korean_uploads_normalize_to_nfc() {
    let ts = Setup::local_mode().start().await.init_basic().await;
    let board = open_board(&ts).await;
    let long = format!("{}.hwp", "\u{1100}\u{1161}\u{11A8}".repeat(100));
    // Cut between syllables.
    let long_composed = format!("{}.hwp", "각".repeat(83));
    let mut stored = Vec::new();
    for (name, expected) in [(DECOMPOSED, COMPOSED), (&long, &long_composed)] {
        let file_id = uploaded_id(&upload(&ts.client, &board.id, name, b"hwp bytes").await);
        let told = name_in_info(&ts.client, &file_path(&board, &file_id)).await;
        assert_eq!(told, expected, "stored original_name is NFC");
        stored.push(file_id);
    }
    let cards = format!("{TEST_WS}/boards/{}/cards", board.id);
    let card = json!({"title": "NFC card"});
    let card: Card = ts.client.post(&cards, &card).await.created_json();
    let path = format!("{cards}/{}/attachments", card.id);
    let attachment = json!({"fileId": stored[0]});
    let attached: Block = ts.client.post(&path, &attachment).await.created_json();
    assert_eq!(attached.title, COMPOSED, "default attachment title is NFC");
    ts.teardown().await;
}

pub(crate) async fn save_raw_file_record(
    ts: &TestServer,
    board_id: &str,
    stored_name: &str,
    path: String,
    size: i64,
    name: &str,
    extension: &str,
) {
    ts.app
        .store()
        .save_file_record(&fvoci_model::FileRecord {
            id: new_id(),
            container_id: board_id.to_owned(),
            stored_name: stored_name.to_owned(),
            path,
            size,
            name: name.to_owned(),
            extension: extension.to_owned(),
            created_at: 1_700_000_000_000,
            updated_at: None,
            version: 1,
            created_by: ts.client.me().await.id,
            search_text: String::new(),
            search_text_extracted: true,
            search_text_truncated: false,
            blob_id: None,
        })
        .await
        .expect("save raw file record");
}

/// Legacy raw NFD records still serve NFC `Content-Disposition` headers and NFC names.
#[tokio::test]
async fn legacy_nfd_db_record_downloads_and_metadata_normalize_to_nfc() {
    let ts = Setup::local_mode().start().await.init_basic().await;
    let board = open_board(&ts).await;
    let secret = new_secret();
    let legacy_id = format!("{secret}.hwp");
    let stored_at = key_of(&ts, &board.id, &secret).await;
    let content = b"legacy nfd";
    let written = ts.app.files().write(&stored_at, &mut &content[..]).await;
    written.expect("write legacy object");
    save_raw_file_record(
        &ts, &board.id, &legacy_id, stored_at, 10, DECOMPOSED, ".hwp",
    )
    .await;

    let expected =
        "attachment; filename=\"_.hwp\"; filename*=UTF-8''%ED%9A%8C%EC%9D%98%EB%A1%9D.hwp";
    let token = ts.share(&board.id).await;
    let url = file_path(&board, &legacy_id);
    let version = format!("{url}/versions/1");
    let shared = format!("/shared/{}/files/{legacy_id}?readToken={token}", board.id);
    for (label, client, path) in [
        ("getFile", &ts.client, &url),
        ("getFileVersion", &ts.client, &version),
        ("getSharedFile", &ts.anonymous(), &shared),
    ] {
        let response = client.get(path).await;
        response.check_ok();
        let disposition = response.header("content-disposition");
        assert_eq!(disposition, expected, "{label} NFC header");
    }
    let name = name_in_info(&ts.client, &url).await;
    assert_eq!(name, COMPOSED, "getFileRecord normalizes legacy NFD");
    let path = format!("{}/files", board_path(&board));
    let listed: Vec<Value> = ts.client.get(&path).await.ok_json();
    let mut listed = listed.iter();
    let listed = listed.find(|entry| entry["fileId"] == legacy_id);
    let name = &listed.expect("legacy file listed")["name"];
    assert_eq!(name, COMPOSED, "ListedFile normalizes legacy NFD");
    ts.teardown().await;
}

pub(crate) fn local_file_op_count(metrics_body: &str, op: &str) -> f64 {
    crate::metrics::sample(
        metrics_body,
        "fvoci_files_operation_duration_seconds_count",
        &[("backend", "local"), ("operation", op)],
    )
    .unwrap_or_default()
}

/// Serving files and versions never issues a storage `HEAD` call: `200` and `206` perform
/// a single `GET`, while `304`, `412`, `416`, and invalid-path `404` perform `0 HEAD / 0 GET`.
#[tokio::test]
async fn downloads_and_conditional_revalidation_avoid_storage_head_calls() {
    let setup = Setup::native().metrics_at("127.0.0.1:0");
    let ts = setup.start().await.init_basic().await;
    let (board, file_id) = board_with_attachment(&ts).await;
    let url = file_path(&board, &file_id);
    let ver_url = format!("{url}/versions/1");
    let check_calls = async |gets: f64, what: &str| {
        let metrics = crate::metrics::scrape(&ts).await;
        let calls = ["head", "get"].map(|op| local_file_op_count(&metrics, op));
        assert_eq!(calls, [0.0, gets], "HEAD and GET, {what}: {metrics}");
    };

    let first = ts.client.get(&url).await;
    first.check_ok();
    let etag = first.header("etag");
    let lm = first.header("last-modified");
    check_calls(1.0, "after a 200").await;
    let partial = get_with(&ts.client, &url, &[("Range", "bytes=0-4")]).await;
    partial.check_status(StatusCode::PARTIAL_CONTENT);
    assert_eq!(partial.body, b"hello", "range payload matches");
    check_calls(2.0, "after a 206").await;

    // 304 (ETag, IMS, version), 412, 416, and invalid DB path -> 0 HEAD, 0 additional GET.
    let unchanged = StatusCode::NOT_MODIFIED;
    let failed = StatusCode::PRECONDITION_FAILED;
    let unsatisfiable = StatusCode::RANGE_NOT_SATISFIABLE;
    for (target, header, value, expected) in [
        (&url, "If-None-Match", etag.as_str(), unchanged),
        (&url, "If-Modified-Since", &lm, unchanged),
        (&ver_url, "If-None-Match", &etag, unchanged),
        (&url, "If-Unmodified-Since", LONG_AGO, failed),
        (&url, "Range", "bytes=999-1000", unsatisfiable),
    ] {
        let response = get_with(&ts.client, target, &[(header, value)]).await;
        response.check_status(expected);
    }
    let bad_secret = new_secret();
    let bad_id = format!("{bad_secret}.txt");
    let bad_path = key_of(&ts, &board.id, &bad_secret).await;
    save_raw_file_record(&ts, &board.id, &bad_id, bad_path, -1, "bad.txt", ".txt").await;
    let response = ts.client.get(&file_path(&board, &bad_id)).await;
    response.check_error(StatusCode::NOT_FOUND, "file not found");
    check_calls(2.0, "after 304/412/416/invalid-path").await;

    ts.client.get(&ver_url).await.check_ok();
    check_calls(3.0, "after a 200 of a version").await;
    ts.teardown().await;
}
