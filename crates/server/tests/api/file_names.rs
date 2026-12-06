//! The name of a file, end to end, whichever system sent it: names macOS sends decomposed
//! (NFD), with characters Windows takes in no name, and the name of a Windows device, go
//! up in a form and in parts; each comes back down under one name every system takes, in
//! both parameters of its `Content-Disposition`, and in an exported ZIP as NFC UTF-8 marked
//! so (bit 11). The key a file is stored under holds nothing of its name.

use std::io::Cursor;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use fvoci_model::{BlobKey, Block, BlockPatch, BlockPatchBatch, ContainerVisibility, FileKey};
use fvoci_server::app::ChangeNotification;
use reqwest::Method;
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};
use unicode_normalization::UnicodeNormalization as _;

use crate::common::{Client, Setup, TEST_WORKSPACE_ID, TEST_WS, TestServer};
use crate::files::{upload, uploaded_id};

/// A name as it is sent, the name it is stored under, the name every system takes, and
/// the `Content-Disposition` of its download.
struct Named {
    sent: &'static str,
    stored: &'static str,
    in_zip: &'static str,
    header: &'static str,
}

const NAMES: [Named; 3] = [
    Named {
        sent: "한글 보고서: 2026?.pdf",
        stored: "한글 보고서: 2026?.pdf",
        in_zip: "한글 보고서_ 2026_.pdf",
        header: "attachment; filename=\"_ __ 2026_.pdf\"; \
                 filename*=UTF-8''%ED%95%9C%EA%B8%80%20%EB%B3%B4%EA%B3%A0%EC%84%9C_%202026_.pdf",
    },
    Named {
        sent: "이력서_최종(1).hwp",
        stored: "이력서_최종(1).hwp",
        in_zip: "이력서_최종(1).hwp",
        header: "attachment; filename=\"___(1).hwp\"; \
                 filename*=UTF-8''%EC%9D%B4%EB%A0%A5%EC%84%9C_%EC%B5%9C%EC%A2%85%281%29.hwp",
    },
    Named {
        sent: "NUL.pdf",
        stored: "NUL.pdf",
        in_zip: "_NUL.pdf",
        header: "attachment; filename=\"_NUL.pdf\"; filename*=UTF-8''_NUL.pdf",
    },
];

/// The bit of an entry's general purpose flags that says its name is UTF-8.
const UTF8_NAME: u16 = 1 << 11;

/// `name` as macOS sends it: decomposed, and not what it composes to.
fn decomposed(name: &str) -> String {
    let nfd: String = name.nfd().collect();
    if !name.is_ascii() {
        assert_ne!(nfd, name, "the fixture {name} decomposes");
    }
    nfd
}

/// Uploads `bytes` under `name` in parts, as the web app does a large file: the answer.
async fn upload_in_parts(client: &Client, board_id: &str, name: &str, bytes: &[u8]) -> Value {
    let opened = client
        .post(
            &format!("{TEST_WS}/containers/{board_id}/uploads"),
            &json!({"name": name, "size": bytes.len()}),
        )
        .await;
    opened.check_created();
    let upload_id = opened.value()["uploadId"]
        .as_str()
        .expect("an upload")
        .to_owned();
    let digest = format!("sha-256=:{}:", STANDARD.encode(Sha256::digest(bytes)));
    let part = client
        .request(
            Method::PUT,
            &format!("{TEST_WS}/uploads/{upload_id}/parts/1"),
        )
        .header("Content-Type", "application/octet-stream")
        .header("Content-Digest", digest)
        .body(bytes.to_vec());
    Client::send(part).await.check_no_content();
    let done = client
        .post_empty(&format!("{TEST_WS}/uploads/{upload_id}/complete"))
        .await;
    done.check_created();
    done.value()
}

/// How a file goes up.
#[derive(Debug, Clone, Copy)]
enum Sent {
    /// In one `multipart/form-data` request.
    InAForm,
    /// In parts, as the web app sends a large file.
    InParts,
}

/// A board, with a card that each of the files of [`NAMES`] is attached to, sent
/// decomposed as `way` says; and the identifiers of the files.
async fn board_of_names(ts: &TestServer, way: Sent) -> (String, Vec<String>) {
    let board = ts
        .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Open)
        .await;
    let card = ts
        .client
        .post(
            &format!("{TEST_WS}/boards/{}/cards", board.id),
            &json!({"title": "회의"}),
        )
        .await;
    card.check_created();
    let card_id = card.value()["id"].as_str().expect("a card").to_owned();
    let mut files = Vec::new();
    for named in &NAMES {
        let sent = decomposed(named.sent);
        let bytes = named.stored.as_bytes();
        let file_id = match way {
            Sent::InParts => upload_in_parts(&ts.client, &board.id, &sent, bytes).await["fileId"]
                .as_str()
                .expect("a file")
                .to_owned(),
            Sent::InAForm => uploaded_id(&upload(&ts.client, &board.id, &sent, bytes).await),
        };
        ts.client
            .post(
                &format!("{TEST_WS}/boards/{}/cards/{card_id}/attachments", board.id),
                &json!({"fileId": file_id}),
            )
            .await
            .check_created();
        files.push(file_id);
    }
    (board.id, files)
}

/// The flags and the name bytes of the local header at `at` of `raw`, and of the central
/// header at `central`.
fn raw_names(raw: &[u8], at: usize, central: usize) -> [(u16, &[u8]); 2] {
    let u16_at = |at: usize| u16::from_le_bytes([raw[at], raw[at + 1]]);
    assert_eq!(&raw[at..at + 4], b"PK\x03\x04", "a local header");
    assert_eq!(
        &raw[central..central + 4],
        b"PK\x01\x02",
        "a central header"
    );
    let local_length = usize::from(u16_at(at + 26));
    let central_length = usize::from(u16_at(central + 28));
    [
        (u16_at(at + 6), &raw[at + 30..at + 30 + local_length]),
        (
            u16_at(central + 8),
            &raw[central + 46..central + 46 + central_length],
        ),
    ]
}

/// Each name of the Markdown export of `board_id` as its headers hold it: the flags and
/// the bytes of its local header, which must be those of its central one.
async fn exported_names(ts: &TestServer, board_id: &str) -> Vec<(u16, Vec<u8>)> {
    let response = ts
        .client
        .get(&format!("{TEST_WS}/containers/{board_id}/markdown/export"))
        .await;
    response.check_ok();
    let raw = response.body;
    let mut zip = zip::ZipArchive::new(Cursor::new(&raw)).expect("a ZIP");
    let mut names = Vec::new();
    for index in 0..zip.len() {
        let entry = zip.by_index_raw(index).expect("an entry");
        let at = usize::try_from(entry.header_start()).expect("an offset");
        let central = usize::try_from(entry.central_header_start()).expect("an offset");
        let [local, in_central] = raw_names(&raw, at, central);
        assert_eq!(local, in_central, "the local header is the central one");
        assert_eq!(entry.name_raw(), local.1, "what the reader reads");
        names.push((local.0, local.1.to_vec()));
    }
    names
}

#[tokio::test]
async fn a_name_comes_back_as_every_system_takes_it() {
    let ts = Setup::native().start().await.init_basic().await;
    for way in [Sent::InAForm, Sent::InParts] {
        let (board_id, files) = board_of_names(&ts, way).await;
        for (named, file_id) in NAMES.iter().zip(&files) {
            let url = format!("{TEST_WS}/containers/{board_id}/files/{file_id}");
            let info = ts.client.get(&format!("{url}/info")).await;
            info.check_ok();
            assert_eq!(info.value()["name"], named.stored, "{way:?}: stored NFC");
            let download = ts.client.get(&url).await;
            download.check_ok();
            assert_eq!(
                download.header("content-disposition"),
                named.header,
                "{way:?}"
            );
            assert_eq!(download.body, named.stored.as_bytes(), "{way:?}: its bytes");
        }
        let names = exported_names(&ts, &board_id).await;
        for (flags, bytes) in &names {
            let name = std::str::from_utf8(bytes).expect("UTF-8");
            assert_eq!(name.nfc().collect::<String>(), name, "{way:?}: NFC");
            let marked = flags & UTF8_NAME != 0;
            assert_eq!(marked, !name.is_ascii(), "{way:?}: bit 11 of {name}");
        }
        for named in &NAMES {
            let wanted = format!("/files/{}", named.in_zip);
            let found = names.iter().any(|(flags, bytes)| {
                bytes.ends_with(wanted.as_bytes())
                    && (named.in_zip.is_ascii() || flags & UTF8_NAME != 0)
            });
            assert!(found, "{way:?}: {wanted} in {names:?}");
        }
        assert!(
            names
                .iter()
                .any(|(_, bytes)| bytes.ends_with("-회의.md".as_bytes())),
            "{way:?}: the card"
        );
    }
    ts.teardown().await;
}

/// The key a file is stored under is the server's: a UUID blob key (`blobs/{uuid}`) or
/// its organization/board/secret key, none of which has anything of the uploaded name.
#[tokio::test]
async fn no_key_holds_anything_of_a_name() {
    let ts = Setup::native().start().await.init_basic().await;
    for way in [Sent::InAForm, Sent::InParts] {
        let (board_id, files) = board_of_names(&ts, way).await;
        let records = ts
            .app
            .store()
            .get_files_of_container(&board_id)
            .await
            .expect("the board's files");
        assert_eq!(records.len(), NAMES.len());
        for record in records {
            assert!(
                files.contains(&record.stored_name),
                "{}",
                record.stored_name
            );
            if let Some(blob) = BlobKey::parse(&record.path) {
                assert_eq!(record.path, format!("blobs/{}", blob.blob_id));
                let stem = record
                    .stored_name
                    .strip_suffix(&record.extension)
                    .unwrap_or(&record.stored_name);
                assert_eq!(
                    stem.len(),
                    43,
                    "43-char secret stem: {}",
                    record.stored_name
                );
                assert!(
                    stem.bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_'),
                    "{}",
                    record.stored_name
                );
            } else {
                let key = FileKey::parse(&record.path).expect("a key of the server's making");
                assert_eq!(key.container_id, board_id);
                assert_eq!(
                    record.path,
                    format!("{}/{board_id}/{}", key.org_id, key.secret)
                );
                assert!(
                    record.stored_name.starts_with(key.secret) && key.secret.len() == 43,
                    "the secret and an extension: {}",
                    record.stored_name
                );
                assert!(
                    key.secret
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_'),
                    "{}",
                    record.path
                );
            }
            let name = &record.name;
            let shown: Vec<char> = name
                .chars()
                .filter(|c| !c.is_ascii_alphanumeric())
                .collect();
            assert!(
                !record
                    .path
                    .chars()
                    .any(|c| shown.contains(&c) && c != '-' && c != '_'),
                "nothing of {name} is in {}",
                record.path
            );
        }
    }
    ts.teardown().await;
}

/// A name that turns the text around (`invoice\u{202E}fdp.exe` shows as `invoiceexe.pdf`)
/// opens no upload in parts, as it uploads no file in a form (`files.rs`).
#[tokio::test]
async fn a_name_that_turns_around_opens_no_upload() {
    let ts = Setup::native().start().await.init_basic().await;
    let board = ts
        .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Open)
        .await;
    let opened = ts
        .client
        .post(
            &format!("{TEST_WS}/containers/{}/uploads", board.id),
            &json!({"name": "invoice\u{202E}fdp.exe", "size": 1}),
        )
        .await;
    opened.check_bad_request();
    assert_eq!(opened.refused_at(), "/name");
    ts.teardown().await;
}

/// A card shows and saves an attachment under the name its file is kept under, which the
/// upload answers: one too long for a file system is cut between graphemes before its
/// extension, in a form and in parts alike. A request names it no other way, and no write
/// gives it what is no name of a file.
#[tokio::test]
async fn an_attachment_is_called_by_the_name_its_file_is_kept_under() {
    let ts = Setup::native().start().await.init_basic().await;
    let board = ts
        .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Open)
        .await;
    let cards = format!("{TEST_WS}/boards/{}/cards", board.id);
    let card: Value = ts
        .client
        .post(&cards, &json!({"title": "scans"}))
        .await
        .created_json();
    let attachments = format!(
        "{cards}/{}/attachments",
        card["id"].as_str().expect("a card")
    );
    let sent = format!("{}\u{1F44D}\u{1F3FD}.pdf", "a".repeat(249));
    let kept = format!("{}.pdf", "a".repeat(249));
    assert_eq!((sent.len(), kept.len()), (261, 253));
    let mut made = Vec::new();
    for answer in [
        upload(&ts.client, &board.id, &sent, b"scan").await.value(),
        upload_in_parts(&ts.client, &board.id, &sent, b"scan").await,
    ] {
        assert_eq!(answer["name"], json!(kept), "{answer}");
        let file_id = answer["fileId"].as_str().expect("a file");
        let info = format!("{TEST_WS}/containers/{}/files/{file_id}/info", board.id);
        let record: Value = ts.client.get(&info).await.ok_json();
        assert_eq!(record["name"], json!(kept));
        let attachment: Block = ts
            .client
            .post(&attachments, &json!({"fileId": file_id}))
            .await
            .created_json();
        assert_eq!(attachment.title, kept);
        made.push((file_id.to_owned(), attachment));
    }
    let (file_id, attachment) = &made[0];
    let spoof = "invoice\u{202E}fdp.exe";
    ts.client
        .post(&attachments, &json!({"fileId": file_id, "title": spoof}))
        .await
        .check_status(reqwest::StatusCode::BAD_REQUEST);
    let me = ts.client.me().await.id;
    let retitled = |title: &str| BlockPatch {
        title: Some(title.to_owned()),
        ..BlockPatch::default()
    };
    for title in [
        spoof,
        "../../etc/x.pdf",
        "C:\\fakepath\\y.pdf",
        "\u{1112}\u{1161}\u{11AB}.pdf",
    ] {
        let one = ts
            .app
            .patch_block_unchecked(
                &attachment.id,
                &retitled(title),
                &me,
                ChangeNotification::Suppress,
            )
            .await
            .map(drop);
        let batch = BlockPatchBatch {
            block_ids: vec![attachment.id.clone()],
            block_patches: vec![retitled(title)],
        };
        let many = ts
            .app
            .patch_blocks_unchecked(TEST_WORKSPACE_ID, &batch, &me, ChangeNotification::Suppress)
            .await;
        for refused in [one, many] {
            let refused = refused.expect_err("no name of a file").body();
            assert_eq!(refused.status, 400, "{title:?}: {refused:?}");
            assert!(
                refused.detail.contains("the name of its file"),
                "{title:?}: {refused:?}"
            );
        }
    }
    let listed: Vec<Block> = ts.client.get(&attachments).await.ok_json();
    assert!(
        listed.iter().all(|listed| listed.title == kept),
        "{listed:?}"
    );
    ts.teardown().await;
}
