//! End-to-end tests of the taste and place catalogs: the routes under
//! `/w/{workspaceId}/catalogs`, their filters and keyset pages, the offline place, the
//! recap, the cover photo's checks and its serving, and who is answered at all.

use fvoci_model::catalog::{Catalog, CatalogEntry, CatalogEntryPage, CatalogRecap};
use reqwest::header::{CONTENT_TYPE, ETAG, IF_NONE_MATCH, X_CONTENT_TYPE_OPTIONS};
use reqwest::{Method, StatusCode};
use serde_json::json;

use crate::common::{Client, Setup, TEST_WORKSPACE_ID, TEST_WS, TestServer};
use crate::own_space::own_workspace;

/// A photo the server takes for a PNG.
fn png(len: usize) -> Vec<u8> {
    let mut bytes = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
    bytes.resize(len, 0x42);
    bytes
}

async fn make_catalog(client: &Client, ws: &str, title: &str) -> Catalog {
    let made = client
        .post(
            &format!("{ws}/catalogs"),
            &json!({"title": title, "category": "cafe_drink", "icon": "☕"}),
        )
        .await;
    made.check_created();
    made.created_json()
}

async fn record(client: &Client, catalog: &Catalog, body: serde_json::Value) -> CatalogEntry {
    let made = client
        .post(&format!("{TEST_WS}/catalogs/{}/entries", catalog.id), &body)
        .await;
    made.check_created();
    made.created_json()
}

async fn put_cover(client: &Client, path: &str, bytes: Vec<u8>) -> crate::common::ApiResponse {
    Client::send(
        client
            .request(Method::PUT, &format!("{path}/cover"))
            .header(CONTENT_TYPE, "image/png")
            .body(bytes),
    )
    .await
}

async fn guest_of_the_workspace(th: &TestServer) -> Client {
    let guest = th.add_user("catalog-guest").await;
    let guest_id = guest.me().await.id;
    th.app
        .store()
        .execute_unchecked(&format!(
            "UPDATE workspace_members SET role = 'guest' WHERE user_id = '{guest_id}' \
             AND workspace_id = '{TEST_WORKSPACE_ID}'"
        ))
        .await
        .expect("guest role set");
    guest
}

#[tokio::test]
async fn entries_are_recorded_with_an_offline_place_and_listed_by_filter() {
    let th = Setup::native().start().await.init_basic().await;
    let catalog = make_catalog(&th.client, TEST_WS, "Cafés").await;
    let onion = record(
        &th.client,
        &catalog,
        json!({
            "title": "Café Onion",
            "ratingHalf": 9,
            "experiencedOn": "2026-03-04",
            "tags": ["#coffee", "seoul"],
            "locationText": "https://www.google.com/maps/place/Onion+Anguk/@37.5776,126.9866,17z",
        }),
    )
    .await;
    assert_eq!((onion.lat, onion.lng), (Some(37.5776), Some(126.9866)));
    assert_eq!(onion.place_name, "Onion Anguk");
    assert!(onion.maps_url.starts_with("https://www.google.com/maps/"));
    assert_eq!(onion.tags, ["coffee", "seoul"]);
    record(&th.client, &catalog, json!({"title": "Fuglen", "ratingHalf": 6, "experiencedOn": "2025-11-20", "tags": ["coffee"]})).await;
    record(&th.client, &catalog, json!({"title": "Someday"})).await;

    let entries = format!("{TEST_WS}/catalogs/{}/entries", catalog.id);
    let listed = format!("{TEST_WS}/catalog-entries?catalogId={}", catalog.id);
    let titles = |page: CatalogEntryPage| -> Vec<String> {
        page.entries.into_iter().map(|entry| entry.title).collect()
    };
    let first: CatalogEntryPage = th.client.get(&format!("{listed}&limit=2")).await.ok_json();
    let cursor = first.next_cursor.clone().expect("a next page");
    assert_eq!(titles(first), ["Café Onion", "Fuglen"]);
    let next = th
        .client
        .get(&format!("{listed}&limit=2&cursor={cursor}"))
        .await
        .ok_json();
    assert_eq!(titles(next), ["Someday"]);
    for (query, expected) in [
        ("minRating=4.5", vec!["Café Onion"]),
        ("tag=%23coffee", vec!["Café Onion", "Fuglen"]),
        ("year=2025", vec!["Fuglen"]),
        ("hasLocation=true", vec!["Café Onion"]),
        ("q=ONION", vec!["Café Onion"]),
    ] {
        let page = th.client.get(&format!("{listed}&{query}")).await.ok_json();
        assert_eq!(titles(page), expected, "{query}");
    }
    for query in [
        "minRating=4.3",
        "year=99",
        "hasLocation=yes",
        "cursor=nope",
        "limit=501",
    ] {
        th.client
            .get(&format!("{listed}&{query}"))
            .await
            .check_bad_request();
    }
    let everywhere: CatalogEntryPage = th
        .client
        .get(&format!("{TEST_WS}/catalog-entries?hasLocation=true"))
        .await
        .ok_json();
    assert_eq!(titles(everywhere), ["Café Onion"]);

    let recap: CatalogRecap = th
        .client
        .get(&format!(
            "{TEST_WS}/catalog-recap?year=2026&catalogId={}",
            catalog.id
        ))
        .await
        .ok_json();
    assert_eq!((recap.total_count, recap.placed_count), (1, 1));
    assert_eq!(recap.rating_histogram[8], 1);
    th.client
        .get(&format!("{TEST_WS}/catalog-recap?year=26"))
        .await
        .check_bad_request();

    let short = th
        .client
        .post(
            &format!("{TEST_WS}/catalog-location/parse"),
            &json!({"text": "https://maps.app.goo.gl/abc"}),
        )
        .await;
    short.check_bad_request();
    let both = th
        .client
        .post(
            &entries,
            &json!({"title": "x", "lat": 1.0, "lng": 2.0, "locationText": "1, 2"}),
        )
        .await;
    both.check_bad_request();
    th.teardown().await;
}

#[tokio::test]
async fn a_cover_is_checked_served_and_given_back() {
    let th = Setup::native().start().await.init_basic().await;
    let catalog = make_catalog(&th.client, TEST_WS, "Books").await;
    let entry = record(&th.client, &catalog, json!({"title": "Pachinko"})).await;
    let at = format!("{TEST_WS}/catalogs/{}/entries/{}", catalog.id, entry.id);

    let svg = Client::send(
        th.client
            .request(Method::PUT, &format!("{at}/cover"))
            .header(CONTENT_TYPE, "image/svg+xml")
            .body(b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>".to_vec()),
    )
    .await;
    svg.check_status(StatusCode::UNPROCESSABLE_ENTITY);
    let huge = put_cover(&th.client, &at, png(10 * 1024 * 1024 + 1)).await;
    huge.check_request_entity_too_large();
    th.client
        .get(&format!("{at}/cover"))
        .await
        .check_not_found();

    let covered: CatalogEntry = put_cover(&th.client, &at, png(2_048)).await.ok_json();
    let cover = covered.cover.expect("a cover");
    let served = th
        .client
        .get(&format!("{at}/cover?v={}", cover.version))
        .await;
    served.check_ok();
    assert_eq!(served.headers[CONTENT_TYPE], "image/png");
    assert_eq!(served.headers[X_CONTENT_TYPE_OPTIONS], "nosniff");
    assert_eq!(served.body.len(), 2_048);
    let tag = served.headers[ETAG].to_str().expect("a tag").to_owned();
    let again = Client::send(
        th.client
            .request(Method::GET, &format!("{at}/cover"))
            .header(IF_NONE_MATCH, tag),
    )
    .await;
    again.check_status(StatusCode::NOT_MODIFIED);

    let bare: CatalogEntry = th.client.delete(&format!("{at}/cover")).await.ok_json();
    assert!(bare.cover.is_none());
    th.client
        .get(&format!("{at}/cover"))
        .await
        .check_not_found();
    let left = th
        .system_store()
        .texts_unchecked(&format!(
            "SELECT CAST(blob_id AS TEXT) FROM blobs WHERE blob_id = '{}'",
            cover.version
        ))
        .await
        .expect("read");
    assert!(left.is_empty(), "the photo is given back: {left:?}");
    th.teardown().await;
}

#[tokio::test]
async fn a_guest_is_answered_as_for_nothing_and_an_own_space_has_catalogs() {
    let th = Setup::native().start().await.init_basic().await;
    let catalog = make_catalog(&th.client, TEST_WS, "Films").await;
    let guest = guest_of_the_workspace(&th).await;
    guest
        .get(&format!("{TEST_WS}/catalogs"))
        .await
        .check_not_found();
    // Not one byte of the body is read for one the workspace is not there for.
    guest
        .send_raw_body(Method::POST, &format!("{TEST_WS}/catalogs"), "{")
        .await
        .check_not_found();
    guest
        .get(&format!("{TEST_WS}/catalog-entries"))
        .await
        .check_not_found();
    let at = format!(
        "{TEST_WS}/catalogs/{}/entries/{}",
        catalog.id,
        fvoci_model::new_id()
    );
    put_cover(&guest, &at, png(64)).await.check_not_found();
    let stranger = th.add_user("catalog-owner").await;
    let own = own_workspace(&stranger).await;
    let ws = format!("/w/{}", own.id);
    make_catalog(&stranger, &ws, "Mine").await;
    // Another's own space is not there for anybody else, its catalogs with it.
    th.client
        .get(&format!("{ws}/catalogs"))
        .await
        .check_not_found();
    th.teardown().await;
}

#[tokio::test]
async fn url_label_sanitization_tag_nul_patch_maps_url_and_long_parse() {
    let th = Setup::native().start().await.init_basic().await;
    let catalog = make_catalog(&th.client, TEST_WS, "Sanitized").await;
    let entries = format!("{TEST_WS}/catalogs/{}/entries", catalog.id);

    // P2-1: Percent-decoded %00 and %0A in map URL labels are stripped instead of 500.
    let created = record(
        &th.client,
        &catalog,
        json!({
            "title": "Clean label",
            "locationText": "https://www.google.com/maps/place/A%00B%0AC/@37.5,127.0",
        }),
    )
    .await;
    assert_eq!(created.place_name, "ABC");

    // P2-2: ?tag=%00 returns 400 (never PG 22021 500), while ?tag=%23 returns 200 empty.
    th.client
        .get(&format!("{TEST_WS}/catalog-entries?tag=%00"))
        .await
        .check_bad_request();
    let listed = format!("{TEST_WS}/catalog-entries?catalogId={}", catalog.id);
    th.client
        .get(&format!("{listed}&tag=a%00b"))
        .await
        .check_bad_request();
    let empty_tag: CatalogEntryPage = th.client.get(&format!("{listed}&tag=%23")).await.ok_json();
    assert_eq!(empty_tag.entries, Vec::new());

    // P2-3: PATCH locationText updates mapsUrl and placeName, and clearing clears mapsUrl.
    let url = "https://www.google.com/maps/place/Mingles/@37.5249,127.0405,17z";
    let entry_path = format!("{entries}/{}", created.id);
    let moved: CatalogEntry = th
        .client
        .patch(
            &entry_path,
            &json!({ "placeName": "", "locationText": url }),
        )
        .await
        .ok_json();
    assert_eq!(moved.maps_url, url);
    assert_eq!(moved.place_name, "Mingles");
    let cleared: CatalogEntry = th
        .client
        .patch(&entry_path, &json!({ "locationText": "" }))
        .await
        .ok_json();
    assert_eq!((cleared.lat, cleared.lng), (None, None));
    assert_eq!(cleared.maps_url, "");

    // P3-3: parseCatalogLocation accepts 501..=2048-char Google Maps URLs.
    let long_label = "a".repeat(600);
    let long_url = format!("https://www.google.com/maps/place/{long_label}/@37.5249,127.0405,17z");
    let parsed: fvoci_model::TripParsedLocation = th
        .client
        .post(
            &format!("{TEST_WS}/catalog-location/parse"),
            &json!({ "text": long_url }),
        )
        .await
        .ok_json();
    assert!((parsed.lat - 37.5249).abs() < 1e-6);
    assert_eq!(parsed.label.as_deref().map(str::len), Some(200));

    // P3-4: Non-image body rejected with 422 before reserving any storage quota.
    let bad_stream = Client::send(
        th.client
            .request(Method::PUT, &format!("{entry_path}/cover"))
            .header(CONTENT_TYPE, "application/octet-stream")
            .body(b"<svg xmlns=\"http://www.w3.org/2000/svg\">not-a-raster-image</svg>".to_vec()),
    )
    .await;
    bad_stream.check_status(StatusCode::UNPROCESSABLE_ENTITY);
    let counters = th
        .app
        .store()
        .org_storage_counters()
        .await
        .expect("counters");
    assert_eq!((counters.used_bytes, counters.reserved_bytes), (0, 0));
    th.teardown().await;
}

#[tokio::test]
async fn patch_location_preserves_place_name_and_clears_stale_maps_url() {
    let th = Setup::native().start().await.init_basic().await;
    let catalog = make_catalog(&th.client, TEST_WS, "Places").await;
    let entries = format!("{TEST_WS}/catalogs/{}/entries", catalog.id);
    let url = "https://www.google.com/maps/place/5+Gyedong-gil/@37.5776,126.9866,17z";

    let named = record(
        &th.client,
        &catalog,
        json!({
            "title": "Coffee",
            "placeName": "My Favorite Cafe",
            "locationText": "37.50, 127.00",
        }),
    )
    .await;
    let named_path = format!("{entries}/{}", named.id);
    let moved_link: CatalogEntry = th
        .client
        .patch(&named_path, &json!({ "locationText": url }))
        .await
        .ok_json();
    assert_eq!(moved_link.place_name, "My Favorite Cafe");
    assert_eq!(moved_link.maps_url, url);

    let moved_raw: CatalogEntry = th
        .client
        .patch(&named_path, &json!({ "locationText": "37.51, 127.01" }))
        .await
        .ok_json();
    assert_eq!(moved_raw.place_name, "My Favorite Cafe");
    assert_eq!(moved_raw.maps_url, "");

    let unnamed = record(
        &th.client,
        &catalog,
        json!({ "title": "Blank", "locationText": "37.50, 127.00" }),
    )
    .await;
    assert_eq!(unnamed.place_name, "");
    let filled: CatalogEntry = th
        .client
        .patch(
            &format!("{entries}/{}", unnamed.id),
            &json!({ "locationText": url }),
        )
        .await
        .ok_json();
    assert_eq!(filled.place_name, "5 Gyedong-gil");
    assert_eq!(filled.maps_url, url);
    th.teardown().await;
}
