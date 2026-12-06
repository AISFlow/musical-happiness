//! Integration tests for self-hosted same-origin vector basemap serving (`/api/geo/*`),
//! runtime `FVOCI_MAP_BASE_PATH` routing, bounded `<= 4 MiB` HTTP `Range` (`206`),
//! `416` refusal of unbounded/oversized ranges, `ETag`/`304`/`HEAD`, `org_wall` +
//! Board/Trip share-token authorization (never Diary), and `O(1)` isolated S3/R2 storage.

use std::path::PathBuf;

use fvoci_model::{Container, PublicLink, new_id};
use fvoci_server::app::Unrecorded;
use fvoci_server::auth::now_millis;
use reqwest::header::{IF_MATCH, IF_NONE_MATCH, RANGE};
use reqwest::{Method, StatusCode};
use serde_json::{Value, json};

use crate::common::{Client, ROOT_WS, Setup};
use crate::fake_s3::FakeS3;
use crate::oidc::org_of;

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
            .join("geo-tiles-tests")
            .join(new_id());
        std::fs::create_dir_all(&dir).expect("create temp basemap dir");
        Self(dir)
    }

    fn path(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn fixture_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/geo-basemap")
}

fn with_local_fixture(config: &mut fvoci_server::config::Configuration) {
    "local".clone_into(&mut config.map_tiles.map_tiles_storage);
    config.map_tiles.map_tiles_path = fixture_dir().to_string_lossy().into_owned();
}

/// `map_base_path` surfaces dynamically through `/api/v1/client-config` and `/api/v1/ping`
/// with zero build-time domain baking.
#[tokio::test]
async fn map_base_path_surfaces_in_client_config_and_ping() {
    let th_local = Setup::local_mode()
        .configure(with_local_fixture)
        .start()
        .await;

    let cc: Value = th_local.anonymous().get("/client-config").await.ok_json();
    assert_eq!(cc["mapBasePath"], json!("/api/geo"));
    assert_eq!(cc["mapBasemapAvailable"], json!(true));

    let ping: Value = Client::send(th_local.client.raw_request(Method::GET, "/api/v1/ping"))
        .await
        .ok_json();
    assert_eq!(ping["mapBasePath"], json!("/api/geo"));
    th_local.teardown().await;

    // Edge-served Cloudflare R2 mode (`/tiles`, `map_tiles_storage = "none"`):
    // reports `/tiles` + `mapBasemapAvailable: true` while `/api/geo/*` returns 404.
    let th_edge = Setup::local_mode()
        .configure(|config| {
            "/tiles".clone_into(&mut config.map_tiles.map_base_path);
            "none".clone_into(&mut config.map_tiles.map_tiles_storage);
        })
        .start()
        .await;

    let cc_edge: Value = th_edge.anonymous().get("/client-config").await.ok_json();
    assert_eq!(cc_edge["mapBasePath"], json!("/tiles"));
    assert_eq!(cc_edge["mapBasemapAvailable"], json!(true));
    let ping_edge: Value = Client::send(th_edge.client.raw_request(Method::GET, "/api/v1/ping"))
        .await
        .ok_json();
    assert_eq!(ping_edge["mapBasePath"], json!("/tiles"));
    th_edge.teardown().await;
}

async fn pmtiles_get(client: &Client, range: Option<&str>) -> crate::common::ApiResponse {
    let mut req = client
        .raw_request(Method::GET, "/api/geo/planet.pmtiles")
        .bearer_auth(&client.token);
    if let Some(value) = range {
        req = req.header(RANGE, value);
    }
    Client::send(req).await
}

/// `/api/geo/planet.pmtiles` serves bounded `<= 4 MiB` byte ranges (`206`), `ETag`/`304`,
/// `If-Match`/`412`, `HEAD`, and refuses missing, open-ended, out-of-bounds, and `> 4 MiB` ranges.
#[tokio::test]
async fn pmtiles_bounded_range_headers_etag_and_416_caps() {
    let fixture = fixture_dir();
    let expected = std::fs::read(fixture.join("planet.pmtiles")).expect("fixture planet.pmtiles");
    assert!(expected.len() < 50 * 1024, "fixture stays under 50 KB");
    assert!(expected.starts_with(b"PMTiles\x03"), "PMTiles v3 magic");

    let th = Setup::local_mode()
        .configure(with_local_fixture)
        .start()
        .await
        .init_basic()
        .await;

    // Initial PMTiles 16 KiB header fetch clamps cleanly to the small fixture length.
    let partial = pmtiles_get(&th.client, Some("bytes=0-16383")).await;
    assert_eq!(partial.status, StatusCode::PARTIAL_CONTENT);
    assert_eq!(partial.header("accept-ranges"), "bytes");
    assert_eq!(partial.header("x-content-type-options"), "nosniff");
    assert_eq!(partial.header("cache-control"), "private, max-age=3600");
    assert_eq!(
        partial.header("content-range"),
        format!("bytes 0-{}/{}", expected.len() - 1, expected.len())
    );
    let etag = partial.header("etag").clone();
    assert!(
        etag.starts_with('"') && etag.ends_with('"'),
        "strong ETag: {etag}"
    );
    assert_eq!(partial.body, expected);

    // Sub-range check (exact PMTiles 127-byte header).
    let sub = pmtiles_get(&th.client, Some("bytes=0-126")).await;
    assert_eq!(sub.status, StatusCode::PARTIAL_CONTENT);
    assert_eq!(sub.body, &expected[..127]);
    assert_eq!(
        sub.header("content-range"),
        format!("bytes 0-126/{}", expected.len())
    );

    // If-None-Match -> 304 Not Modified with empty body.
    let not_mod = Client::send(
        th.client
            .raw_request(Method::GET, "/api/geo/planet.pmtiles")
            .bearer_auth(&th.client.token)
            .header(RANGE, "bytes=0-126")
            .header(IF_NONE_MATCH, &etag),
    )
    .await;
    assert_eq!(not_mod.status, StatusCode::NOT_MODIFIED);
    assert_eq!(not_mod.body, b"");

    // If-Match mismatch -> 412 Precondition Failed.
    let mismatch = Client::send(
        th.client
            .raw_request(Method::GET, "/api/geo/planet.pmtiles")
            .bearer_auth(&th.client.token)
            .header(RANGE, "bytes=0-126")
            .header(IF_MATCH, "\"stale-etag\""),
    )
    .await;
    assert_eq!(mismatch.status, StatusCode::PRECONDITION_FAILED);

    // HEAD returns total Content-Length and empty body without requiring Range.
    let head = Client::send(
        th.client
            .raw_request(Method::HEAD, "/api/geo/planet.pmtiles")
            .bearer_auth(&th.client.token),
    )
    .await;
    assert_eq!(head.status, StatusCode::OK);
    assert_eq!(head.header("content-length"), expected.len().to_string());
    assert_eq!(head.body, b"");

    // Missing Range, open-ended, suffix, multi-range, out-of-bounds, and > 4 MiB all return 416.
    let expected_cr = format!("bytes */{}", expected.len());
    let no_range = pmtiles_get(&th.client, None).await;
    assert_eq!(no_range.status, StatusCode::RANGE_NOT_SATISFIABLE);
    assert_eq!(no_range.header("accept-ranges"), "bytes");
    assert_eq!(no_range.header("content-range"), expected_cr);

    for bad_range in [
        "bytes=0-",
        "bytes=-16",
        "bytes=0-10, 20-30",
        "bytes=99999-100010",
        "bytes=0-4194304",
    ] {
        let resp = pmtiles_get(&th.client, Some(bad_range)).await;
        assert_eq!(
            resp.status,
            StatusCode::RANGE_NOT_SATISFIABLE,
            "range {bad_range} must be refused"
        );
        assert_eq!(resp.header("accept-ranges"), "bytes");
        assert_eq!(resp.header("content-range"), expected_cr);
    }

    th.teardown().await;
}

/// Exact 4 MiB range cap on a 5 MiB archive: `4 MiB` returns `206`, `4 MiB + 1` returns `416`.
#[tokio::test]
async fn pmtiles_enforces_exact_4_mib_range_cap_on_large_archive() {
    let temp = TempDir::new();
    let temp_path = temp.path().to_string_lossy().into_owned();
    let big_size = 5 * 1024 * 1024;
    let mut big = vec![0x5Au8; big_size];
    big[..8].copy_from_slice(b"PMTiles\x03");
    std::fs::write(temp.path().join("planet.pmtiles"), &big).expect("write 5 MiB fixture");

    let th_big = Setup::local_mode()
        .configure(move |config| {
            "local".clone_into(&mut config.map_tiles.map_tiles_storage);
            config.map_tiles.map_tiles_path = temp_path;
        })
        .start()
        .await
        .init_basic()
        .await;

    let max_ok = Client::send(
        th_big
            .client
            .raw_request(Method::GET, "/api/geo/planet.pmtiles")
            .bearer_auth(&th_big.client.token)
            .header(RANGE, "bytes=0-4194303"),
    )
    .await;
    assert_eq!(max_ok.status, StatusCode::PARTIAL_CONTENT);
    assert_eq!(max_ok.body.len(), 4 * 1024 * 1024);

    let over = Client::send(
        th_big
            .client
            .raw_request(Method::GET, "/api/geo/planet.pmtiles")
            .bearer_auth(&th_big.client.token)
            .header(RANGE, "bytes=0-4194304"),
    )
    .await;
    assert_eq!(over.status, StatusCode::RANGE_NOT_SATISFIABLE);
    assert_eq!(over.header("accept-ranges"), "bytes");
    assert_eq!(over.header("content-range"), format!("bytes */{big_size}"));
    th_big.teardown().await;
}

/// PBF glyphs and light/dark sprites stream same-origin and reject invalid/traversal paths.
#[tokio::test]
async fn glyphs_and_sprites_stream_same_origin_and_reject_traversal() {
    let th = Setup::local_mode()
        .configure(with_local_fixture)
        .start()
        .await
        .init_basic()
        .await;

    let glyph = Client::send(
        th.client
            .raw_request(
                Method::GET,
                "/api/geo/fonts/Noto%20Sans%20Regular/0-255.pbf",
            )
            .bearer_auth(&th.client.token),
    )
    .await;
    assert_eq!(glyph.status, StatusCode::OK);
    assert_eq!(glyph.header("content-type"), "application/x-protobuf");
    assert_eq!(glyph.header("x-content-type-options"), "nosniff");
    assert_ne!(glyph.body, b"");

    let sprite_json = Client::send(
        th.client
            .raw_request(Method::GET, "/api/geo/sprites/light.json")
            .bearer_auth(&th.client.token),
    )
    .await;
    assert_eq!(sprite_json.status, StatusCode::OK);
    assert!(
        sprite_json
            .header("content-type")
            .starts_with("application/json")
    );

    let sprite_png = Client::send(
        th.client
            .raw_request(Method::GET, "/api/geo/sprites/dark@2x.png")
            .bearer_auth(&th.client.token),
    )
    .await;
    assert_eq!(sprite_png.status, StatusCode::OK);
    assert_eq!(sprite_png.header("content-type"), "image/png");

    for bad_path in [
        "/api/geo/fonts/..%2Fetc/0-255.pbf",
        "/api/geo/fonts/Noto%20Sans%20Regular/255-0.pbf",
        "/api/geo/sprites/..%2Flight.json",
        "/api/geo/sprites/light.svg",
    ] {
        let resp = Client::send(
            th.client
                .raw_request(Method::GET, bad_path)
                .bearer_auth(&th.client.token),
        )
        .await;
        assert_eq!(
            resp.status,
            StatusCode::NOT_FOUND,
            "path {bad_path} must 404"
        );
    }

    th.teardown().await;
}

/// Access policy honors `org_wall` session, Board/Trip public share links (never Diary),
/// and optional `map_tiles_public = true` edge-cacheable mode.
#[tokio::test]
async fn access_policy_enforces_org_wall_share_tokens_and_public_flag() {
    let th = Setup::local_mode()
        .configure(with_local_fixture)
        .start()
        .await
        .init_basic()
        .await;

    // Anonymous is rejected when `map_tiles_public = false`.
    let anon = Client::send(
        th.client
            .raw_request(Method::GET, "/api/geo/planet.pmtiles")
            .header(RANGE, "bytes=0-126"),
    )
    .await;
    assert_eq!(anon.status, StatusCode::UNAUTHORIZED);

    // Shared Trip read token grants read access to `/api/geo/*`.
    let trip: Container = th
        .client
        .post(
            &format!("{ROOT_WS}/trips"),
            &json!({ "visibility": "open", "title": "Shared Coast" }),
        )
        .await
        .created_json();
    let link: PublicLink = th
        .client
        .post(
            &format!("{ROOT_WS}/containers/{}/public-link", trip.id),
            &json!({ "enabled": true }),
        )
        .await
        .ok_json();
    let shared_ok = Client::send(
        th.client
            .raw_request(
                Method::GET,
                &format!(
                    "/api/geo/planet.pmtiles?share={}&readToken={}",
                    trip.id, link.token
                ),
            )
            .header(RANGE, "bytes=0-126"),
    )
    .await;
    assert_eq!(shared_ok.status, StatusCode::PARTIAL_CONTENT);
    assert_eq!(shared_ok.header("cache-control"), "private, max-age=3600");

    // Bogus share token is refused.
    let shared_bad = Client::send(
        th.client
            .raw_request(
                Method::GET,
                &format!("/api/geo/planet.pmtiles?share={}&readToken=wrong", trip.id),
            )
            .header(RANGE, "bytes=0-126"),
    )
    .await;
    assert_eq!(shared_bad.status, StatusCode::UNAUTHORIZED);
    th.teardown().await;

    // `map_tiles_public = true` serves anonymous clients with public Cache-Control.
    let th_pub = Setup::local_mode()
        .configure(|config| {
            with_local_fixture(config);
            config.map_tiles.map_tiles_public = true;
        })
        .start()
        .await;
    let pub_ok = Client::send(
        th_pub
            .client
            .raw_request(Method::GET, "/api/geo/planet.pmtiles")
            .header(RANGE, "bytes=0-126"),
    )
    .await;
    assert_eq!(pub_ok.status, StatusCode::PARTIAL_CONTENT);
    assert_eq!(pub_ok.header("cache-control"), "public, max-age=86400");
    th_pub.teardown().await;
}

/// Dedicated S3/R2 basemap bucket streams exact byte slices in `O(1)` memory without
/// buffering the archive, writing/deleting objects, or counting against org quotas/GC.
#[tokio::test]
async fn s3_basemap_streams_exact_slice_and_stays_isolated_from_org_quotas_and_gc() {
    let fake_maps = FakeS3::start().await;
    let maps_cfg = fake_maps.config();

    let total_size = 5 * 1024 * 1024;
    let mut big = vec![0x33u8; total_size];
    big[..8].copy_from_slice(b"PMTiles\x03");
    fake_maps.put_object("v4/planet.pmtiles", big.clone());

    let th = Setup::local_mode()
        .configure(move |config| {
            config.file_storage_s3.access_key_id = maps_cfg.access_key_id;
            config.file_storage_s3.secret_access_key = maps_cfg.secret_access_key;
            "s3".clone_into(&mut config.map_tiles.map_tiles_storage);
            config.map_tiles.map_tiles_s3_bucket = maps_cfg.bucket;
            "v4".clone_into(&mut config.map_tiles.map_tiles_s3_key_prefix);
            config.map_tiles.map_tiles_s3_endpoint = maps_cfg.endpoint;
            config.map_tiles.map_tiles_s3_region = maps_cfg.region;
            config.map_tiles.map_tiles_s3_https = false;
        })
        .start()
        .await
        .init_basic()
        .await;

    let before = fake_maps.counts();
    let resp = Client::send(
        th.client
            .raw_request(Method::GET, "/api/geo/planet.pmtiles")
            .bearer_auth(&th.client.token)
            .header(RANGE, "bytes=0-126"),
    )
    .await;
    assert_eq!(resp.status, StatusCode::PARTIAL_CONTENT);
    assert_eq!(resp.body, &big[..127]);
    assert_eq!(
        resp.header("content-range"),
        format!("bytes 0-126/{total_size}")
    );

    let after = fake_maps.counts();
    assert_eq!(after.heads - before.heads, 1, "one HEAD for metadata/ETag");
    assert_eq!(after.gets - before.gets, 1, "one bounded Range GET");
    assert_eq!(
        after.get_bytes - before.get_bytes,
        127,
        "O(1) streaming: only the requested 127 bytes were read from the 5 MiB S3 object"
    );
    assert_eq!(after.puts, 0, "basemap store is strictly read-only");
    assert_eq!(after.deletes, 0, "basemap store never deletes objects");

    // Org file reconciliation never sees or dooms basemap objects, and org storage stays 0.
    let rec = th
        .app
        .housekeeping()
        .reconcile_files(Unrecorded::Doom, now_millis() + 86_400_000)
        .await
        .expect("reconcile runs");
    assert_eq!(rec.unrecorded.count, 0);
    assert_eq!(rec.doomed, 0);

    let org_id = org_of(&th).await;
    let usage: Value = th
        .client
        .get(&format!("/org/{org_id}/usage"))
        .await
        .ok_json();
    assert_eq!(
        usage["usage"]["storageBytes"],
        json!(0),
        "basemap excluded from org_usage"
    );

    th.teardown().await;
    drop(fake_maps);
}
