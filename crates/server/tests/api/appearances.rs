//! API integration tests for page & container appearances: icon/gradient CRUD, raster
//! magic-byte verification (rejecting SVG/HTML), `<= 5 MiB` upload cap, `ETag`/`304`,
//! `nosniff` + sandbox CSP headers, viewer/editor permissions, and cover blob `ref_count`
//! & S3 object cleanup across replace, delete, and container trash purge.

use fvoci_model::appearance::{CoverKind, CoverMime, CoverPreset, PageAppearance};
use fvoci_model::{ContainerKind, ContainerRole, ContainerVisibility, UserWorkspace};
use reqwest::StatusCode;
use reqwest::multipart::{Form, Part};
use serde_json::json;

use crate::common::{Setup, TEST_WORKSPACE_ID, TEST_WS};

const TINY_PNG: &[u8] = &[
    0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, b'I', b'H', b'D', b'R',
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4,
    0x89, 0x00, 0x00, 0x00, 0x0a, b'I', b'D', b'A', b'T', 0x78, 0x9c, 0x63, 0x00, 0x01, 0x00, 0x00,
    0x05, 0x00, 0x01, 0x0d, 0x0a, 0x2d, 0xb4, 0x00, 0x00, 0x00, 0x00, b'I', b'E', b'N', b'D', 0xae,
    0x42, 0x60, 0x82,
];

const TINY_GIF: &[u8] = b"GIF89a\x01\x00\x01\x00\x80\x00\x00\x00\x00\x00\xff\xff\xff!\xf9\x04\x01\x00\x00\x00\x00,\x00\x00\x00\x00\x01\x00\x01\x00\x00\x02\x02D\x01\x00;";

#[tokio::test]
async fn appearance_rejects_svg_and_oversized_covers_with_zero_quota_leak() {
    let ts = Setup::native().start().await.init_basic().await;
    let board = ts
        .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Open)
        .await;
    let base = format!("{TEST_WS}/appearances/container/{}", board.id);
    let empty: PageAppearance = ts.client.get(&base).await.ok_json();
    assert_eq!(empty.cover_kind, CoverKind::None);
    assert_eq!(empty.icon, None);
    assert_eq!(empty.cover_position, 50);

    // SVG disguised as image/png is rejected via magic-byte sniffing.
    crate::common::Client::send(
        ts.client
            .request(reqwest::Method::PUT, &format!("{base}/cover"))
            .multipart(
                Form::new().part(
                    "file",
                    Part::bytes(b"<svg xmlns=\"http://www.w3.org/2000/svg\"></svg>".to_vec())
                        .file_name("cover.png")
                        .mime_str("image/png")
                        .expect("mime"),
                ),
            ),
    )
    .await
    .check_status(StatusCode::BAD_REQUEST);

    // Cover > 5 MiB is rejected with 413 Payload Too Large and leaves 0 storage bytes used.
    let mut over_5m = TINY_PNG.to_vec();
    over_5m.resize(5 * 1024 * 1024 + 128, 0);
    crate::common::Client::send(
        ts.client
            .request(reqwest::Method::PUT, &format!("{base}/cover"))
            .multipart(Form::new().part("file", Part::bytes(over_5m).file_name("huge.png"))),
    )
    .await
    .check_status(StatusCode::PAYLOAD_TOO_LARGE);

    let ws_list: Vec<UserWorkspace> = ts.client.get("/users/me/workspaces").await.ok_json();
    let org_id = ws_list
        .iter()
        .find(|w| w.id == TEST_WORKSPACE_ID)
        .expect("test workspace")
        .org_id
        .clone();
    let org_store = ts.app.store().for_org(&org_id).expect("org store");
    assert_eq!(
        org_store
            .org_storage_counters()
            .await
            .expect("quota")
            .used_bytes,
        0
    );

    ts.teardown().await;
}

/// Sends `chunks` to `base`'s cover as a form of boundary `cut`, chunked: with no
/// `Content-Length`, the declared-length check has nothing to refuse, and only the route's
/// limit on the body as a whole can stop it.
async fn put_unsized_cover(
    ts: &crate::common::TestServer,
    base: &str,
    chunks: impl Iterator<Item = bytes::Bytes> + Send + 'static,
) -> crate::common::ApiResponse {
    crate::common::Client::send(
        ts.client
            .request(reqwest::Method::PUT, &format!("{base}/cover"))
            .header("Content-Type", "multipart/form-data; boundary=cut")
            .body(reqwest::Body::wrap_stream(futures_util::stream::iter(
                chunks.map(Ok::<_, std::io::Error>),
            ))),
    )
    .await
}

/// 82 chunks of 64 KiB: 5 MiB and 128 KiB, past the image's limit and the form's allowance.
const FILLER_CHUNKS: usize = 82;

#[tokio::test]
async fn a_cover_form_of_no_declared_length_is_cut_off_at_the_cover_limit() {
    // A part that is not the file is read past on the way to it: the body as a whole is
    // what the limit holds, so filler before a small, valid image is refused, not read.
    let ts = Setup::native().start().await.init_basic().await;
    let board = ts
        .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Open)
        .await;
    let base = format!("{TEST_WS}/appearances/container/{}", board.id);
    let filler_head = "--cut\r\nContent-Disposition: form-data; name=\"filler\"\r\n\r\n";
    let file_head = "\r\n--cut\r\nContent-Disposition: form-data; name=\"file\"; \
                     filename=\"cover.png\"\r\nContent-Type: image/png\r\n\r\n";
    let chunks = std::iter::once(bytes::Bytes::from(filler_head))
        .chain(std::iter::repeat_n(
            bytes::Bytes::from(vec![b'a'; 64 * 1024]),
            FILLER_CHUNKS,
        ))
        .chain([
            bytes::Bytes::from(file_head),
            bytes::Bytes::from_static(TINY_PNG),
            bytes::Bytes::from("\r\n--cut--\r\n"),
        ]);
    let response = put_unsized_cover(&ts, &base, chunks).await;
    assert_eq!(
        response.status,
        StatusCode::PAYLOAD_TOO_LARGE,
        "{}",
        response.text()
    );
    let shown: PageAppearance = ts.client.get(&base).await.ok_json();
    assert_eq!(shown.cover_kind, CoverKind::None);

    ts.teardown().await;
}

#[tokio::test]
async fn a_cover_form_whose_part_header_never_ends_is_refused_at_16_kib() {
    // The parser buffers a part's headers until they end: one that never does is refused
    // by the bound ahead of the parser (`api::bounded_form`) once it passes 16 KiB, long
    // before the cover's limit, and the rest of the body is not kept.
    let ts = Setup::native().start().await.init_basic().await;
    let board = ts
        .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Open)
        .await;
    let base = format!("{TEST_WS}/appearances/container/{}", board.id);
    let head = "--cut\r\nContent-Disposition: form-data; name=\"note\"\r\nX: ";
    let chunks = std::iter::once(bytes::Bytes::from(head)).chain(std::iter::repeat_n(
        bytes::Bytes::from(vec![b'a'; 64 * 1024]),
        FILLER_CHUNKS,
    ));
    let response = put_unsized_cover(&ts, &base, chunks).await;
    assert_eq!(
        response.status,
        StatusCode::BAD_REQUEST,
        "{}",
        response.text()
    );
    let shown: PageAppearance = ts.client.get(&base).await.ok_json();
    assert_eq!(shown.cover_kind, CoverKind::None);

    ts.teardown().await;
}

#[tokio::test]
async fn appearance_cover_upload_headers_etag_replace_and_trash_purge() {
    let ts = Setup::native().start().await.init_basic().await;
    let wiki = ts
        .client
        .post(
            &format!("{TEST_WS}/wikis"),
            &json!({"title": "Handbook", "visibility": "open"}),
        )
        .await
        .created_json::<fvoci_model::Container>();
    assert_eq!(wiki.kind, ContainerKind::Wiki);
    let page = ts
        .client
        .post(
            &format!("{TEST_WS}/wikis/{}/pages", wiki.id),
            &json!({"title": "Getting Started"}),
        )
        .await
        .created_json::<fvoci_model::Page>();
    let base = format!("{TEST_WS}/appearances/block/{}", page.id);
    let grad: PageAppearance = ts
        .client
        .put(
            &base,
            &json!({"icon": "🧭", "coverPreset": "indigo", "coverPosition": 28}),
        )
        .await
        .ok_json();
    assert_eq!(grad.icon.as_deref(), Some("🧭"));
    assert_eq!(grad.cover_kind, CoverKind::Gradient);
    assert_eq!(grad.cover_preset, Some(CoverPreset::Indigo));
    assert_eq!(grad.cover_position, 28);

    let ws_list: Vec<UserWorkspace> = ts.client.get("/users/me/workspaces").await.ok_json();
    let org_id = ws_list
        .iter()
        .find(|w| w.id == TEST_WORKSPACE_ID)
        .expect("test workspace")
        .org_id
        .clone();
    let org_store = ts.app.store().for_org(&org_id).expect("org store");

    let uploaded = upload_cover(&ts, &base, TINY_PNG, "cover.png").await;
    assert_eq!(uploaded.icon.as_deref(), Some("🧭"));
    assert_eq!(uploaded.cover_kind, CoverKind::Blob);
    assert_eq!(uploaded.cover_mime, Some(CoverMime::Png));
    assert_eq!(uploaded.cover_position, 28);
    assert_eq!(
        org_store
            .org_storage_counters()
            .await
            .expect("quota")
            .used_bytes,
        i64::try_from(TINY_PNG.len()).expect("len")
    );

    verify_served_cover_headers_and_etag(&ts, &base).await;

    let replaced = upload_cover(&ts, &base, TINY_GIF, "cover.gif").await;
    assert_eq!(replaced.cover_mime, Some(CoverMime::Gif));
    assert_eq!(
        org_store
            .org_storage_counters()
            .await
            .expect("quota")
            .used_bytes,
        i64::try_from(TINY_GIF.len()).expect("len")
    );

    purge_wiki_and_assert_zero_bytes(&ts, &org_store, &wiki.id).await;
    ts.teardown().await;
}

async fn upload_cover(
    ts: &crate::common::TestServer,
    base: &str,
    bytes: &[u8],
    name: &str,
) -> PageAppearance {
    crate::common::Client::send(
        ts.client
            .request(reqwest::Method::PUT, &format!("{base}/cover"))
            .multipart(Form::new().part(
                "file",
                Part::bytes(bytes.to_vec()).file_name(name.to_owned()),
            )),
    )
    .await
    .ok_json()
}

async fn purge_wiki_and_assert_zero_bytes(
    ts: &crate::common::TestServer,
    org_store: &fvoci_store::Store,
    wiki_id: &str,
) {
    ts.client
        .delete(&format!("{TEST_WS}/containers/{wiki_id}"))
        .await
        .check_no_content();
    let future_ms = i64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_millis(),
    )
    .expect("ms")
        + 60_000;
    ts.app
        .store()
        .system()
        .purge_trash_due(future_ms, 0)
        .await
        .expect("purge");
    assert_eq!(
        org_store
            .org_storage_counters()
            .await
            .expect("quota")
            .used_bytes,
        0,
        "purged wiki must release all cover storage bytes"
    );
}

async fn verify_served_cover_headers_and_etag(ts: &crate::common::TestServer, base: &str) {
    let served = ts.client.get(&format!("{base}/cover")).await;
    served.check_ok();
    assert_eq!(served.body, TINY_PNG, "served PNG cover bytes");
    assert_eq!(
        served
            .headers
            .get("content-type")
            .and_then(|v| v.to_str().ok()),
        Some("image/png"),
        "served Content-Type"
    );
    assert_eq!(
        served
            .headers
            .get("x-content-type-options")
            .and_then(|v| v.to_str().ok()),
        Some("nosniff"),
        "served nosniff header"
    );
    assert!(
        served
            .headers
            .get("content-security-policy")
            .and_then(|v| v.to_str().ok())
            .is_some_and(|csp| csp.contains("sandbox")),
        "missing sandbox CSP"
    );
    let etag = served
        .headers
        .get("etag")
        .and_then(|v| v.to_str().ok())
        .expect("etag")
        .to_owned();
    crate::common::Client::send(
        ts.client
            .request(reqwest::Method::GET, &format!("{base}/cover"))
            .header("if-none-match", &etag),
    )
    .await
    .check_status(StatusCode::NOT_MODIFIED);
}

#[tokio::test]
async fn appearance_viewer_can_read_but_cannot_mutate() {
    let ts = Setup::native().start().await.init_basic().await;
    let ws_list: Vec<UserWorkspace> = ts.client.get("/users/me/workspaces").await.ok_json();
    let org_id = ws_list
        .iter()
        .find(|w| w.id == TEST_WORKSPACE_ID)
        .expect("test workspace")
        .org_id
        .clone();
    let org_store = ts.app.store().for_org(&org_id).expect("org store");

    let viewer = ts.add_user("viewer-only").await;
    let viewer_id = viewer.me().await.id;
    let private_board = ts
        .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Private)
        .await;
    org_store
        .save_member(&fvoci_model::ContainerMember::new(
            &private_board.id,
            &viewer_id,
            ContainerRole::Viewer,
        ))
        .await
        .expect("viewer role");
    let board_app_url = format!("{TEST_WS}/appearances/container/{}", private_board.id);
    ts.client
        .put(
            &board_app_url,
            &json!({"icon": "📊", "coverPreset": "ocean"}),
        )
        .await
        .check_ok();

    let seen: PageAppearance = viewer.get(&board_app_url).await.ok_json();
    assert_eq!(seen.icon.as_deref(), Some("📊"));
    assert_eq!(seen.cover_preset, Some(CoverPreset::Ocean));
    viewer
        .put(&board_app_url, &json!({"icon": "🔒"}))
        .await
        .check_status(StatusCode::FORBIDDEN);
    viewer
        .delete(&board_app_url)
        .await
        .check_status(StatusCode::FORBIDDEN);

    ts.teardown().await;
}
