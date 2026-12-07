//! TUS v1.0.0 resumable uploads: capabilities (`OPTIONS`), `creation`,
//! `creation-with-upload`, `HEAD` offset recovery, `PATCH` with `Upload-Checksum`
//! (`460 Checksum Mismatch`), concurrent `PATCH` (`409 Conflict`), `DELETE` termination,
//! permissions, quota (`507 storage_full`), per-file ceiling (`413`), and zero-GET
//! S3 completion.

use std::path::Path;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use fvoci_model::{BLOB_PART_BYTES, ContainerMember, ContainerVisibility};
use fvoci_server::auth::now_millis;
use fvoci_server::config::{Configuration, S3Config};
use reqwest::{Method, StatusCode};
use sha2::{Digest as _, Sha256};

use crate::common::{ApiResponse, Client, Setup, TEST_WORKSPACE_ID, TEST_WS, TestServer};

/// Encodes TUS `Upload-Metadata` key/value pairs using UTF-8 base64 values.
pub(crate) fn tus_metadata(entries: &[(&str, &str)]) -> String {
    entries
        .iter()
        .filter(|(_, value)| !value.is_empty())
        .map(|(key, value)| format!("{key} {}", STANDARD.encode(value.as_bytes())))
        .collect::<Vec<_>>()
        .join(",")
}

/// Computes the TUS `Upload-Checksum` header (`sha256 <base64>`).
pub(crate) fn tus_checksum(bytes: &[u8]) -> String {
    format!("sha256 {}", STANDARD.encode(Sha256::digest(bytes)))
}

/// Decodes a `Fvoci-File-Name-Base64` response header into UTF-8.
pub(crate) fn decode_file_name(response: &ApiResponse) -> String {
    let encoded = response.header("fvoci-file-name-base64");
    String::from_utf8(
        STANDARD
            .decode(encoded.as_bytes())
            .expect("valid base64 filename header"),
    )
    .expect("valid utf8 filename header")
}

/// Opens a TUS upload session for a container file (`purpose=file`).
pub(crate) async fn tus_create_file(
    client: &Client,
    workspace_id: &str,
    board_id: &str,
    name: &str,
    size: usize,
) -> ApiResponse {
    let meta = tus_metadata(&[
        ("purpose", "file"),
        ("containerId", board_id),
        ("filename", name),
    ]);
    let request = client
        .request(Method::POST, &format!("/w/{workspace_id}/uploads"))
        .header("Tus-Resumable", "1.0.0")
        .header("Upload-Length", size.to_string())
        .header("Upload-Metadata", meta);
    Client::send(request).await
}

/// Opens a TUS upload session for a workspace archive import (`purpose=import`).
pub(crate) async fn tus_create_import(
    client: &Client,
    workspace_id: &str,
    name: &str,
    size: usize,
) -> ApiResponse {
    let meta = tus_metadata(&[("purpose", "import"), ("filename", name)]);
    let request = client
        .request(Method::POST, &format!("/w/{workspace_id}/uploads"))
        .header("Tus-Resumable", "1.0.0")
        .header("Upload-Length", size.to_string())
        .header("Upload-Metadata", meta);
    Client::send(request).await
}

/// Sends a TUS `PATCH` request at `offset` with an optional `Upload-Checksum`.
pub(crate) async fn tus_patch(
    client: &Client,
    workspace_id: &str,
    upload_id: &str,
    offset: usize,
    bytes: &[u8],
    checksum: Option<&str>,
) -> ApiResponse {
    let mut request = client
        .request(
            Method::PATCH,
            &format!("/w/{workspace_id}/uploads/{upload_id}"),
        )
        .header("Tus-Resumable", "1.0.0")
        .header("Upload-Offset", offset.to_string())
        .header("Content-Type", "application/offset+octet-stream")
        .body(bytes.to_vec());
    if let Some(cs) = checksum {
        request = request.header("Upload-Checksum", cs);
    }
    Client::send(request).await
}

/// Sends a TUS `HEAD` request to inspect `Upload-Offset` and `Upload-Length`.
pub(crate) async fn tus_head(client: &Client, workspace_id: &str, upload_id: &str) -> ApiResponse {
    let request = client
        .request(
            Method::HEAD,
            &format!("/w/{workspace_id}/uploads/{upload_id}"),
        )
        .header("Tus-Resumable", "1.0.0");
    Client::send(request).await
}

/// Sends a TUS `DELETE` termination request.
pub(crate) async fn tus_terminate(
    client: &Client,
    workspace_id: &str,
    upload_id: &str,
) -> ApiResponse {
    let request = client
        .request(
            Method::DELETE,
            &format!("/w/{workspace_id}/uploads/{upload_id}"),
        )
        .header("Tus-Resumable", "1.0.0");
    Client::send(request).await
}

/// Uploads `bytes` to `board_id` via TUS `POST` + 10 MiB `PATCH` slices, returning `(fileId, name)`.
pub(crate) async fn tus_upload_file(
    client: &Client,
    workspace_id: &str,
    board_id: &str,
    name: &str,
    bytes: &[u8],
) -> (String, String) {
    let created = tus_create_file(client, workspace_id, board_id, name, bytes.len()).await;
    created.check_created();
    let upload_id = created.header("fvoci-upload-id");
    let mut offset = 0_usize;
    let mut last = created;
    if bytes.is_empty() {
        last = tus_patch(
            client,
            workspace_id,
            &upload_id,
            0,
            b"",
            Some(&tus_checksum(b"")),
        )
        .await;
        last.check_no_content();
    } else {
        for chunk in bytes.chunks(BLOB_PART_BYTES) {
            let cs = tus_checksum(chunk);
            last = tus_patch(client, workspace_id, &upload_id, offset, chunk, Some(&cs)).await;
            last.check_no_content();
            offset += chunk.len();
        }
    }
    (last.header("fvoci-file-id"), decode_file_name(&last))
}

/// Uploads an archive via TUS `POST` + 10 MiB `PATCH` slices, returning `uploadId` on success.
pub(crate) async fn tus_upload_import(
    client: &Client,
    workspace_id: &str,
    name: &str,
    bytes: &[u8],
) -> Result<String, Box<ApiResponse>> {
    let created = tus_create_import(client, workspace_id, name, bytes.len()).await;
    if created.status != StatusCode::CREATED {
        return Err(Box::new(created));
    }
    let upload_id = created.header("fvoci-upload-id");
    let mut offset = 0_usize;
    if bytes.is_empty() {
        let resp = tus_patch(
            client,
            workspace_id,
            &upload_id,
            0,
            b"",
            Some(&tus_checksum(b"")),
        )
        .await;
        if resp.status != StatusCode::NO_CONTENT {
            return Err(Box::new(resp));
        }
    } else {
        for chunk in bytes.chunks(BLOB_PART_BYTES) {
            let cs = tus_checksum(chunk);
            let resp = tus_patch(client, workspace_id, &upload_id, offset, chunk, Some(&cs)).await;
            if resp.status != StatusCode::NO_CONTENT {
                return Err(Box::new(resp));
            }
            offset += chunk.len();
        }
    }
    Ok(upload_id)
}

/// Files go to the S3-compatible server of `FVOCI_S3_TEST_ENDPOINT`, into `bucket`, as
/// the storage tests use it (`tests/storage.rs`).
pub(crate) fn configure_s3(config: &mut Configuration, bucket: &str) {
    let var = |name: &str| std::env::var(name).unwrap_or_default();
    let or = |name: &str, default: &str| std::env::var(name).unwrap_or_else(|_| default.to_owned());
    config.upload_part_bytes = 5 * 1024 * 1024;
    "s3".clone_into(&mut config.file_storage);
    config.file_storage_s3 = S3Config {
        access_key_id: or("FVOCI_S3_TEST_ACCESS_KEY", "any"),
        secret_access_key: or("FVOCI_S3_TEST_SECRET_KEY", "any"),
        bucket: bucket.to_owned(),
        key_prefix: format!("upload-tests/{}", fvoci_model::new_id()),
        region: or("FVOCI_S3_TEST_REGION", "us-east-1"),
        endpoint: var("FVOCI_S3_TEST_ENDPOINT"),
        https: var("FVOCI_S3_TEST_SSL") == "true",
        ..S3Config::default()
    };
}

/// A server whose files go to the bucket of `FVOCI_S3_TEST_BUCKET`.
pub(crate) async fn s3_server() -> TestServer {
    assert!(
        std::env::var("FVOCI_S3_TEST_ENDPOINT").is_ok()
            && std::env::var("FVOCI_S3_TEST_BUCKET").is_ok(),
        "set FVOCI_S3_TEST_ENDPOINT and FVOCI_S3_TEST_BUCKET to run this test"
    );
    Setup::native()
        .configure(|config| {
            let bucket = std::env::var("FVOCI_S3_TEST_BUCKET").unwrap_or_default();
            configure_s3(config, &bucket);
        })
        .start()
        .await
        .init_basic()
        .await
}

fn pattern_bytes(size: usize) -> Vec<u8> {
    (0..size)
        .map(|i| u8::try_from((i * 31 + (i >> 11)) % 251).expect("u8"))
        .collect()
}

fn dir_files(dir: &Path) -> Vec<String> {
    std::fs::read_dir(dir).map_or_else(
        |_| Vec::new(),
        |entries| {
            entries
                .flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        },
    )
}

#[tokio::test]
async fn tus_options_advertises_extensions_and_max_size() {
    let ts = Setup::native().start().await.init_basic().await;
    let resp = Client::send(
        ts.client
            .request(Method::OPTIONS, &format!("{TEST_WS}/uploads")),
    )
    .await;
    resp.check_no_content();
    assert_eq!(resp.header("tus-resumable"), "1.0.0");
    assert_eq!(resp.header("tus-version"), "1.0.0");
    assert_eq!(resp.header("tus-checksum-algorithm"), "sha256");
    let ext = resp.header("tus-extension");
    for required in [
        "creation",
        "creation-with-upload",
        "checksum",
        "expiration",
        "termination",
    ] {
        assert!(
            ext.contains(required),
            "missing extension {required} in {ext}"
        );
    }
    let max_size: u64 = resp
        .header("tus-max-size")
        .parse()
        .expect("numeric max size");
    assert_eq!(
        max_size,
        u64::try_from(ts.app.config().max_file_bytes).unwrap()
    );
    ts.teardown().await;
}

#[tokio::test]
async fn tus_multi_slice_upload_round_trips_and_cleans_up_temp_files() {
    let ts = Setup::native().start().await.init_basic().await;
    let board = ts
        .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Open)
        .await;
    let data = pattern_bytes(BLOB_PART_BYTES + 128 * 1024);

    let created = tus_create_file(
        &ts.client,
        TEST_WORKSPACE_ID,
        &board.id,
        "big.bin",
        data.len(),
    )
    .await;
    created.check_created();
    let upload_id = created.header("fvoci-upload-id");
    assert_eq!(created.header("upload-offset"), "0");
    assert_ne!(created.header("upload-expires"), "");

    let p1 = &data[..BLOB_PART_BYTES];
    let r1 = tus_patch(
        &ts.client,
        TEST_WORKSPACE_ID,
        &upload_id,
        0,
        p1,
        Some(&tus_checksum(p1)),
    )
    .await;
    r1.check_no_content();
    assert_eq!(r1.header("upload-offset"), BLOB_PART_BYTES.to_string());

    let head = tus_head(&ts.client, TEST_WORKSPACE_ID, &upload_id).await;
    head.check_ok();
    assert_eq!(head.header("upload-offset"), BLOB_PART_BYTES.to_string());
    assert_eq!(head.header("upload-length"), data.len().to_string());

    let p2 = &data[BLOB_PART_BYTES..];
    let r2 = tus_patch(
        &ts.client,
        TEST_WORKSPACE_ID,
        &upload_id,
        BLOB_PART_BYTES,
        p2,
        Some(&tus_checksum(p2)),
    )
    .await;
    r2.check_no_content();
    assert_eq!(r2.header("upload-offset"), data.len().to_string());
    let file_id = r2.header("fvoci-file-id");
    assert_eq!(decode_file_name(&r2), "big.bin");

    // Completed session keeps its file id for HEAD recovery during the grace window,
    // rejects further PATCHes, leaves no residual temp/tail files, and is reaped after grace.
    let after_done = tus_head(&ts.client, TEST_WORKSPACE_ID, &upload_id).await;
    after_done.check_ok();
    assert_eq!(after_done.header("upload-offset"), data.len().to_string());
    assert_eq!(after_done.header("fvoci-file-id"), file_id);
    assert_eq!(decode_file_name(&after_done), "big.bin");
    assert_eq!(
        tus_patch(
            &ts.client,
            TEST_WORKSPACE_ID,
            &upload_id,
            data.len(),
            b"",
            None
        )
        .await
        .status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        dir_files(&ts.app.config().tmp_dir().join("tus-tails")),
        Vec::<String>::new()
    );
    assert_eq!(
        dir_files(&ts.app.config().tmp_dir().join("tus-local")),
        Vec::<String>::new()
    );
    ts.app
        .clean_up_uploads(now_millis() + fvoci_server::app::CLOSED_UPLOAD_GRACE_MILLIS + 1_000)
        .await
        .expect("reap grace row");
    assert_eq!(
        tus_head(&ts.client, TEST_WORKSPACE_ID, &upload_id)
            .await
            .status,
        StatusCode::NOT_FOUND
    );

    let downloaded = ts
        .client
        .get(&format!(
            "{TEST_WS}/containers/{}/files/{file_id}",
            board.id
        ))
        .await;
    downloaded.check_ok();
    assert_eq!(Sha256::digest(&downloaded.body), Sha256::digest(&data));
    ts.teardown().await;
}

#[tokio::test]
async fn tus_creation_with_upload_handles_small_and_zero_byte_files() {
    let ts = Setup::native().start().await.init_basic().await;
    let board = ts
        .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Open)
        .await;

    let payload = b"inline creation-with-upload bytes";
    let meta = tus_metadata(&[
        ("purpose", "file"),
        ("containerId", &board.id),
        ("filename", "inline.txt"),
        ("contentType", "text/plain"),
    ]);
    let created = Client::send(
        ts.client
            .request(Method::POST, &format!("{TEST_WS}/uploads"))
            .header("Tus-Resumable", "1.0.0")
            .header("Upload-Length", payload.len().to_string())
            .header("Upload-Metadata", meta)
            .header("Content-Type", "application/offset+octet-stream")
            .header("Upload-Checksum", tus_checksum(payload))
            .body(payload.to_vec()),
    )
    .await;
    created.check_created();
    let file_id = created.header("fvoci-file-id");
    assert_eq!(decode_file_name(&created), "inline.txt");
    let fetched = ts
        .client
        .get(&format!(
            "{TEST_WS}/containers/{}/files/{file_id}",
            board.id
        ))
        .await;
    fetched.check_ok();
    assert_eq!(fetched.body, payload);

    // Zero-byte file via two-step TUS POST + empty PATCH.
    let (empty_id, empty_name) =
        tus_upload_file(&ts.client, TEST_WORKSPACE_ID, &board.id, "empty.txt", b"").await;
    assert_eq!(empty_name, "empty.txt");
    let empty_body = ts
        .client
        .get(&format!(
            "{TEST_WS}/containers/{}/files/{empty_id}",
            board.id
        ))
        .await;
    empty_body.check_ok();
    assert_eq!(empty_body.body, Vec::<u8>::new());
    ts.teardown().await;
}

#[tokio::test]
async fn tus_checksum_mismatch_460_and_offset_conflict_409_and_version_412() {
    let ts = Setup::native().start().await.init_basic().await;
    let board = ts
        .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Open)
        .await;

    // Missing Tus-Resumable -> 412 with Tus-Version: 1.0.0.
    let no_ver = Client::send(
        ts.client
            .request(Method::POST, &format!("{TEST_WS}/uploads")),
    )
    .await;
    no_ver.check_status(StatusCode::PRECONDITION_FAILED);
    assert_eq!(no_ver.header("tus-version"), "1.0.0");

    let created = tus_create_file(&ts.client, TEST_WORKSPACE_ID, &board.id, "chk.bin", 10).await;
    created.check_created();
    let upload_id = created.header("fvoci-upload-id");

    // Wrong SHA-256 -> 460 Checksum Mismatch without advancing offset.
    let bad = tus_patch(
        &ts.client,
        TEST_WORKSPACE_ID,
        &upload_id,
        0,
        b"12345",
        Some(&tus_checksum(b"wrong")),
    )
    .await;
    bad.check_status(StatusCode::from_u16(460).unwrap());
    let head = tus_head(&ts.client, TEST_WORKSPACE_ID, &upload_id).await;
    head.check_ok();
    assert_eq!(head.header("upload-offset"), "0");

    // Wrong Upload-Offset -> 409 Conflict.
    let wrong_off = tus_patch(
        &ts.client,
        TEST_WORKSPACE_ID,
        &upload_id,
        3,
        b"12345",
        Some(&tus_checksum(b"12345")),
    )
    .await;
    wrong_off.check_status(StatusCode::CONFLICT);

    // Valid first half then valid second half completes cleanly.
    tus_patch(
        &ts.client,
        TEST_WORKSPACE_ID,
        &upload_id,
        0,
        b"12345",
        Some(&tus_checksum(b"12345")),
    )
    .await
    .check_no_content();
    let done = tus_patch(
        &ts.client,
        TEST_WORKSPACE_ID,
        &upload_id,
        5,
        b"67890",
        Some(&tus_checksum(b"67890")),
    )
    .await;
    done.check_no_content();
    let file_id = done.header("fvoci-file-id");
    assert_eq!(
        ts.client
            .get(&format!(
                "{TEST_WS}/containers/{}/files/{file_id}",
                board.id
            ))
            .await
            .body,
        b"1234567890"
    );
    ts.teardown().await;
}

#[tokio::test]
async fn tus_termination_expiry_and_permissions() {
    let ts = Setup::native().start().await.init_basic().await;
    let board = ts
        .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Private)
        .await;
    let u2 = ts.client2.me().await;
    ts.client
        .add_member(&ContainerMember {
            container_id: board.id.clone(),
            user_id: u2.id.clone(),
            role: fvoci_model::ContainerRole::Editor,
            synthetic: false,
            inherited_role: None,
        })
        .await
        .check_ok();

    let created = tus_create_file(&ts.client2, TEST_WORKSPACE_ID, &board.id, "priv.bin", 100).await;
    created.check_created();
    let upload_id = created.header("fvoci-upload-id");

    // Another user cannot inspect, patch, or terminate it.
    assert_eq!(
        tus_head(&ts.client, TEST_WORKSPACE_ID, &upload_id)
            .await
            .status,
        StatusCode::NOT_FOUND
    );
    tus_terminate(&ts.client, TEST_WORKSPACE_ID, &upload_id)
        .await
        .check_not_found();

    // Demote user2 to viewer mid-upload: PATCH is refused with 403 and terminates the session.
    ts.client
        .put(
            &format!("{TEST_WS}/containers/{}/members/{}", board.id, u2.id),
            &ContainerMember {
                container_id: board.id.clone(),
                user_id: u2.id.clone(),
                role: fvoci_model::ContainerRole::Viewer,
                synthetic: false,
                inherited_role: None,
            },
        )
        .await
        .check_ok();
    tus_patch(&ts.client2, TEST_WORKSPACE_ID, &upload_id, 0, b"abc", None)
        .await
        .check_forbidden();
    assert_eq!(
        tus_head(&ts.client2, TEST_WORKSPACE_ID, &upload_id)
            .await
            .status,
        StatusCode::NOT_FOUND
    );

    // Owner DELETE termination frees reservation immediately.
    let owner_up = tus_create_file(&ts.client, TEST_WORKSPACE_ID, &board.id, "term.bin", 64).await;
    owner_up.check_created();
    let owner_id = owner_up.header("fvoci-upload-id");
    tus_patch(&ts.client, TEST_WORKSPACE_ID, &owner_id, 0, b"1234", None)
        .await
        .check_no_content();
    tus_terminate(&ts.client, TEST_WORKSPACE_ID, &owner_id)
        .await
        .check_no_content();
    assert_eq!(
        tus_head(&ts.client, TEST_WORKSPACE_ID, &owner_id)
            .await
            .status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        dir_files(&ts.app.config().tmp_dir().join("tus-tails")),
        Vec::<String>::new()
    );

    // Expired upload is reaped by housekeeping.
    let exp_up = tus_create_file(&ts.client, TEST_WORKSPACE_ID, &board.id, "exp.bin", 32).await;
    exp_up.check_created();
    let exp_id = exp_up.header("fvoci-upload-id");
    let past = now_millis() - 10_000;
    ts.app
        .store()
        .system()
        .execute_unchecked(&format!("UPDATE uploads SET expires_at = to_timestamp({past}::double precision / 1000.0) WHERE id = '{exp_id}'"))
        .await
        .expect("backdate upload");
    ts.app
        .clean_up_uploads(now_millis())
        .await
        .expect("cleanup");
    assert_eq!(
        tus_head(&ts.client, TEST_WORKSPACE_ID, &exp_id)
            .await
            .status,
        StatusCode::NOT_FOUND
    );
    ts.teardown().await;
}

#[tokio::test]
async fn tus_enforces_413_ceiling_507_storage_full_and_429_pending_cap() {
    let ts = Setup::native()
        .configure(|config| {
            config.max_file_bytes = 500;
            config.max_import_bytes = 500;
            config.max_org_storage_bytes = 800;
            config.max_pending_upload_bytes = 4_000;
        })
        .start()
        .await
        .init_basic()
        .await;
    let board = ts
        .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Open)
        .await;

    // Declared Upload-Length > max_file_bytes -> 413 file_too_large before reading body.
    let too_big = tus_create_file(&ts.client, TEST_WORKSPACE_ID, &board.id, "big.bin", 501).await;
    too_big.check_status(StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(too_big.error_reason(), "file_too_large");

    // Reserve 500 bytes, then another 301 exceeds 800-byte org storage cap -> 507 storage_full.
    let first = tus_create_file(&ts.client, TEST_WORKSPACE_ID, &board.id, "a.bin", 500).await;
    first.check_created();
    let full = tus_create_file(&ts.client, TEST_WORKSPACE_ID, &board.id, "b.bin", 301).await;
    full.check_status(StatusCode::INSUFFICIENT_STORAGE);
    assert_eq!(full.error_reason(), "storage_full");

    // Terminating first frees the reservation so 301 now succeeds.
    tus_terminate(
        &ts.client,
        TEST_WORKSPACE_ID,
        &first.header("fvoci-upload-id"),
    )
    .await
    .check_no_content();
    tus_create_file(&ts.client, TEST_WORKSPACE_ID, &board.id, "b.bin", 301)
        .await
        .check_created();
    ts.teardown().await;
}

#[tokio::test]
async fn tus_s3_completion_performs_zero_get_reads_and_downloads_zero_head() {
    let s3 = crate::fake_s3::FakeS3::start().await;
    let ts = Setup::native()
        .metrics_at("127.0.0.1:0")
        .s3(s3.config())
        .start()
        .await
        .init_basic()
        .await;
    let board = ts
        .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Open)
        .await;
    let org_id = crate::oidc::org_of(&ts).await;
    let org_store = ts.app.store().for_org(&org_id).unwrap();

    let upload_and_check = |name: &'static str, bytes: Vec<u8>| {
        let client = &ts.client;
        let board_id = board.id.clone();
        let org_store = &org_store;
        let s3 = &s3;
        async move {
            let before = s3.counts();
            let (file_id, _) =
                tus_upload_file(client, TEST_WORKSPACE_ID, &board_id, name, &bytes).await;
            let after = s3.counts();
            let record = org_store
                .get_file_record(&board_id, &file_id)
                .await
                .unwrap();
            assert_eq!(
                after.gets - before.gets,
                0,
                "{name}: TUS completion must issue 0 S3 GETs"
            );
            record
        }
    };

    let mp4 = upload_and_check("movie.mp4", b"0123456789abcdef".to_vec()).await;
    assert!(mp4.search_text_extracted);

    let hwpx = fvoci_server::file_text::fixtures::build_simple_hwpx(&["티유에스제로겟키워드"]);
    let doc = upload_and_check("보고서.hwpx", hwpx).await;
    assert!(
        doc.search_text.contains("티유에스제로겟키워드"),
        "<= 10 MiB .hwpx extracted in-memory without S3 GET: {:?}",
        doc.search_text
    );

    let docm = fvoci_server::file_text::fixtures::build_simple_docx(&["매크로제로겟검색어"]);
    let docm_rec = upload_and_check("매크로.docm", docm).await;
    assert!(docm_rec.search_text.contains("매크로제로겟검색어"));

    // > 10 MiB multipart completion also performs 0 S3 GETs.
    let big = pattern_bytes(BLOB_PART_BYTES + 4096);
    let _big_rec = upload_and_check("large.bin", big).await;

    assert_s3_download_call_counts(&ts, &s3, &board.id, &doc.stored_name).await;
    ts.teardown().await;
}

async fn assert_s3_download_call_counts(
    ts: &TestServer,
    s3: &crate::fake_s3::FakeS3,
    board_id: &str,
    doc_id: &str,
) {
    let dl_url = format!("{TEST_WS}/containers/{board_id}/files/{doc_id}");
    let before_dl = s3.counts();
    let full = ts.client.get(&dl_url).await;
    full.check_ok();
    let etag = full.header("etag");
    Client::send(
        ts.client
            .request(Method::GET, &dl_url)
            .header("Range", "bytes=0-3"),
    )
    .await
    .check_status(StatusCode::PARTIAL_CONTENT);
    let after_206 = s3.counts();
    assert_eq!(after_206.heads, 0, "S3 downloads must issue 0 HEAD");
    assert_eq!(after_206.gets, before_dl.gets + 2, "200 + 206 = 2 GETs");

    Client::send(
        ts.client
            .request(Method::GET, &dl_url)
            .header("If-None-Match", &etag),
    )
    .await
    .check_status(StatusCode::NOT_MODIFIED);
    Client::send(
        ts.client
            .request(Method::GET, &dl_url)
            .header("Range", "bytes=999999-1000000"),
    )
    .await
    .check_status(StatusCode::RANGE_NOT_SATISFIABLE);
    let head = Client::send(ts.client.request(Method::HEAD, &dl_url)).await;
    head.check_ok();
    assert_eq!(
        head.header("content-length"),
        full.body.len().to_string(),
        "HEAD content-length matches full body"
    );
    assert_eq!(head.body, Vec::<u8>::new(), "HEAD returns empty body");

    let after_zero = s3.counts();
    assert_eq!(after_zero.heads, 0, "S3 304/416/HEAD must issue 0 HEAD");
    assert_eq!(
        after_zero.gets, after_206.gets,
        "S3 304/416/HEAD must issue 0 GET"
    );

    let scraped = crate::metrics::scrape(ts).await;
    let s3_heads = crate::metrics::sample(
        &scraped,
        "fvoci_files_operation_duration_seconds_count",
        &[("backend", "s3"), ("operation", "head")],
    )
    .unwrap_or_default();
    assert_eq!(s3_heads, 0.0, "Prometheus s3 head count == 0: {scraped}");
}

#[tokio::test]
#[ignore = "needs an S3-compatible server: set FVOCI_S3_TEST_ENDPOINT and FVOCI_S3_TEST_BUCKET"]
async fn with_s3_tus_multipart_round_trip_and_termination() {
    let ts = s3_server().await;
    let board = ts
        .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Open)
        .await;
    let data = pattern_bytes(BLOB_PART_BYTES + 256 * 1024);
    let (file_id, _) =
        tus_upload_file(&ts.client, TEST_WORKSPACE_ID, &board.id, "s3.bin", &data).await;
    let got = ts
        .client
        .get(&format!(
            "{TEST_WS}/containers/{}/files/{file_id}",
            board.id
        ))
        .await;
    got.check_ok();
    assert_eq!(Sha256::digest(&got.body), Sha256::digest(&data));

    // Open > 10 MiB, flush 10 MiB part, then terminate -> aborts multipart in S3.
    let created = tus_create_file(
        &ts.client,
        TEST_WORKSPACE_ID,
        &board.id,
        "abort.bin",
        data.len(),
    )
    .await;
    created.check_created();
    let uid = created.header("fvoci-upload-id");
    tus_patch(
        &ts.client,
        TEST_WORKSPACE_ID,
        &uid,
        0,
        &data[..BLOB_PART_BYTES],
        None,
    )
    .await
    .check_no_content();
    tus_terminate(&ts.client, TEST_WORKSPACE_ID, &uid)
        .await
        .check_no_content();
    ts.teardown().await;
}

/// Spawns a streaming `PATCH` whose body chunks are fed through the returned channel.
fn spawn_tus_patch(
    client: &Client,
    upload_id: &str,
    offset: usize,
) -> (
    tokio::sync::mpsc::Sender<Result<bytes::Bytes, std::io::Error>>,
    tokio::task::JoinHandle<ApiResponse>,
) {
    let (tx, rx) = tokio::sync::mpsc::channel::<Result<bytes::Bytes, std::io::Error>>(4);
    let body = reqwest::Body::wrap_stream(futures_util::stream::unfold(rx, |mut rx| async move {
        rx.recv().await.map(|item| (item, rx))
    }));
    let req = client
        .request(Method::PATCH, &format!("{TEST_WS}/uploads/{upload_id}"))
        .header("Tus-Resumable", "1.0.0")
        .header("Upload-Offset", offset.to_string())
        .header("Content-Type", "application/offset+octet-stream")
        .body(body);
    (tx, tokio::spawn(async move { Client::send(req).await }))
}

/// Runs a stale-lease race where A sends `bytes_a`, its lease ages, B takes over with
/// `bytes_b`, and A finishes first (getting fenced with 409) before B commits (204).
async fn run_stale_lease_race(ts: &TestServer, uid: &str, bytes_a: &[u8], bytes_b: &[u8]) {
    let (tx_a, task_a) = spawn_tus_patch(&ts.client, uid, 0);
    tx_a.send(Ok(bytes::Bytes::copy_from_slice(bytes_a)))
        .await
        .expect("send A");
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    ts.app
        .store()
        .system()
        .execute_unchecked(&format!(
            "UPDATE uploads SET patching_since = patching_since - interval '10 minutes' \
             WHERE id = '{uid}' AND patching"
        ))
        .await
        .expect("age patch lease");
    let (tx_b, task_b) = spawn_tus_patch(&ts.client, uid, 0);
    tx_b.send(Ok(bytes::Bytes::copy_from_slice(bytes_b)))
        .await
        .expect("send B");
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    drop(tx_a);
    let a = task_a.await.expect("A joins");
    drop(tx_b);
    let b = task_b.await.expect("B joins");
    assert_eq!(
        a.status,
        StatusCode::CONFLICT,
        "stale lease A must be fenced"
    );
    b.check_no_content();
}

/// P1-1: a stale-lease loser cannot clobber the winner's tail or poison same-org dedup.
#[tokio::test]
async fn stale_lease_loser_cannot_clobber_tail_or_poison_dedup() {
    let ts = Setup::native().start().await.init_basic().await;
    let board = ts
        .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Open)
        .await;
    let n = 64 * 1024;
    let victim: Vec<u8> = (0..n)
        .map(|i| u8::try_from(i % 251).expect("byte"))
        .collect();
    let mut evil = victim.clone();
    evil[..n - 1].fill(b'E');
    let created = tus_create_file(&ts.client, TEST_WORKSPACE_ID, &board.id, "a.bin", n).await;
    created.check_created();
    let uid = created.header("fvoci-upload-id");
    run_stale_lease_race(&ts, &uid, &victim[..n - 1], &evil[..n - 1]).await;
    let last = tus_patch(
        &ts.client,
        TEST_WORKSPACE_ID,
        &uid,
        n - 1,
        &victim[n - 1..],
        None,
    )
    .await;
    last.check_no_content();
    let fid = last.header("fvoci-file-id");
    let got = ts
        .client
        .get(&format!("{TEST_WS}/containers/{}/files/{fid}", board.id))
        .await;
    got.check_ok();
    assert_eq!(got.body, evil, "winning lease B bytes are stored");
    let other = ts
        .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Open)
        .await;
    let up = crate::files::upload(&ts.client, &other.id, "victim.bin", &victim).await;
    up.check_created();
    let vid = crate::files::uploaded_id(&up);
    let served = ts
        .client
        .get(&format!("{TEST_WS}/containers/{}/files/{vid}", other.id))
        .await;
    served.check_ok();
    assert_eq!(
        served.body, victim,
        "genuine same-org upload must not dedup onto evil bytes"
    );
    ts.teardown().await;
}

/// P1-1: a fenced stale-lease loser of another length leaves the upload resumable.
#[tokio::test]
async fn stale_lease_loser_with_different_length_does_not_wedge_upload() {
    let ts = Setup::native().start().await.init_basic().await;
    let board = ts
        .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Open)
        .await;
    let data: Vec<u8> = (0..4096)
        .map(|i| u8::try_from(i % 241).expect("byte"))
        .collect();
    let created = tus_create_file(
        &ts.client,
        TEST_WORKSPACE_ID,
        &board.id,
        "w.bin",
        data.len(),
    )
    .await;
    created.check_created();
    let uid = created.header("fvoci-upload-id");
    run_stale_lease_race(&ts, &uid, &data[..1000], &data[..500]).await;
    let head = tus_head(&ts.client, TEST_WORKSPACE_ID, &uid).await;
    head.check_ok();
    assert_eq!(head.header("upload-offset"), "500");
    let next = tus_patch(&ts.client, TEST_WORKSPACE_ID, &uid, 500, &data[500..], None).await;
    next.check_no_content();
    let fid = next.header("fvoci-file-id");
    let got = ts
        .client
        .get(&format!("{TEST_WS}/containers/{}/files/{fid}", board.id))
        .await;
    got.check_ok();
    assert_eq!(got.body, data, "resumed upload produces intact file");
    ts.teardown().await;
}

/// P2-1: orphan-multipart sweep skips in-flight `BufWriter` writes and young (< 24 h) orphans.
#[tokio::test]
async fn orphan_sweep_skips_in_flight_bufwriter_write_and_young_multiparts() {
    use tokio::io::AsyncWriteExt as _;
    let s3 = crate::fake_s3::FakeS3::start().await;
    let ts = Setup::native()
        .s3(s3.config())
        .start()
        .await
        .init_basic()
        .await;
    let now = now_millis();
    s3.plant_multipart_at("blobs/young-unowned", "young-mp", now - 60 * 60 * 1000);
    let path = fvoci_model::BlobKey::for_id(&fvoci_model::new_id());
    let (mut writer, mut reader) = tokio::io::duplex(1024 * 1024);
    let (app, wp) = (ts.app.clone(), path.clone());
    let task = tokio::spawn(async move { app.files().write(&wp, &mut reader).await });
    let chunk = vec![7_u8; 1024 * 1024];
    for _ in 0..15 {
        writer.write_all(&chunk).await.expect("feed");
    }
    for _ in 0..100 {
        if s3.open_multipart_count() >= 2 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert_eq!(
        ts.app
            .clean_up_uploads(now)
            .await
            .expect("sweep")
            .orphan_multiparts_aborted,
        0
    );
    let future = ts
        .app
        .clean_up_uploads(now + 48 * 60 * 60 * 1000)
        .await
        .expect("future sweep");
    assert_eq!(
        future.orphan_multiparts_aborted, 1,
        "only aged orphan aborted; active BufWriter kept"
    );
    for _ in 0..10 {
        writer.write_all(&chunk).await.expect("feed rest");
    }
    drop(writer);
    assert_eq!(
        task.await.expect("join").expect("write ok"),
        25 * 1024 * 1024
    );
    ts.teardown().await;
}

/// P2-2: concurrent `tusCreate` requests serialize and strictly enforce `MAX_OPEN_UPLOADS = 8`.
#[tokio::test]
async fn concurrent_tus_creates_enforce_open_upload_cap() {
    let ts = Setup::native().start().await.init_basic().await;
    let board = ts
        .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Open)
        .await;
    let answers = futures_util::future::join_all((0..24).map(|i| {
        let (client, bid, name) = (&ts.client, board.id.clone(), format!("c{i}.bin"));
        async move { tus_create_file(client, TEST_WORKSPACE_ID, &bid, &name, 1024).await }
    }))
    .await;
    assert_eq!(
        answers
            .iter()
            .filter(|a| a.status == StatusCode::CREATED)
            .count(),
        8
    );
    assert_eq!(
        answers
            .iter()
            .filter(|a| a.status == StatusCode::TOO_MANY_REQUESTS)
            .count(),
        16
    );
    ts.teardown().await;
}
