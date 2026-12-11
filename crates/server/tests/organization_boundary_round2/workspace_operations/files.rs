//! File uploads and full archive round trips in the founder's own workspace.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use reqwest::multipart::{Form, Part};
use serde_json::json;
use sha2::{Digest as _, Sha256};

use super::super::routes::archive_entries;
use super::{Case, Parameters};

pub(super) async fn exercise(case: &mut Case, board: &str, card: &str) {
    let at = &[("boardId", board)];
    let payload = format!("{} private file", case.label).into_bytes();
    let filename = format!("{}-private.txt", case.label);
    let request = case.request("uploadFile", at).multipart(Form::new().part(
        "file",
        Part::bytes(payload.clone()).file_name(filename.clone()),
    ));
    let uploaded = case.send("uploadFile", request).await.value();
    let file = case.remember(&uploaded, "fileId");
    let attached = case
        .run(
            "createCardAttachment",
            &[("boardId", board), ("cardId", card)],
            json!({"fileId": file}),
        )
        .await
        .value();
    let attachment = case.remember(&attached, "id");
    let of_card = &[("boardId", board), ("cardId", card)];
    case.present("getCardAttachments", of_card, &attachment)
        .await;
    let of_attachment = &[
        ("boardId", board),
        ("cardId", card),
        ("attachmentId", attachment.as_str()),
    ];
    case.run("deleteCardAttachment", of_attachment, json!({}))
        .await;
    case.run("restoreCardAttachment", of_attachment, json!({}))
        .await;
    case.present("listContainerFiles", at, &filename).await;
    case.present(
        "listCardFiles",
        &[("boardId", board), ("cardId", card)],
        &filename,
    )
    .await;
    let file_at = &[("boardId", board), ("fileId", file.as_str())];
    let received = case.run("getFile", file_at, json!({})).await;
    assert_eq!(
        received.body, payload,
        "the file remains in its organization"
    );
    let info = case
        .present("getFileRecord", file_at, &filename)
        .await
        .value();
    assert_eq!(
        info["size"],
        payload.len(),
        "file metadata matches its contents"
    );
    versions(case, board, &file, &payload).await;
    tus_uploads(case, board).await;
    signed_uploads(case, board).await;
    archives(case, board).await;
}

/// Resumable TUS v1.0.0 upload and termination in the founder's own workspace.
async fn tus_uploads(case: &mut Case, board: &str) {
    let payload = format!("{} private multipart file", case.label).into_bytes();
    let meta = format!(
        "purpose {},containerId {},filename {}",
        STANDARD.encode("file"),
        STANDARD.encode(board),
        STANDARD.encode("parts.txt"),
    );
    let opts = case.request("tusOptions", &[]);
    case.send("tusOptions", opts).await;
    let create = case
        .request("tusCreate", &[])
        .header("Tus-Resumable", "1.0.0")
        .header("Upload-Length", payload.len().to_string())
        .header("Upload-Metadata", meta);
    let created = case.send("tusCreate", create).await;
    let upload = created.header("fvoci-upload-id");
    case.identifiers.push(upload.clone());
    let upload_at = &[("uploadId", upload.as_str())];
    let head_req = case
        .request("tusHead", upload_at)
        .header("Tus-Resumable", "1.0.0");
    let head = case.send("tusHead", head_req).await;
    assert_eq!(head.header("upload-offset"), "0", "TUS starts at 0");
    let completed = part(case, &upload, &payload).await;
    let file = completed.header("fvoci-file-id");
    case.identifiers.push(file.clone());
    let received = case
        .run(
            "getFile",
            &[("boardId", board), ("fileId", &file)],
            json!({}),
        )
        .await;
    assert_eq!(
        received.body, payload,
        "completed parts remain in their organization"
    );
    let ab_meta = format!(
        "purpose {},containerId {},filename {}",
        STANDARD.encode("file"),
        STANDARD.encode(board),
        STANDARD.encode("abandoned.txt"),
    );
    let ab_req = case
        .request("tusCreate", &[])
        .header("Tus-Resumable", "1.0.0")
        .header("Upload-Length", "1")
        .header("Upload-Metadata", ab_meta);
    let abandoned = case
        .send("tusCreate", ab_req)
        .await
        .header("fvoci-upload-id");
    case.identifiers.push(abandoned.clone());
    let term_req = case
        .request("tusTerminate", &[("uploadId", &abandoned)])
        .header("Tus-Resumable", "1.0.0");
    case.send("tusTerminate", term_req).await;
}

/// A file sent to the bucket on the `PUT` the server signs, signed again, committed and
/// read in the founder's own workspace; another opened and given up.
async fn signed_uploads(case: &mut Case, board: &str) {
    let payload = format!("{} signed file", case.label).into_bytes();
    let new = |name: &str, size: usize| json!({ "containerId": board, "name": name, "size": size, "contentType": "text/plain" });
    let opened = case
        .run("openSignedUpload", &[], new("signed.txt", payload.len()))
        .await
        .value();
    let upload = case.remember(&opened, "id");
    let upload_at = &[("uploadId", upload.as_str())];
    let signed = case
        .run("signSignedUpload", upload_at, json!({}))
        .await
        .value();
    let put = &signed["requests"][0];
    let mut request = reqwest::Client::new()
        .put(put["url"].as_str().expect("a signed URL"))
        .body(payload.clone());
    for (name, value) in put["headers"].as_object().expect("its headers") {
        request = request.header(name, value.as_str().expect("a value"));
    }
    let sent = request.send().await.expect("the bucket answers");
    assert!(sent.status().is_success(), "the bucket takes the file");
    let committed = case
        .run("commitSignedUpload", upload_at, json!({}))
        .await
        .value();
    let file = case.remember(&committed, "fileId");
    let received = case
        .run(
            "getFile",
            &[("boardId", board), ("fileId", &file)],
            json!({}),
        )
        .await;
    assert_eq!(received.body, payload, "the file sent is the board's");
    let given_up = case
        .run("openSignedUpload", &[], new("given-up.txt", 1))
        .await
        .value();
    let given_up = case.remember(&given_up, "id");
    case.run("cancelSignedUpload", &[("uploadId", &given_up)], json!({}))
        .await;
}

/// The versions of the file: another upload becomes its second, the first is read and
/// gone back to, so the file is what it was.
async fn versions(case: &mut Case, board: &str, file: &str, first: &[u8]) {
    let at = &[("boardId", board)];
    let file_at = &[("boardId", board), ("fileId", file)];
    case.present("getFileVersions", file_at, "\"version\":1")
        .await;
    let request = case.request("uploadFile", at).multipart(Form::new().part(
        "file",
        Part::bytes(format!("{} private version", case.label).into_bytes()).file_name("next.txt"),
    ));
    let next = case.send("uploadFile", request).await.value();
    let next = case.remember(&next, "fileId");
    case.run(
        "addFileVersion",
        file_at,
        json!({"baseVersion": 1, "fileId": next}),
    )
    .await;
    let first_at = &[("boardId", board), ("fileId", file), ("version", "1")];
    let kept = case.run("getFileVersion", first_at, json!({})).await;
    assert_eq!(
        kept.body, first,
        "an older version remains in its organization"
    );
    let diff = case
        .run(
            "getFileVersionDiff",
            &[
                ("boardId", board),
                ("fileId", file),
                ("fromVersion", "1"),
                ("toVersion", "2"),
            ],
            json!({}),
        )
        .await
        .value();
    assert_eq!(diff["fromVersion"], 1, "diff reports base version");
    assert_eq!(diff["toVersion"], 2, "diff reports target version");
    assert_eq!(
        diff["supported"], false,
        "plain .txt is not a rich document diff"
    );
    case.run("restoreFileVersion", first_at, json!({"baseVersion": 2}))
        .await;
    lease(case, file_at).await;
}

/// The file's lease: the founder takes it, is told it is theirs, and lets it go.
async fn lease(case: &mut Case, file_at: Parameters<'_>) {
    let held = case
        .run("holdFileLease", file_at, json!({"leaseId": ""}))
        .await
        .value();
    let lease = case.remember(&held, "leaseId");
    case.present("getFileLease", file_at, "\"editing\":true")
        .await;
    let lease_at = &[file_at, &[("leaseId", lease.as_str())]].concat();
    case.run("releaseFileLease", lease_at, json!({})).await;
}

pub(super) async fn part(
    case: &mut Case,
    upload: &str,
    bytes: &[u8],
) -> crate::common::ApiResponse {
    let checksum = format!("sha256 {}", STANDARD.encode(Sha256::digest(bytes)));
    let request = case
        .request("tusPatch", &[("uploadId", upload)])
        .header("Tus-Resumable", "1.0.0")
        .header("Content-Type", "application/offset+octet-stream")
        .header("Upload-Offset", "0")
        .header("Upload-Checksum", checksum)
        .body(bytes.to_vec());
    case.send("tusPatch", request).await
}

async fn archives(case: &mut Case, board: &str) {
    let archive = case
        .run("exportContainerArchive", &[("boardId", board)], json!({}))
        .await;
    assert!(
        archive.body.starts_with(b"PK"),
        "a board export is an archive"
    );
    let all = case.run("exportWorkspaceArchive", &[], json!({})).await;
    assert!(
        all.body.starts_with(b"PK"),
        "a workspace export is an archive"
    );
    check_archive(case, &archive.body);
    check_archive(case, &all.body);
    let markdown = case
        .run("exportContainerMarkdown", &[("boardId", board)], json!({}))
        .await;
    assert!(
        markdown.body.starts_with(b"PK"),
        "a board's Markdown is a ZIP"
    );
    check_archive(case, &markdown.body);
    let upload = stage_import_upload(case, &archive.body).await;
    case.run("importArchive", &[], json!({"uploadId": upload}))
        .await;
    let boards = case.run("getWorkspaceBoards", &[], json!({})).await.value();
    let copies = boards
        .as_array()
        .expect("boards")
        .iter()
        .filter(|candidate| candidate["title"] == format!("secret {} renamed", case.label))
        .count();
    assert_eq!(copies, 2, "import makes a second copy in this workspace");

    let mig_upload = stage_import_upload(case, &archive.body).await;
    let inspected = case
        .run("inspectMigration", &[], json!({"uploadId": mig_upload}))
        .await
        .value();
    assert_eq!(
        inspected["detectedFormat"], "fvoci",
        "migration inspect sniffs the exported .fvoci archive"
    );
    case.run(
        "commitMigration",
        &[],
        json!({"uploadId": mig_upload, "skipDuplicates": true}),
    )
    .await;
}

async fn stage_import_upload(case: &mut Case, bytes: &[u8]) -> String {
    let meta = format!(
        "purpose {},filename {}",
        STANDARD.encode("import"),
        STANDARD.encode("parity.fvoci"),
    );
    let create = case
        .request("tusCreate", &[])
        .header("Tus-Resumable", "1.0.0")
        .header("Upload-Length", bytes.len().to_string())
        .header("Upload-Metadata", meta);
    let upload = case
        .send("tusCreate", create)
        .await
        .header("fvoci-upload-id");
    case.identifiers.push(upload.clone());
    part(case, &upload, bytes).await;
    upload
}

fn check_archive(case: &Case, bytes: &[u8]) {
    let entries = archive_entries(bytes);
    for (_, contents) in &entries {
        case.assert_is_ours("exported archive", contents);
    }
    assert!(
        entries
            .iter()
            .any(|(_, contents)| String::from_utf8_lossy(contents).contains(&case.label)),
        "archive contains this organization's board"
    );
}
