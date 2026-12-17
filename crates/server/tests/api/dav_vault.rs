//! End-to-end integration tests for `/dav/vault/**`: bidirectional travel workflow across
//! Trip, Wiki (nested subpages + `[[links]]`), Journal, Board (preserving custom card
//! properties), Course, and `attachments/` (Korean + space filenames, bare image links,
//! duplicate disambiguation, in-place file versioning, `PROPFIND`/`HEAD`/`GET` parity,
//! and referenced-attachment delete protection).

use std::path::Path;

use fvoci_model::{Card, Container, ListedFile, Page, PageNode, TripSnapshot, Unit, UnitNode};
use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::common::{Setup, TEST_WORKSPACE_ID, TEST_WS, TestServer};
use crate::dav_client::issue_dav_token;
use crate::dav_vault_helpers::{
    check, enc, parse_propfind_entries, propfind, send, upload_via_rest_multipart,
};

#[tokio::test]
async fn vault_travel_trip_attachments_versioning_and_bidirectional_rest() {
    let ts = Setup::native().start().await.init_basic().await;
    let tok = issue_dav_token(
        &ts.client,
        json!({"name": "Vault Travel", "workspaceId": TEST_WORKSPACE_ID}),
    )
    .await
    .token;
    let base = format!("/dav/vault/w/{TEST_WORKSPACE_ID}");
    let trip: Container = ts
        .client
        .post(
            &format!("{TEST_WS}/trips"),
            &json!({"title": "Osaka Trip", "visibility": "private", "icon": "🗾"}),
        )
        .await
        .created_json();

    let (ticket_path, etag_v1) = upload_trip_attachments(&ts, &trip.id, &base, &tok).await;
    let (note_id, updated_at) =
        verify_trip_note_and_versioning(&ts, &trip.id, &base, &tok, &ticket_path, &etag_v1).await;
    verify_trip_rest_parity(&ts, &trip.id, &base, &tok, &note_id, updated_at).await;
    ts.teardown().await;
}

async fn upload_trip_attachments(
    ts: &TestServer,
    trip_id: &str,
    base: &str,
    tok: &str,
) -> (String, String) {
    let trip_seg = enc("Osaka Trip");
    let kr_path = format!("{base}/{trip_seg}/attachments/{}", enc("오사카 첫날.jpg"));
    let r_kr = send(ts, "PUT", &kr_path, tok, b"osaka-jpg-v1").await;
    assert_eq!(r_kr.status, StatusCode::CREATED, "Korean attachment PUT");
    assert!(r_kr.header("etag").is_some(), "Korean attachment ETag");

    let ticket_path = format!("{base}/{trip_seg}/attachments/ticket.png");
    let r_t1 = send(ts, "PUT", &ticket_path, tok, b"ticket-v1").await;
    assert_eq!(r_t1.status, StatusCode::CREATED, "ticket.png PUT");
    let etag_v1 = r_t1.header("etag").expect("ticket v1 etag").to_owned();

    // Duplicate photo.png uploads disambiguate to `photo (2).png`.
    upload_via_rest_multipart(ts, trip_id, "photo.png", b"photo-one").await;
    upload_via_rest_multipart(ts, trip_id, "photo.png", b"photo-two").await;

    let att_pf = propfind(ts, &format!("{base}/{trip_seg}/attachments/"), tok, "1").await;
    assert_eq!(att_pf.status, StatusCode::MULTI_STATUS, "attachments PF");
    let dup = parse_propfind_entries(&att_pf.text())
        .into_iter()
        .find(|e| e.href.ends_with(&enc("photo (2).png")))
        .expect("photo (2).png listed in attachments/");
    assert_eq!(
        dup.content_length,
        Some(u64::try_from(b"photo-two".len()).expect("len")),
        "duplicate photo (2).png length"
    );

    let get_kr = send(ts, "GET", &kr_path, tok, &[]).await;
    assert_eq!(get_kr.status, StatusCode::OK, "Korean attachment GET");
    assert_eq!(get_kr.body, b"osaka-jpg-v1", "Korean attachment bytes");
    assert_eq!(
        get_kr.header("content-security-policy"),
        Some("sandbox; frame-ancestors 'none'"),
        "attachment CSP sandbox"
    );
    assert_eq!(
        get_kr.header("x-content-type-options"),
        Some("nosniff"),
        "attachment nosniff"
    );
    (ticket_path, etag_v1)
}

async fn verify_trip_note_and_versioning(
    ts: &TestServer,
    trip_id: &str,
    base: &str,
    tok: &str,
    ticket_path: &str,
    etag_v1: &str,
) -> (String, i64) {
    let trip_seg = enc("Osaka Trip");
    let note_path = format!("{base}/{trip_seg}/2026-12-18-Osaka-Day-1.md");
    let md = concat!(
        "---\ntitle: \"Osaka Day 1\"\nsection: day\ndayDate: 2026-12-18\n---\n",
        "Arrive at KIX.\n\n![오사카](<attachments/오사카 첫날.jpg>)\n\n",
        "![티켓](ticket.png)\n\n[둘째사진](<attachments/photo (2).png>)\n",
    );
    check(
        ts,
        "PUT",
        &note_path,
        tok,
        md.as_bytes(),
        StatusCode::CREATED,
    )
    .await;

    let snap: TripSnapshot = ts
        .client
        .get(&format!("{TEST_WS}/trips/{trip_id}"))
        .await
        .ok_json();
    let note = snap
        .notes
        .iter()
        .find(|n| n.title == "Osaka Day 1")
        .expect("trip note");
    assert_eq!(note.day_date.as_deref(), Some("2026-12-18"), "trip dayDate");
    let body_json = serde_json::to_string(&note.body).expect("body json");
    assert!(body_json.contains("\"type\":\"image\""), "{body_json}");
    assert!(body_json.contains("\"type\":\"file\""), "{body_json}");

    // In-place overwrite increments file_versions while preserving fileId.
    let files: Vec<ListedFile> = ts
        .client
        .get(&format!("{TEST_WS}/containers/{trip_id}/files"))
        .await
        .ok_json();
    let ticket_id = &files
        .iter()
        .find(|f| f.name == "ticket.png")
        .expect("ticket")
        .file_id;
    let r_t2 = send(ts, "PUT", ticket_path, tok, b"ticket-updated-v2-bytes").await;
    assert_eq!(r_t2.status, StatusCode::NO_CONTENT, "in-place PUT v2");
    let etag_v2 = r_t2.header("etag").expect("ticket v2 ETag present");
    assert_ne!(etag_v2, etag_v1, "v2 ETag changed");
    let versions: Vec<Value> = ts
        .client
        .get(&format!(
            "{TEST_WS}/containers/{trip_id}/files/{ticket_id}/versions"
        ))
        .await
        .ok_json();
    assert_eq!(versions.len(), 2, "two file versions");
    assert!(
        versions
            .iter()
            .any(|v| v["version"] == 2 && v["isCurrent"] == true),
        "expected version 2 current in {versions:?}"
    );
    assert_eq!(
        send(ts, "GET", ticket_path, tok, &[]).await.body,
        b"ticket-updated-v2-bytes",
        "v2 attachment bytes"
    );

    // Referenced attachment DELETE -> 409; unreferenced -> 204 and then 404.
    check(ts, "DELETE", ticket_path, tok, &[], StatusCode::CONFLICT).await;
    let unused = format!("{base}/{trip_seg}/attachments/unused.png");
    check(
        ts,
        "PUT",
        &unused,
        tok,
        b"unused-bytes",
        StatusCode::CREATED,
    )
    .await;
    check(ts, "DELETE", &unused, tok, &[], StatusCode::NO_CONTENT).await;
    check(ts, "GET", &unused, tok, &[], StatusCode::NOT_FOUND).await;
    (note.id.clone(), note.updated_at)
}

async fn verify_trip_rest_parity(
    ts: &TestServer,
    trip_id: &str,
    base: &str,
    tok: &str,
    note_id: &str,
    updated_at: i64,
) {
    let trip_seg = enc("Osaka Trip");
    ts.client
        .patch(
            &format!("{TEST_WS}/trips/{trip_id}/notes/{note_id}"),
            &json!({
                "readAt": updated_at,
                "body": {"type": "doc", "content": [
                    {"type": "paragraph", "content": [{"type": "text", "text": "Edited from REST API"}]}
                ]}
            }),
        )
        .await
        .check_ok();
    let pf = propfind(ts, &format!("{base}/{trip_seg}/"), tok, "1").await;
    let want_name = enc("2026-12-18-Osaka Day 1.md");
    let entry = parse_propfind_entries(&pf.text())
        .into_iter()
        .find(|e| e.href.ends_with(&want_name))
        .expect("canonical trip note");
    let head = send(ts, "HEAD", &entry.href, tok, &[]).await;
    let get = send(ts, "GET", &entry.href, tok, &[]).await;
    assert_eq!(head.status, StatusCode::OK, "trip note HEAD");
    assert_eq!(get.status, StatusCode::OK, "trip note GET");
    assert_eq!(
        entry.content_length,
        Some(u64::try_from(get.body.len()).expect("len")),
        "PROPFIND vs GET Content-Length"
    );
    assert_eq!(
        head.header("content-length"),
        Some(get.body.len().to_string().as_str()),
        "HEAD vs GET Content-Length"
    );
    let get_etag = get.header("etag").expect("GET ETag present");
    assert_eq!(
        entry.etag.as_deref(),
        Some(get_etag),
        "PROPFIND vs GET ETag"
    );
    assert_eq!(head.header("etag"), Some(get_etag), "HEAD vs GET ETag");
    assert!(
        get.text().contains("Edited from REST API"),
        "REST edit reflected in WebDAV GET"
    );
}

#[tokio::test]
async fn vault_wiki_journal_board_properties_and_course_roundtrip() {
    let ts = Setup::native().start().await.init_basic().await;
    let tok = issue_dav_token(
        &ts.client,
        json!({"name": "Vault All Kinds", "workspaceId": TEST_WORKSPACE_ID}),
    )
    .await
    .token;
    let base = format!("/dav/vault/w/{TEST_WORKSPACE_ID}");

    verify_wiki_nested_and_links(&ts, &base, &tok).await;
    verify_journal_roundtrip(&ts, &base, &tok).await;
    verify_board_preserves_custom_properties(&ts, &base, &tok).await;
    verify_course_chapters_and_units(&ts, &base, &tok).await;
    ts.teardown().await;
}

async fn verify_wiki_nested_and_links(ts: &TestServer, base: &str, tok: &str) {
    let wiki_root = format!("{base}/TravelWiki");
    check(ts, "MKCOL", &wiki_root, tok, &[], StatusCode::CREATED).await;
    check(
        ts,
        "MKCOL",
        &wiki_root,
        tok,
        &[],
        StatusCode::METHOD_NOT_ALLOWED,
    )
    .await;
    check(
        ts,
        "MKCOL",
        &format!("{wiki_root}/Guide"),
        tok,
        &[],
        StatusCode::CREATED,
    )
    .await;
    let intro_md = b"---\ntitle: \"Intro\"\ntags:\n  - travel\n---\nWelcome to Japan.\n";
    check(
        ts,
        "PUT",
        &format!("{wiki_root}/Guide/Intro.md"),
        tok,
        intro_md,
        StatusCode::CREATED,
    )
    .await;
    let home_md = b"See [[Guide/Intro|Start Here]] for details.\n";
    check(
        ts,
        "PUT",
        &format!("{wiki_root}/Home.md"),
        tok,
        home_md,
        StatusCode::CREATED,
    )
    .await;

    let wikis: Vec<Container> = ts.client.get(&format!("{TEST_WS}/wikis")).await.ok_json();
    let wiki = wikis
        .iter()
        .find(|c| c.title == "TravelWiki")
        .expect("wiki");
    let tree: Vec<PageNode> = ts
        .client
        .get(&format!("{TEST_WS}/wikis/{}/pages", wiki.id))
        .await
        .ok_json();
    let guide = tree.iter().find(|p| p.title == "Guide").expect("Guide");
    let intro = tree.iter().find(|p| p.title == "Intro").expect("Intro");
    let home_node = tree.iter().find(|p| p.title == "Home").expect("Home");
    assert_eq!(intro.parent_id, guide.id, "Intro nested under Guide");

    let home: Page = ts
        .client
        .get(&format!(
            "{TEST_WS}/wikis/{}/pages/{}",
            wiki.id, home_node.id
        ))
        .await
        .ok_json();
    let home_json = serde_json::to_string(&home.body).expect("home body");
    assert!(home_json.contains("\"type\":\"reference\""), "{home_json}");
    assert!(home_json.contains(&intro.id), "{home_json}");
    let get_home = send(ts, "GET", &format!("{wiki_root}/Home.md"), tok, &[]).await;
    assert!(
        get_home.text().contains("[[Guide/Intro]]"),
        "GET Home.md renders vault wikilink"
    );
}

async fn verify_journal_roundtrip(ts: &TestServer, base: &str, tok: &str) {
    let journal: Container = ts
        .client
        .post(
            &format!("{TEST_WS}/journals"),
            &json!({"title": "Trip Log", "visibility": "private"}),
        )
        .await
        .created_json();
    let path = format!("{base}/{}/2026-12-18-0930-Coffee.md", enc("Trip Log"));
    let md = b"---\ntitle: \"Morning Coffee\"\nrecordedAt: 2026-12-18T09:30:00Z\ntags:\n  - kyoto\n---\nGreat drip coffee.\n";
    check(ts, "PUT", &path, tok, md, StatusCode::CREATED).await;

    let list: Value = ts
        .client
        .get(&format!("{TEST_WS}/journals/{}/entries", journal.id))
        .await
        .value();
    let entries = list["entries"].as_array().expect("entries array");
    assert_eq!(entries.len(), 1, "one journal entry");
    assert_eq!(entries[0]["title"], "Morning Coffee", "journal title");
    assert_eq!(entries[0]["tags"], json!(["kyoto"]), "journal tags");

    let entry_id = entries[0]["id"].as_str().expect("id");
    let updated_at = entries[0]["updatedAt"].as_i64().expect("updatedAt");
    ts.client
        .patch(
            &format!("{TEST_WS}/journals/{}/entries/{entry_id}", journal.id),
            &json!({
                "readAt": updated_at,
                "body": {"type": "doc", "content": [
                    {"type": "paragraph", "content": [{"type": "text", "text": "Second cup of matcha."}]}
                ]}
            }),
        )
        .await
        .check_ok();
    let pf = propfind(ts, &format!("{base}/{}/", enc("Trip Log")), tok, "1").await;
    let entry = parse_propfind_entries(&pf.text())
        .into_iter()
        .find(|e| {
            Path::new(&e.href)
                .extension()
                .is_some_and(|x| x.eq_ignore_ascii_case("md"))
        })
        .expect("journal .md");
    assert!(
        send(ts, "GET", &entry.href, tok, &[])
            .await
            .text()
            .contains("Second cup of matcha."),
        "journal REST edit reflected in WebDAV GET"
    );
}

async fn verify_board_preserves_custom_properties(ts: &TestServer, base: &str, tok: &str) {
    let board: Container = ts
        .client
        .post(
            &format!("{TEST_WS}/boards"),
            &json!({
                "title": "Packing Board",
                "visibility": "private",
                "cardProperties": [{"id": "prop_priority", "name": "Priority", "type": "text", "options": []}]
            }),
        )
        .await
        .created_json();
    let card: Card = ts
        .client
        .post(
            &format!("{TEST_WS}/boards/{}/cards", board.id),
            &json!({"title": "Pack Passport", "properties": {"prop_priority": "CRITICAL"}}),
        )
        .await
        .created_json();
    let card_path = format!(
        "{base}/{}/{}.md",
        enc("Packing Board"),
        enc(&format!("{}-Pack Passport", card.number.unwrap_or(1)))
    );
    check(ts, "GET", &card_path, tok, &[], StatusCode::OK).await;
    let updated = b"---\ntitle: \"Pack Passport & JR Pass\"\n---\nDouble-check expiration date.\n";
    check(ts, "PUT", &card_path, tok, updated, StatusCode::NO_CONTENT).await;
    let reloaded: Card = ts
        .client
        .get(&format!("{TEST_WS}/cards/{}", card.id))
        .await
        .ok_json();
    assert_eq!(reloaded.title, "Pack Passport & JR Pass", "card title");
    assert_eq!(
        reloaded
            .properties
            .get("prop_priority")
            .and_then(Value::as_str),
        Some("CRITICAL"),
        "board custom properties preserved on Markdown PUT"
    );
    assert!(
        serde_json::to_string(&reloaded.body)
            .expect("body")
            .contains("Double-check expiration date."),
        "card body updated"
    );
}

async fn verify_course_chapters_and_units(ts: &TestServer, base: &str, tok: &str) {
    let course: Container = ts
        .client
        .post(
            &format!("{TEST_WS}/courses"),
            &json!({"title": "Japanese 101", "visibility": "private"}),
        )
        .await
        .created_json();
    let ch_path = format!("{base}/{}/{}", enc("Japanese 101"), enc("Chapter 1"));
    check(ts, "MKCOL", &ch_path, tok, &[], StatusCode::CREATED).await;
    let unit_path = format!("{ch_path}/{}", enc("Lesson 1.md"));
    let md = b"---\ntitle: \"Hiragana\"\nscheduledDate: 2026-12-20\namount: 45\namountUnit: minutes\n---\nPractice vowels.\n";
    check(ts, "PUT", &unit_path, tok, md, StatusCode::CREATED).await;
    let nodes: Vec<UnitNode> = ts
        .client
        .get(&format!("{TEST_WS}/courses/{}/units", course.id))
        .await
        .ok_json();
    let ch = nodes
        .iter()
        .find(|n| n.title == "Chapter 1")
        .expect("chapter");
    let u_node = nodes.iter().find(|n| n.title == "Hiragana").expect("unit");
    assert_eq!(u_node.parent_id, ch.id, "unit parent chapter");
    assert_eq!(
        u_node.scheduled_date.as_deref(),
        Some("2026-12-20"),
        "unit scheduledDate"
    );
    assert_eq!(u_node.amount, Some(45), "unit amount");
    let unit: Unit = ts
        .client
        .get(&format!(
            "{TEST_WS}/courses/{}/units/{}",
            course.id, u_node.id
        ))
        .await
        .ok_json();
    assert!(
        serde_json::to_string(&unit.body)
            .expect("unit body")
            .contains("Practice vowels."),
        "unit body updated"
    );
}
