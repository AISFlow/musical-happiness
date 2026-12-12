//! The cold-start imports over HTTP: an OPML file's feeds and an export's bookmarks are
//! kept without anything being fetched, each address once and none that is not public;
//! a bookmark's page is fetched only when its snapshot is asked for, after what the
//! import noted of it; Google Maps' saved places land on the map once; and what an import
//! made stays through its workspace going to the Trash and back.

use std::fmt::Write as _;
use std::time::{Duration, Instant};

use bytes::Bytes;
use futures_util::stream;
use fvoci_model::new_id;
use reqwest::multipart::{Form, Part};
use reqwest::{Body, Method, StatusCode};
use serde_json::{Value, json};
use tokio::sync::mpsc;

use crate::common::{ApiResponse, Client, Setup, TEST_WORKSPACE_ID, TEST_WS};
use crate::fake_web::FakeWeb;
use crate::form_headers::first_answer_to_a_waiting_form;
use crate::own_space::workspaces_and_own;
use crate::reader::with_a_site;

/// Sends `bytes` named `name` to the import at `path` (under `workspace`), with `texts`.
async fn import(
    client: &Client,
    (workspace, path): (&str, &str),
    (name, bytes): (&str, Vec<u8>),
    texts: &[(&str, &str)],
) -> ApiResponse {
    let mut form = Form::new().part("file", Part::bytes(bytes).file_name(name.to_owned()));
    for (part, text) in texts {
        form = form.text((*part).to_owned(), (*text).to_owned());
    }
    let request = client.request(reqwest::Method::POST, &format!("{workspace}{path}"));
    Client::send(request.multipart(form)).await
}

fn codes(answer: &Value) -> Vec<&str> {
    answer["warnings"]
        .as_array()
        .expect("warnings")
        .iter()
        .map(|warning| warning["code"].as_str().expect("a code"))
        .collect()
}

fn opml(outlines: &str) -> Vec<u8> {
    format!("<?xml version=\"1.0\"?><opml version=\"2.0\"><body>{outlines}</body></opml>")
        .into_bytes()
}

async fn items(client: &Client, workspace: &str) -> Vec<Value> {
    let page: Value = client
        .get(&format!("{workspace}/reader/items?view=all&limit=100"))
        .await
        .ok_json();
    page["items"].as_array().expect("items").clone()
}

#[tokio::test]
async fn opml_feeds_are_kept_unread_each_once_and_none_that_is_not_public() {
    let site = FakeWeb::start().await;
    let ts = Setup::native().start().await.init_basic().await;
    let file = opml(&format!(
        "<outline text=\"Tech\"><outline text=\"Rust\">\
           <outline type=\"rss\" text=\"Fake\" xmlUrl=\"{}\"/>\
           <outline type=\"rss\" text=\"Private\" xmlUrl=\"https://10.0.0.1/rss\"/>\
           <outline type=\"rss\" text=\"Metadata\" xmlUrl=\"http://169.254.169.254/latest\"/>\
           <outline type=\"rss\" text=\"Public\" xmlUrl=\"http://example.com/feed.xml\"/>\
         </outline></outline>\
         <outline type=\"rss\" text=\"Again\" xmlUrl=\"https://example.com/feed.xml#top\"/>",
        site.at("/feed.xml")
    ));
    let path = (TEST_WS, "/reader/import-opml");
    let answer: Value = import(&ts.client, path, ("feedly.opml", file.clone()), &[])
        .await
        .ok_json();
    assert_eq!(
        (
            answer["added"].as_u64(),
            answer["existing"].as_u64(),
            answer["skipped"].as_u64()
        ),
        (Some(1), Some(1), Some(3)),
        "the address the file names again is counted as there: {answer}"
    );
    assert_eq!(codes(&answer), ["refused_address"; 3]);
    let list: Value = ts
        .client
        .get(&format!("{TEST_WS}/reader/feeds"))
        .await
        .ok_json();
    let feeds = list["feeds"].as_array().expect("feeds");
    assert_eq!(feeds.len(), 1, "{list}");
    assert_eq!(feeds[0]["feedUrl"], "https://example.com/feed.xml");
    assert_eq!(feeds[0]["folder"], "Tech / Rust");
    assert_eq!(
        feeds[0]["lastFetchedAt"],
        Value::Null,
        "read at its first refresh"
    );
    assert!(
        site.asked().is_empty(),
        "nothing was sent to the address refused: {:?}",
        site.asked()
    );

    let again: Value = import(&ts.client, path, ("feedly.opml", file), &[])
        .await
        .ok_json();
    assert_eq!(
        (again["added"].as_u64(), again["existing"].as_u64()),
        (Some(0), Some(2))
    );

    let many = (0..205).fold(String::new(), |mut all, n| {
        all.push_str("<outline xmlUrl=\"https://feeds.example.org/");
        all.push_str(&n.to_string());
        all.push_str(".xml\"/>");
        all
    });
    let full: Value = import(&ts.client, path, ("many.opml", opml(&many)), &[])
        .await
        .ok_json();
    assert_eq!(
        (full["added"].as_u64(), full["overLimit"].as_u64()),
        (Some(199), Some(6)),
        "a workspace subscribes to at most 200: {full}"
    );
    let twice = opml(
        "<outline xmlUrl=\"https://feeds.example.org/new.xml\"/>\
         <outline xmlUrl=\"https://feeds.example.org/new.xml\"/>",
    );
    let past: Value = import(&ts.client, path, ("twice.opml", twice), &[])
        .await
        .ok_json();
    assert_eq!(
        (
            past["added"].as_u64(),
            past["existing"].as_u64(),
            past["overLimit"].as_u64()
        ),
        (Some(0), Some(0), Some(2)),
        "never kept, so never already there: {past}"
    );
    let doctype = b"<!DOCTYPE opml [<!ENTITY x SYSTEM \"file:///etc/passwd\">]><opml/>".to_vec();
    import(&ts.client, path, ("x.opml", doctype), &[])
        .await
        .check_status(StatusCode::UNPROCESSABLE_ENTITY);
    ts.teardown().await;
}

const BROWSER: &str = r#"<!DOCTYPE NETSCAPE-Bookmark-file-1><DL><p>
<DT><H3 PERSONAL_TOOLBAR_FOLDER="true">Bookmarks bar</H3><DL><p>
  <DT><H3>Read Later</H3><DL><p>
    <DT><A HREF="https://example.com/a" ADD_DATE="1700000000" TAGS="rust">Article A</A>
    <DD>A note on A
    <DT><A HREF="https://127.0.0.1:8000/admin">Local admin</A>
  </DL><p>
</DL><p></DL>"#;

#[tokio::test]
async fn bookmarks_are_kept_as_unread_clips_once_without_fetching_any_page() {
    let ts = Setup::native().start().await.init_basic().await;
    let path = (TEST_WS, "/reader/import-bookmarks");
    let html: Value = import(&ts.client, path, ("bookmarks.html", BROWSER.into()), &[])
        .await
        .ok_json();
    assert_eq!(
        (html["added"].as_u64(), html["skipped"].as_u64()),
        (Some(1), Some(1)),
        "{html}"
    );
    let pocket = "title,url,time_added,tags,status\n\
        Article A again,https://example.com/a,1700000000,,unread\n\
        Done,https://example.com/b,1600000000,go|tools,archive\n";
    let csv: Value = import(&ts.client, path, ("pocket.csv", pocket.into()), &[])
        .await
        .ok_json();
    assert_eq!(
        (csv["added"].as_u64(), csv["existing"].as_u64()),
        (Some(1), Some(1)),
        "{csv}"
    );
    let kept = items(&ts.client, TEST_WS).await;
    assert_eq!(kept.len(), 2);
    let a = kept
        .iter()
        .find(|item| item["url"] == "https://example.com/a")
        .expect("A");
    assert_eq!(
        a["title"], "Article A",
        "the first import's, left as it was"
    );
    assert_eq!(a["tags"], json!(["rust", "Read-Later"]));
    assert_eq!(a["excerpt"], "A note on A");
    assert_eq!(
        a["createdAt"], 1_700_000_000_000_i64,
        "saved when the export says"
    );
    assert_eq!(
        (a["sourceKind"].as_str(), a["canonicalUrl"].as_str()),
        (Some("clip"), Some(""))
    );
    let b = kept
        .iter()
        .find(|item| item["url"] == "https://example.com/b")
        .expect("B");
    assert_eq!(
        (b["isArchived"].as_bool(), b["isRead"].as_bool()),
        (Some(true), Some(true))
    );
    ts.teardown().await;
}

#[tokio::test]
async fn a_snapshot_reads_the_page_after_what_the_import_noted_and_only_once() {
    let (ts, site) = with_a_site().await;
    let url = site.at("/article/calm");
    let raindrop = format!(
        "id,title,note,excerpt,url,folder,tags,created,cover,highlights,favorite\n\
         1,Calm,my note,,{url},Reading,,2024-01-02T03:04:05Z,,a passage,true\n"
    );
    let path = (TEST_WS, "/reader/import-bookmarks");
    let imported: Value = import(&ts.client, path, ("raindrop.csv", raindrop.into()), &[])
        .await
        .ok_json();
    assert_eq!(imported["added"], 1, "{imported}");
    assert!(site.asked().is_empty(), "an import fetches nothing");
    let item = items(&ts.client, TEST_WS).await.remove(0);
    let id = item["id"].as_str().expect("an id").to_owned();
    assert_eq!(item["isStarred"], true);
    let before: Value = ts
        .client
        .get(&format!("{TEST_WS}/reader/items/{id}"))
        .await
        .ok_json();
    let noted = before["contentMarkdown"]
        .as_str()
        .expect("its text")
        .to_owned();
    assert_eq!(noted, "my note\n\n> a passage");

    let snapshots = format!("{TEST_WS}/reader/import-bookmarks/snapshots");
    let read: Value = ts
        .client
        .post(&snapshots, &json!({"itemIds": [id]}))
        .await
        .ok_json();
    assert_eq!(read["missed"], json!([]), "{read}");
    assert_eq!(read["items"][0]["canonicalUrl"], url.as_str());
    assert_eq!(
        read["items"][0]["title"], "Calm",
        "the import's title stays"
    );
    let after: Value = ts
        .client
        .get(&format!("{TEST_WS}/reader/items/{id}"))
        .await
        .ok_json();
    let text = after["contentMarkdown"].as_str().expect("its text");
    assert!(
        text.starts_with(&format!("{noted}\n\n---\n\n")),
        "the note stays first: {text}"
    );
    assert!(text.contains("A calm paragraph about calm"), "{text}");

    let again: Value = ts
        .client
        .post(&snapshots, &json!({"itemIds": [id]}))
        .await
        .ok_json();
    assert_eq!(again["items"][0]["id"], id.as_str());
    let fetched = site
        .asked()
        .iter()
        .filter(|path| *path == "/article/calm")
        .count();
    assert_eq!(fetched, 1, "a page read is not fetched again");
    let unknown = "00000000-0000-7000-8000-00000000dead";
    let gone: Value = ts
        .client
        .post(&snapshots, &json!({"itemIds": [unknown]}))
        .await
        .ok_json();
    assert_eq!(gone["missed"], json!([{"itemId": unknown, "code": "gone"}]));
    let six: Vec<String> = (0..6).map(|_| id.clone()).collect();
    ts.client
        .post(&snapshots, &json!({"itemIds": six}))
        .await
        .check_status(StatusCode::BAD_REQUEST);
    ts.teardown().await;
}

const TAKEOUT: &str = r#"{"type":"FeatureCollection","features":[
  {"type":"Feature","geometry":{"type":"Point","coordinates":[126.9780,37.5665]},
   "properties":{"google_maps_url":"http://maps.google.com/?cid=1",
     "location":{"name":"Seoul City Hall","address":"110 Sejong-daero","country_code":"KR"}}},
  {"type":"Feature","geometry":{"type":"Point","coordinates":[139.7671,35.6812]},
   "properties":{"location":{"name":"Tokyo Station"}}},
  {"type":"Feature","geometry":{"type":"Point","coordinates":[0,0]},
   "properties":{"google_maps_url":"https://maps.google.com/?cid=3","location":{"name":"Unknown spot"}}}
]}"#;

#[tokio::test]
async fn saved_places_land_on_the_map_once_whether_shared_or_personal() {
    let ts = Setup::native().start().await.init_basic().await;
    let path = (TEST_WS, "/catalogs/import-places");
    let first: Value = import(
        &ts.client,
        path,
        ("Saved Places.json", TAKEOUT.into()),
        &[("category", "dining")],
    )
    .await
    .ok_json();
    assert_eq!(first["catalog"]["title"], "Saved Places");
    assert_eq!(first["catalog"]["category"], "dining");
    assert_eq!(
        (first["catalogCreated"].as_bool(), first["added"].as_u64()),
        (Some(true), Some(3))
    );
    assert_eq!(
        (first["placed"].as_u64(), &first["catalog"]["placedCount"]),
        (Some(2), &Value::from(2)),
        "two of them have a spot"
    );
    let again: Value = import(&ts.client, path, ("Saved Places.json", TAKEOUT.into()), &[])
        .await
        .ok_json();
    assert_eq!(
        (
            again["catalogCreated"].as_bool(),
            again["added"].as_u64(),
            again["placed"].as_u64(),
            again["existing"].as_u64()
        ),
        (Some(false), Some(0), Some(0), Some(3))
    );
    let catalog_id = first["catalog"]["id"].as_str().expect("an id");
    let list = "Title,Note,URL,Tags,Comment\n\
        Cafe Onion,bread,\"https://www.google.com/maps/place/Cafe+Onion/@37.5445,127.056,17z\",cafe,\n";
    let into: Value = import(
        &ts.client,
        path,
        ("가고 싶은 곳.csv", list.into()),
        &[("catalogId", catalog_id)],
    )
    .await
    .ok_json();
    assert_eq!(
        (into["catalog"]["id"].as_str(), into["added"].as_u64()),
        (Some(catalog_id), Some(1))
    );
    let placed: Value = ts
        .client
        .get(&format!(
            "{TEST_WS}/catalog-entries?hasLocation=true&limit=100"
        ))
        .await
        .ok_json();
    let mut spots: Vec<(String, f64, f64)> = placed["entries"]
        .as_array()
        .expect("entries")
        .iter()
        .map(|entry| {
            (
                entry["title"].as_str().unwrap_or_default().to_owned(),
                entry["lat"].as_f64().unwrap_or_default(),
                entry["lng"].as_f64().unwrap_or_default(),
            )
        })
        .collect();
    spots.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(spots.len(), 3, "{placed}");
    assert_eq!(
        spots[1],
        ("Seoul City Hall".to_owned(), 37.5665, 126.978),
        "[lng, lat] read as lat, lng"
    );

    let (_, own) = workspaces_and_own(&ts.client).await;
    let own_path = format!("/w/{}", own.id);
    let personal: Value = import(
        &ts.client,
        (&own_path, "/catalogs/import-places"),
        ("Saved Places.json", TAKEOUT.into()),
        &[],
    )
    .await
    .ok_json();
    assert_eq!(
        personal["added"], 3,
        "a personal space keeps its places too"
    );
    import(
        &ts.client,
        (&own_path, "/reader/import-opml"),
        ("f.opml", opml("")),
        &[],
    )
    .await
    .check_status(StatusCode::NOT_FOUND);
    ts.teardown().await;
}

#[tokio::test]
async fn an_import_past_its_bounds_is_refused_before_it_is_kept() {
    let ts = Setup::native().start().await.init_basic().await;
    let path = (TEST_WS, "/reader/import-opml");
    let large = vec![b' '; 4 * 1024 * 1024 + 1];
    import(&ts.client, path, ("big.opml", large), &[])
        .await
        .check_status(StatusCode::PAYLOAD_TOO_LARGE);
    for (to, name) in [
        ("/reader/import-bookmarks", "big.html"),
        ("/catalogs/import-places", "big.json"),
    ] {
        let large = vec![b' '; 16 * 1024 * 1024 + 1];
        let refused = import(&ts.client, (TEST_WS, to), (name, large), &[]).await;
        refused.check_status(StatusCode::PAYLOAD_TOO_LARGE);
        assert_eq!(refused.error_reason(), "file_too_large", "{to}");
    }
    let long = "x".repeat(1025);
    import(
        &ts.client,
        (TEST_WS, "/catalogs/import-places"),
        ("x.csv", b"Title\nx\n".to_vec()),
        &[("catalogId", long.as_str())],
    )
    .await
    .check_status(StatusCode::BAD_REQUEST);
    import(
        &ts.client,
        (TEST_WS, "/reader/import-bookmarks"),
        (
            "feeds.html",
            opml("<outline xmlUrl=\"https://example.com/f\"/>"),
        ),
        &[],
    )
    .await
    .check_status(StatusCode::UNPROCESSABLE_ENTITY);
    let parts: Vec<(&str, &str)> = (0..8).map(|_| ("extra", "x")).collect();
    import(&ts.client, path, ("f.opml", opml("")), &parts)
        .await
        .check_status(StatusCode::BAD_REQUEST);
    let empty = Form::new().text("note", "no file");
    let request = ts.client.request(
        reqwest::Method::POST,
        &format!("{TEST_WS}/reader/import-opml"),
    );
    Client::send(request.multipart(empty))
        .await
        .check_status(StatusCode::BAD_REQUEST);
    import(
        &ts.client,
        (TEST_WS, "/catalogs/import-places"),
        ("x.csv", b"Title\nx\n".to_vec()),
        &[("category", "nope")],
    )
    .await
    .check_status(StatusCode::BAD_REQUEST);
    let deep = format!("{{\"features\":{}{}}}", "[".repeat(64), "]".repeat(64));
    import(
        &ts.client,
        (TEST_WS, "/catalogs/import-places"),
        ("deep.json", deep.into()),
        &[],
    )
    .await
    .check_status(StatusCode::UNPROCESSABLE_ENTITY);
    ts.teardown().await;
}

#[tokio::test]
async fn what_an_import_made_stays_through_the_trash_and_back() {
    let ts = Setup::native().start().await.init_basic().await;
    let feeds = opml("<outline xmlUrl=\"https://example.com/feed.xml\"/>");
    import(
        &ts.client,
        (TEST_WS, "/reader/import-opml"),
        ("f.opml", feeds),
        &[],
    )
    .await
    .check_ok();
    import(
        &ts.client,
        (TEST_WS, "/reader/import-bookmarks"),
        ("b.html", BROWSER.into()),
        &[],
    )
    .await
    .check_ok();
    let places: Value = import(
        &ts.client,
        (TEST_WS, "/catalogs/import-places"),
        ("Saved Places.json", TAKEOUT.into()),
        &[],
    )
    .await
    .ok_json();
    let catalog_id = places["catalog"]["id"].as_str().expect("an id").to_owned();
    let (workspaces, _) = workspaces_and_own(&ts.client).await;
    let org = &workspaces
        .iter()
        .find(|workspace| workspace.id == TEST_WORKSPACE_ID)
        .expect("the test workspace")
        .org_id;
    ts.client
        .delete(&format!("/org/{org}/workspaces/{TEST_WORKSPACE_ID}"))
        .await
        .check_no_content();
    ts.client
        .get(&format!("{TEST_WS}/reader/feeds"))
        .await
        .check_status(StatusCode::NOT_FOUND);
    ts.client
        .post_empty(&format!(
            "/org/{org}/workspaces/{TEST_WORKSPACE_ID}/restore"
        ))
        .await
        .check_ok();
    let list: Value = ts
        .client
        .get(&format!("{TEST_WS}/reader/feeds"))
        .await
        .ok_json();
    assert_eq!(list["feeds"].as_array().map(Vec::len), Some(1), "{list}");
    assert_eq!(items(&ts.client, TEST_WS).await.len(), 1);
    let catalogs: Vec<Value> = ts
        .client
        .get(&format!("{TEST_WS}/catalogs"))
        .await
        .ok_json();
    let catalog = catalogs
        .iter()
        .find(|catalog| catalog["id"] == catalog_id.as_str())
        .expect("the catalog is listed");
    assert_eq!(
        (
            catalog["entryCount"].as_u64(),
            catalog["placedCount"].as_u64()
        ),
        (Some(3), Some(2))
    );
    ts.teardown().await;
}

#[tokio::test]
async fn an_imported_feed_is_sent_nothing_until_its_first_refresh() {
    let (ts, site) = with_a_site().await;
    let file = opml(&format!(
        "<outline text=\"Site\" xmlUrl=\"{}\"/>",
        site.at("/feed.xml")
    ));
    let answer: Value = import(
        &ts.client,
        (TEST_WS, "/reader/import-opml"),
        ("f.opml", file),
        &[],
    )
    .await
    .ok_json();
    assert_eq!(answer["added"], 1, "a feed that would answer: {answer}");
    assert!(site.asked().is_empty(), "{:?}", site.asked());
    ts.client
        .post(&format!("{TEST_WS}/reader/refresh"), &json!({}))
        .await
        .check_ok();
    assert_eq!(site.asked(), ["/feed.xml"], "read at its first refresh");
    ts.teardown().await;
}

#[tokio::test]
async fn an_import_of_a_user_running_one_is_refused_before_its_file_is_read() {
    let ts = Setup::native().start().await.init_basic().await;
    let me = ts.client.me().await;
    let running = ts.app.start_import(&me.id).expect("a place");
    for (to, name, bytes) in [
        ("/reader/import-opml", "f.opml", opml("")),
        ("/reader/import-bookmarks", "b.html", BROWSER.into()),
        ("/catalogs/import-places", "p.json", TAKEOUT.into()),
    ] {
        let refused = import(&ts.client, (TEST_WS, to), (name, bytes), &[]).await;
        refused.check_status(StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(refused.error_reason(), "import_running", "{to}");
    }
    drop(running);
    import(
        &ts.client,
        (TEST_WS, "/reader/import-opml"),
        ("f.opml", opml("")),
        &[],
    )
    .await
    .check_ok();
    ts.teardown().await;
}

/// An import refused before its file is read asks a client that waits to be told it may
/// send it (`Expect: 100-continue`) for nothing: it is answered at once, and no part of
/// the body is read to be thrown away, for a user running one as for a file that says
/// it is past its bound. The bound on a form's headers (`bounded_form`) reads it no
/// sooner.
#[tokio::test]
async fn an_import_refused_unread_asks_a_waiting_client_for_nothing() {
    let ts = Setup::native().start().await.init_basic().await;
    let me = ts.client.me().await;
    let imports = [
        ("/reader/import-opml", 4 << 20),
        ("/reader/import-bookmarks", 16 << 20),
        ("/catalogs/import-places", 16 << 20),
    ];
    let running = ts.app.start_import(&me.id).expect("a place");
    for (to, _) in imports {
        let path = format!("{TEST_WS}{to}");
        let first = first_answer_to_a_waiting_form(&ts, &Method::POST, &path, BOUNDARY, 512).await;
        assert!(first.starts_with("HTTP/1.1 429"), "{to}: {first}");
    }
    drop(running);
    for (to, max_bytes) in imports {
        let path = format!("{TEST_WS}{to}");
        let past = max_bytes + (64 << 10) + 1;
        let first = first_answer_to_a_waiting_form(&ts, &Method::POST, &path, BOUNDARY, past).await;
        assert!(first.starts_with("HTTP/1.1 413"), "{to}: {first}");
    }
    ts.teardown().await;
}

#[tokio::test]
async fn snapshots_past_the_fetches_a_user_may_ask_for_are_not_tried() {
    let (ts, site) = with_a_site().await;
    let rows = (0..14).fold(String::from("url\n"), |mut all, n| {
        all.push_str(&site.at(&format!("/missing/{n}")));
        all.push('\n');
        all
    });
    let path = (TEST_WS, "/reader/import-bookmarks");
    let imported: Value = import(&ts.client, path, ("gone.csv", rows.into()), &[])
        .await
        .ok_json();
    assert_eq!(imported["added"], 14, "{imported}");
    let ids: Vec<String> = items(&ts.client, TEST_WS)
        .await
        .iter()
        .map(|item| item["id"].as_str().expect("an id").to_owned())
        .collect();
    let snapshots = format!("{TEST_WS}/reader/import-bookmarks/snapshots");
    // The allowance is ten at once, and one more each two seconds.
    for some in [&ids[0..5], &ids[5..9]] {
        let read: Value = ts
            .client
            .post(&snapshots, &json!({"itemIds": some}))
            .await
            .ok_json();
        assert_eq!(read["missed"].as_array().map(Vec::len), Some(some.len()));
    }
    let late: Value = ts
        .client
        .post(&snapshots, &json!({"itemIds": &ids[9..14]}))
        .await
        .ok_json();
    let busy: Vec<&str> = late["missed"]
        .as_array()
        .expect("missed")
        .iter()
        .filter(|one| one["code"] == "busy")
        .map(|one| one["itemId"].as_str().expect("an id"))
        .collect();
    assert!((1..=4).contains(&busy.len()), "{late}");
    let tried = site.asked().len();
    assert_eq!(
        tried,
        14 - busy.len(),
        "a page past the allowance is not fetched"
    );
    for item in late["items"].as_array().expect("items") {
        assert_eq!(item["canonicalUrl"], "", "answered as it was: {item}");
    }
    ts.teardown().await;
}

#[tokio::test]
async fn a_place_past_a_full_catalog_named_twice_is_past_it_twice() {
    let ts = Setup::native().start().await.init_basic().await;
    let path = (TEST_WS, "/catalogs/import-places");
    let list = |from: usize| {
        (from..from + 5_000).fold(String::from("Title,URL\n"), |mut all, n| {
            writeln!(all, "Place {n},").expect("a String takes any text");
            all
        })
    };
    let first: Value = import(&ts.client, path, ("Full.csv", list(0).into()), &[])
        .await
        .ok_json();
    let catalog = first["catalog"]["id"].as_str().expect("its id").to_owned();
    let into = [("catalogId", catalog.as_str())];
    let second: Value = import(&ts.client, path, ("Full.csv", list(5_000).into()), &into)
        .await
        .ok_json();
    assert_eq!(
        second["added"], 5_000,
        "the catalog is full: {}",
        second["catalog"]
    );
    let twice = b"Title,URL\nOne more,\nOne more,\n".to_vec();
    let past: Value = import(&ts.client, path, ("Full.csv", twice), &into)
        .await
        .ok_json();
    assert_eq!(
        (
            past["added"].as_u64(),
            past["existing"].as_u64(),
            past["overLimit"].as_u64()
        ),
        (Some(0), Some(0), Some(2)),
        "never there, so never already there: {past}"
    );
    ts.teardown().await;
}

/// The boundary of the bodies built here by hand.
const BOUNDARY: &str = "----fvociColdStartBoundary";

/// The cold-start imports that take a file of a user's export, under the workspace.
const FILE_IMPORTS: [&str; 2] = ["/reader/import-bookmarks", "/catalogs/import-places"];

/// What stands before a file named `b.csv` in a body built by hand.
fn file_head() -> Bytes {
    Bytes::from(format!(
        "\r\n--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"file\"; \
         filename=\"b.csv\"\r\nContent-Type: text/csv\r\n\r\n"
    ))
}

/// A request to the import at `to` whose body, built by hand, is `body`, of no length
/// said beforehand.
fn by_hand(client: &Client, to: &str, body: Body) -> reqwest::RequestBuilder {
    client
        .request(Method::POST, &format!("{TEST_WS}{to}"))
        .header(
            "Content-Type",
            format!("multipart/form-data; boundary={BOUNDARY}"),
        )
        .body(body)
}

#[tokio::test]
async fn a_body_that_says_no_length_is_too_large_past_the_routes_limit() {
    let ts = Setup::native().start().await.init_basic().await;
    // What stands before the file counts toward the body's limit (16 MiB and 64 KiB): a
    // preamble, which is no part, and parts the import drops, each within the 16 KiB a
    // preamble or a part's head may take (`bounded_form`); the file stays within its own
    // 16 MiB.
    let body = || {
        let preamble = Bytes::from(vec![b'x'; 15 * 1024]);
        let dropped = Bytes::from(format!(
            "\r\n--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"pad\"\r\n\
             X-Pad: {}\r\n\r\n",
            "x".repeat(15 * 1024)
        ));
        let file = Bytes::from(vec![b'a'; 16 * 1024 * 1024 - 1024]);
        let tail = Bytes::from(format!("\r\n--{BOUNDARY}--\r\n"));
        let mut chunks = vec![preamble];
        chunks.extend(std::iter::repeat_n(dropped, 4));
        chunks.extend([file_head(), file, tail]);
        Body::wrap_stream(stream::iter(
            chunks.into_iter().map(Ok::<_, std::io::Error>),
        ))
    };
    for to in FILE_IMPORTS {
        let refused = Client::send(by_hand(&ts.client, to, body())).await;
        refused.check_status(StatusCode::PAYLOAD_TOO_LARGE);
        assert_eq!(refused.error_reason(), "file_too_large", "{to}");
    }
    ts.teardown().await;
}

/// A file still arriving holds its user's place and none of the server's: while one
/// trickles in, two other users' imports start, as many as the server runs at once.
#[tokio::test]
async fn a_file_still_arriving_holds_no_place_of_the_servers() {
    let ts = Setup::native().start().await.init_basic().await;
    let me = ts.client.me().await;
    for to in FILE_IMPORTS {
        let (sender, chunks) = mpsc::channel::<Result<Bytes, std::io::Error>>(1);
        let body = Body::wrap_stream(stream::unfold(chunks, |mut chunks| async move {
            chunks.recv().await.map(|chunk| (chunk, chunks))
        }));
        let arriving = tokio::spawn(Client::send(by_hand(&ts.client, to, body)));
        sender
            .send(Ok(file_head()))
            .await
            .expect("the head is sent");
        // The import has claimed the user's place once a place of theirs is refused; a
        // place taken here to see is given back at once.
        let deadline = Instant::now() + Duration::from_secs(10);
        while ts.app.start_import(&me.id).is_ok() {
            assert!(
                Instant::now() < deadline,
                "{to}: the user's place is claimed"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        // Both are held at once: the server runs two imports.
        let others = [new_id(), new_id()].map(|user| ts.app.start_import(&user));
        let started = others.each_ref().map(Result::is_ok);
        assert_eq!(started, [true, true], "{to}: the server's places are free");
        drop(others);
        // The body ends with its file unfinished: the import is refused and gives the
        // user's place back.
        drop(sender);
        let ended = arriving.await.expect("the request is answered");
        assert!(ended.status.is_client_error(), "{to}: {}", ended.status);
    }
    ts.teardown().await;
}
