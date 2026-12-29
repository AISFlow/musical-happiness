//! End-to-end tests of the taste and place catalogs: the routes under
//! `/w/{workspaceId}/catalogs`, their filters and keyset pages, the offline place, the
//! recap, the cover photo's checks and its serving, and who is answered at all.

use fvoci_model::catalog::{Catalog, CatalogEntry, CatalogEntryPage, CatalogRecap};
use reqwest::header::{CONTENT_TYPE, ETAG, IF_NONE_MATCH, X_CONTENT_TYPE_OPTIONS};
use reqwest::{Method, StatusCode};

use crate::common::{Client, Setup, TEST_WORKSPACE_ID, TEST_WS, TestServer};
use crate::own_space::own_workspace;
use crate::steps::Steps;

/// A photo the server takes for a PNG.
fn png(len: usize) -> Vec<u8> {
    let mut bytes = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
    bytes.resize(len, 0x42);
    bytes
}

/// The steps of a server about `{catalog}`, a catalog made in its workspace under
/// `title`, whose entries are at `{entries}` and are listed at `{listed}`.
async fn catalog_steps(th: &TestServer, title: &str) -> Steps {
    let mut steps = Steps::of(th);
    steps.name("title", title);
    let made = r#"POST {ws}/catalogs {"title": "{title}", "category": "cafe_drink", "icon": "☕"}
    => 201 | catalog=/id"#;
    steps.run(made).await.json::<Catalog>();
    steps.name("entries", steps.filled("{ws}/catalogs/{catalog}/entries"));
    let listed = steps.filled("{ws}/catalog-entries?catalogId={catalog}");
    steps.name("listed", listed);
    steps
}

/// The entry the last of `asked` answers with.
async fn entry(steps: &mut Steps, asked: &str) -> CatalogEntry {
    steps.run(asked).await.json()
}

/// The titles of the page of entries the last of `asked` answers with.
async fn titles(steps: &mut Steps, asked: &str) -> Vec<String> {
    let page: CatalogEntryPage = steps.run(asked).await.json();
    page.entries.into_iter().map(|entry| entry.title).collect()
}

async fn put_cover(client: &Client, path: &str, bytes: Vec<u8>) -> crate::common::ApiResponse {
    let cover = client.request(Method::PUT, &format!("{path}/cover"));
    Client::send(cover.header(CONTENT_TYPE, "image/png").body(bytes)).await
}

async fn guest_of_the_workspace(th: &TestServer) -> Client {
    let guest = th.add_user("catalog-guest").await;
    let guest_id = guest.me().await.id;
    let demoted = format!(
        "UPDATE workspace_members SET role = 'guest' WHERE user_id = '{guest_id}' \
         AND workspace_id = '{TEST_WORKSPACE_ID}'"
    );
    let demoted = th.app.store().execute_unchecked(&demoted).await;
    demoted.expect("guest role set");
    guest
}

#[tokio::test]
async fn entries_are_recorded_with_an_offline_place_and_listed_by_filter() {
    let th = Setup::native().start().await.init_basic().await;
    let mut steps = catalog_steps(&th, "Cafés").await;
    let onion = r##"POST {entries} {"title": "Café Onion", "ratingHalf": 9,
    "experiencedOn": "2026-03-04", "tags": ["#coffee", "seoul"],
    "locationText": "https://www.google.com/maps/place/Onion+Anguk/@37.5776,126.9866,17z"}
    => 201"##;
    let onion = entry(&mut steps, onion).await;
    assert_eq!((onion.lat, onion.lng), (Some(37.5776), Some(126.9866)));
    assert_eq!(onion.place_name, "Onion Anguk");
    assert!(onion.maps_url.starts_with("https://www.google.com/maps/"));
    assert_eq!(onion.tags, ["coffee", "seoul"]);
    let fuglen = r#"POST {entries} {"title": "Fuglen", "ratingHalf": 6,
    "experiencedOn": "2025-11-20", "tags": ["coffee"]} => 201"#;
    entry(&mut steps, fuglen).await;
    let someday = r#"POST {entries} {"title": "Someday"} => 201"#;
    entry(&mut steps, someday).await;

    let first = "GET {listed}&limit=2 => 200 | cursor=/nextCursor";
    assert_eq!(titles(&mut steps, first).await, ["Café Onion", "Fuglen"]);
    let next = "GET {listed}&limit=2&cursor={cursor} => 200";
    assert_eq!(titles(&mut steps, next).await, ["Someday"]);
    let found = [
        ("minRating=4.5", vec!["Café Onion"]),
        ("tag=%23coffee", vec!["Café Onion", "Fuglen"]),
        ("year=2025", vec!["Fuglen"]),
        ("hasLocation=true", vec!["Café Onion"]),
        ("q=ONION", vec!["Café Onion"]),
    ];
    for (query, expected) in found {
        steps.name("query", query);
        let page = titles(&mut steps, "GET {listed}&{query} => 200").await;
        assert_eq!(page, expected, "{query}");
    }
    let refused = "
GET {listed}&minRating=4.3 => 400
GET {listed}&year=99 => 400
GET {listed}&hasLocation=yes => 400
GET {listed}&cursor=nope => 400
GET {listed}&limit=501 => 400";
    steps.run(refused).await;
    let everywhere = "GET {ws}/catalog-entries?hasLocation=true => 200";
    assert_eq!(titles(&mut steps, everywhere).await, ["Café Onion"]);

    let recap = "GET {ws}/catalog-recap?year=2026&catalogId={catalog} => 200";
    let recap: CatalogRecap = steps.run(recap).await.json();
    assert_eq!((recap.total_count, recap.placed_count), (1, 1));
    assert_eq!(recap.rating_histogram[8], 1);
    let refused = r#"
GET {ws}/catalog-recap?year=26 => 400
POST {ws}/catalog-location/parse {"text": "https://maps.app.goo.gl/abc"} => 400
POST {entries} {"title": "x", "lat": 1.0, "lng": 2.0, "locationText": "1, 2"} => 400"#;
    steps.run(refused).await;
    th.teardown().await;
}

#[tokio::test]
async fn a_cover_is_checked_served_and_given_back() {
    let th = Setup::native().start().await.init_basic().await;
    let mut steps = catalog_steps(&th, "Books").await;
    let made = r#"POST {entries} {"title": "Pachinko"} => 201 | entry=/id"#;
    entry(&mut steps, made).await;
    let at = steps.filled("{entries}/{entry}");
    let cover_at = format!("{at}/cover");
    steps.name("cover", &cover_at);

    let svg = th.client.request(Method::PUT, &cover_at);
    let svg = svg.header(CONTENT_TYPE, "image/svg+xml");
    let svg = svg.body(b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>".to_vec());
    let svg = Client::send(svg).await;
    svg.check_status(StatusCode::UNPROCESSABLE_ENTITY);
    let huge = put_cover(&th.client, &at, png(10 * 1024 * 1024 + 1)).await;
    huge.check_request_entity_too_large();
    steps.run("GET {cover} => 404").await;

    let covered: CatalogEntry = put_cover(&th.client, &at, png(2_048)).await.ok_json();
    let cover = covered.cover.expect("a cover");
    let served = format!("{cover_at}?v={}", cover.version);
    let served = th.client.get(&served).await;
    served.check_ok();
    assert_eq!(served.headers[CONTENT_TYPE], "image/png");
    assert_eq!(served.headers[X_CONTENT_TYPE_OPTIONS], "nosniff");
    assert_eq!(served.body.len(), 2_048);
    let tag = served.headers[ETAG].to_str().expect("a tag").to_owned();
    let again = th.client.request(Method::GET, &cover_at);
    let again = Client::send(again.header(IF_NONE_MATCH, tag)).await;
    again.check_status(StatusCode::NOT_MODIFIED);

    let bare = entry(&mut steps, "DELETE {cover} => 200").await;
    assert!(bare.cover.is_none());
    steps.run("GET {cover} => 404").await;
    let left = format!(
        "SELECT CAST(blob_id AS TEXT) FROM blobs WHERE blob_id = '{}'",
        cover.version
    );
    let left = th.system_store().texts_unchecked(&left).await;
    let left = left.expect("read");
    assert!(left.is_empty(), "the photo is given back: {left:?}");
    th.teardown().await;
}

#[tokio::test]
async fn a_guest_is_answered_as_for_nothing_and_an_own_space_has_catalogs() {
    let th = Setup::native().start().await.init_basic().await;
    let mut steps = catalog_steps(&th, "Films").await;
    let guest = guest_of_the_workspace(&th).await;
    steps.person("guest", &guest);
    steps.run("guest: GET {ws}/catalogs => 404").await;
    // Not one byte of the body is read for one the workspace is not there for.
    let catalogs = format!("{TEST_WS}/catalogs");
    let unread = guest.send_raw_body(Method::POST, &catalogs, "{").await;
    unread.check_not_found();
    steps.run("guest: GET {ws}/catalog-entries => 404").await;
    let at = format!("{}/{}", steps.named("entries"), fvoci_model::new_id());
    put_cover(&guest, &at, png(64)).await.check_not_found();
    let stranger = th.add_user("catalog-owner").await;
    let own = own_workspace(&stranger).await;
    steps.person("stranger", &stranger);
    steps.name("own", format!("/w/{}", own.id));
    let mine = r#"stranger: POST {own}/catalogs
    {"title": "Mine", "category": "cafe_drink", "icon": "☕"} => 201"#;
    steps.run(mine).await.json::<Catalog>();
    // Another's own space is not there for anybody else, its catalogs with it.
    steps.run("GET {own}/catalogs => 404").await;
    th.teardown().await;
}

#[tokio::test]
async fn url_label_sanitization_tag_nul_patch_maps_url_and_long_parse() {
    let th = Setup::native().start().await.init_basic().await;
    let mut steps = catalog_steps(&th, "Sanitized").await;

    // P2-1: Percent-decoded %00 and %0A in map URL labels are stripped instead of 500.
    let created = r#"POST {entries} {"title": "Clean label",
    "locationText": "https://www.google.com/maps/place/A%00B%0AC/@37.5,127.0"}
    => 201 | entry=/id"#;
    let created = entry(&mut steps, created).await;
    assert_eq!(created.place_name, "ABC");

    // P2-2: ?tag=%00 returns 400 (never PG 22021 500), while ?tag=%23 returns 200 empty.
    let tagged = "
GET {ws}/catalog-entries?tag=%00 => 400
GET {listed}&tag=a%00b => 400
GET {listed}&tag=%23 => 200";
    let empty_tag: CatalogEntryPage = steps.run(tagged).await.json();
    assert_eq!(empty_tag.entries, Vec::new());

    // P2-3: PATCH locationText updates mapsUrl and placeName, and clearing clears mapsUrl.
    let url = "https://www.google.com/maps/place/Mingles/@37.5249,127.0405,17z";
    steps.name("url", url);
    let moved = r#"PATCH {entries}/{entry} {"placeName": "", "locationText": "{url}"} => 200"#;
    let moved = entry(&mut steps, moved).await;
    assert_eq!(moved.maps_url, url);
    assert_eq!(moved.place_name, "Mingles");
    let cleared = r#"PATCH {entries}/{entry} {"locationText": ""} => 200"#;
    let cleared = entry(&mut steps, cleared).await;
    assert_eq!((cleared.lat, cleared.lng), (None, None));
    assert_eq!(cleared.maps_url, "");

    // P3-3: parseCatalogLocation accepts 501..=2048-char Google Maps URLs.
    let long_label = "a".repeat(600);
    let long_url = format!("https://www.google.com/maps/place/{long_label}/@37.5249,127.0405,17z");
    steps.name("long", long_url);
    let parsed = r#"POST {ws}/catalog-location/parse {"text": "{long}"} => 200"#;
    let parsed: fvoci_model::TripParsedLocation = steps.run(parsed).await.json();
    assert!((parsed.lat - 37.5249).abs() < 1e-6);
    assert_eq!(parsed.label.as_deref().map(str::len), Some(200));

    // P3-4: Non-image body rejected with 422 before reserving any storage quota.
    let cover = steps.filled("{entries}/{entry}/cover");
    let bad_stream = th.client.request(Method::PUT, &cover);
    let bad_stream = bad_stream.header(CONTENT_TYPE, "application/octet-stream");
    let not_an_image = b"<svg xmlns=\"http://www.w3.org/2000/svg\">not-a-raster-image</svg>";
    let bad_stream = Client::send(bad_stream.body(not_an_image.to_vec())).await;
    bad_stream.check_status(StatusCode::UNPROCESSABLE_ENTITY);
    let counters = th.app.store().org_storage_counters().await;
    let counters = counters.expect("counters");
    assert_eq!((counters.used_bytes, counters.reserved_bytes), (0, 0));
    th.teardown().await;
}

#[tokio::test]
async fn patch_location_preserves_place_name_and_clears_stale_maps_url() {
    let th = Setup::native().start().await.init_basic().await;
    let mut steps = catalog_steps(&th, "Places").await;
    let url = "https://www.google.com/maps/place/5+Gyedong-gil/@37.5776,126.9866,17z";
    steps.name("url", url);

    let named = r#"POST {entries} {"title": "Coffee", "placeName": "My Favorite Cafe",
    "locationText": "37.50, 127.00"} => 201 | named=/id"#;
    entry(&mut steps, named).await;
    let moved_link = r#"PATCH {entries}/{named} {"locationText": "{url}"} => 200"#;
    let moved_link = entry(&mut steps, moved_link).await;
    assert_eq!(moved_link.place_name, "My Favorite Cafe");
    assert_eq!(moved_link.maps_url, url);

    let moved_raw = r#"PATCH {entries}/{named} {"locationText": "37.51, 127.01"} => 200"#;
    let moved_raw = entry(&mut steps, moved_raw).await;
    assert_eq!(moved_raw.place_name, "My Favorite Cafe");
    assert_eq!(moved_raw.maps_url, "");

    let unnamed = r#"POST {entries} {"title": "Blank", "locationText": "37.50, 127.00"}
    => 201 | unnamed=/id"#;
    let unnamed = entry(&mut steps, unnamed).await;
    assert_eq!(unnamed.place_name, "");
    let filled = r#"PATCH {entries}/{unnamed} {"locationText": "{url}"} => 200"#;
    let filled = entry(&mut steps, filled).await;
    assert_eq!(filled.place_name, "5 Gyedong-gil");
    assert_eq!(filled.maps_url, url);
    th.teardown().await;
}
