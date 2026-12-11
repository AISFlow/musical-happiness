//! PG18 API tests of the hub's academic formats (`29V`): an Anki deck into the
//! importer's FSRS cards, a bibliography into their library, a Common Cartridge into a
//! course; and for each, that the dry run stores nothing and agrees with a commit that
//! names no format.

mod anki;
mod bibliography;
mod cartridge;

use std::io::{Cursor, Write as _};

use base64::Engine as _;
use reqwest::Method;
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};

use crate::common::{ApiResponse, Client, Setup, TEST_WORKSPACE_ID, TEST_WS};
use crate::own_space::own_workspace;

/// Uploads `bytes` named `file_name` as an import (TUS, `purpose=import`).
pub(super) async fn upload(client: &Client, file_name: &str, bytes: &[u8]) -> String {
    upload_to(client, TEST_WORKSPACE_ID, file_name, bytes).await
}

/// Uploads `bytes` named `file_name` as an import into `workspace`.
async fn upload_to(client: &Client, workspace: &str, file_name: &str, bytes: &[u8]) -> String {
    let b64 = base64::engine::general_purpose::STANDARD;
    let meta = format!(
        "purpose {},filename {}",
        b64.encode("import"),
        b64.encode(file_name)
    );
    let opened = Client::send(
        client
            .request(Method::POST, &format!("/w/{workspace}/uploads"))
            .header("Tus-Resumable", "1.0.0")
            .header("Upload-Length", bytes.len().to_string())
            .header("Upload-Metadata", meta),
    )
    .await;
    opened.check_created();
    let upload_id = opened.header("fvoci-upload-id");
    let digest = b64.encode(Sha256::digest(bytes));
    Client::send(
        client
            .request(
                Method::PATCH,
                &format!("/w/{workspace}/uploads/{upload_id}"),
            )
            .header("Tus-Resumable", "1.0.0")
            .header("Content-Type", "application/offset+octet-stream")
            .header("Upload-Offset", "0")
            .header("Upload-Checksum", format!("sha256 {digest}"))
            .body(bytes.to_vec()),
    )
    .await
    .check_no_content();
    upload_id
}

pub(super) async fn inspect(client: &Client, upload_id: &str) -> ApiResponse {
    client
        .post(
            &format!("{TEST_WS}/migrations/inspect"),
            &json!({ "uploadId": upload_id }),
        )
        .await
}

pub(super) async fn commit(client: &Client, body: &Value) -> ApiResponse {
    client
        .post(&format!("{TEST_WS}/migrations/commit"), body)
        .await
}

pub(super) fn zip_of(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, bytes) in entries {
        writer.start_file(*name, options).expect("start zip entry");
        writer.write_all(bytes).expect("write zip entry");
    }
    writer.finish().expect("finish zip").into_inner()
}

/// How many rows a table has, read as the tables' owner.
pub(super) async fn count_rows(ts: &crate::common::TestServer, table: &str) -> i64 {
    ts.app
        .store()
        .system()
        .count_rows(table)
        .await
        .expect("a count")
}

#[tokio::test]
async fn each_academic_dry_run_stores_nothing_and_agrees_with_a_commit_that_names_no_format() {
    let ts = Setup::native().start().await.init_basic().await;
    let fixtures: [(&str, Vec<u8>, &str); 4] = [
        ("deck.apkg", anki::sample_apkg(), "anki"),
        (
            "library.xml",
            bibliography::ENDNOTE_XML.as_bytes().to_vec(),
            "bibliography",
        ),
        (
            "library.enw",
            bibliography::ENW.as_bytes().to_vec(),
            "bibliography",
        ),
        (
            "course.imscc",
            cartridge::sample_imscc(),
            "common_cartridge",
        ),
    ];
    for (name, bytes, format) in fixtures {
        let tables = [
            "fsrs_cards",
            "library_items",
            "containers",
            "blocks",
            "files",
        ];
        let mut before = Vec::new();
        for table in tables {
            before.push(count_rows(&ts, table).await);
        }
        let upload_id = upload(&ts.client, name, &bytes).await;
        let inspected = inspect(&ts.client, &upload_id).await.value();
        assert_eq!(inspected["detectedFormat"], format, "{name}: {inspected}");
        assert_eq!(inspected["conceptBridgeKey"], "academic_lms", "{name}");
        let mut after = Vec::new();
        for table in tables {
            after.push(count_rows(&ts, table).await);
        }
        assert_eq!(before, after, "{name}: a dry run stores nothing");
        let committed = commit(&ts.client, &json!({ "uploadId": upload_id }))
            .await
            .value();
        assert_eq!(
            committed["summary"]["format"], format,
            "{name}: {committed}"
        );
        assert_eq!(committed["detectedFormat"], format, "{name}");
    }
    ts.teardown().await;
}

#[tokio::test]
async fn a_personal_space_takes_each_academic_format_as_its_own() {
    let ts = Setup::native().start().await.init_basic().await;
    let own = own_workspace(&ts.client).await.id;
    let fixtures: [(&str, Vec<u8>, &str); 3] = [
        ("deck.apkg", anki::sample_apkg(), "anki"),
        (
            "library.enw",
            bibliography::ENW.as_bytes().to_vec(),
            "bibliography",
        ),
        (
            "course.imscc",
            cartridge::sample_imscc(),
            "common_cartridge",
        ),
    ];
    for (name, bytes, format) in fixtures {
        let upload_id = upload_to(&ts.client, &own, name, &bytes).await;
        let committed = ts
            .client
            .post(
                &format!("/w/{own}/migrations/commit"),
                &json!({ "uploadId": upload_id }),
            )
            .await
            .value();
        assert_eq!(committed["detectedFormat"], format, "{name}: {committed}");
    }
    let cards = ts
        .client
        .get(&format!("/w/{own}/learning/fsrs/cards"))
        .await
        .value();
    assert_eq!(cards["totalCount"], 3, "{cards}");
    let items = ts
        .client
        .get(&format!("/w/{own}/library/items?scope=mine"))
        .await
        .value();
    assert!(items.to_string().contains("Deep learning"), "{items}");
    // Nothing of it is in the organization's workspace.
    let shared = ts
        .client
        .get(&format!("{TEST_WS}/learning/fsrs/cards"))
        .await
        .value();
    assert_eq!(shared["totalCount"], 0, "{shared}");
    ts.teardown().await;
}
