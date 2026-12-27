//! End-to-end Wave 25B integration tests: DAV/Zotero ingestion, Korean/multilingual PG18
//! search, negation prefixes, NFC snippets, bounded page reads, hostile inputs, private-by-
//! default visibility, and `Bearer fvoci_dav_` (`library_sync`) auth.

mod bounds;
mod citations;
mod cite;
mod export_scale;
pub(crate) mod fixtures;
mod office;
mod remote_items;
mod review_fixes;
mod similar;
mod workspace_search;

use encoding_rs::EUC_KR;
use fvoci_model::paper::{IngestStatus, SkipReason};
use fvoci_model::{ContainerMember, ContainerRole, ContainerVisibility, WorkspaceRole};
use reqwest::StatusCode;
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use crate::common::{ROOT_WORKSPACE_ID, Setup, TEST_WORKSPACE_ID, TEST_WS, TestServer};
use crate::dav_client::{dav_send, issue_dav_token};
use crate::mcp::{agent_of, called, refused, request, send};
use fixtures::{
    build_encrypted_pdf, build_raw_name_zip, build_scanned_no_text_pdf, build_symlink_zip,
    build_unicode_pdf, build_zip, build_zip_bomb, zotero_zb64_name,
};

pub(crate) async fn dav_put_ok(ts: &TestServer, token: &str, path: &str, body: Vec<u8>, ct: &str) {
    let resp = dav_send(
        &ts.base_url,
        "PUT",
        path,
        Some(token),
        &[("content-type", ct)],
        body,
    )
    .await;
    assert!(
        resp.status == StatusCode::CREATED || resp.status == StatusCode::NO_CONTENT,
        "PUT {path} failed with {}: {}",
        resp.status,
        String::from_utf8_lossy(&resp.body)
    );
}

pub(super) async fn bearer_post(
    ts: &TestServer,
    token: &str,
    path: &str,
    body: &Value,
) -> (StatusCode, Value) {
    let resp = reqwest::Client::new()
        .post(format!("{}/api/v1{path}", ts.base_url))
        .bearer_auth(token)
        .json(body)
        .send()
        .await
        .expect("bearer post");
    let status = resp.status();
    let val = resp.json::<Value>().await.unwrap_or(Value::Null);
    (status, val)
}

pub(super) async fn drain_dav_nodes(ts: &TestServer, org_id: &str, node_ids: &[String]) {
    let org_store = ts.app.store().for_org(org_id).expect("org store");
    for _ in 0..200 {
        let _ = fvoci_server::app::tend_paper_ingest(&ts.app, &CancellationToken::new()).await;
        let mut all_settled = true;
        for id in node_ids {
            let status = org_store
                .get_library_ingest_info(id)
                .await
                .expect("ingest info")
                .status;
            if matches!(status, IngestStatus::Pending | IngestStatus::Running) {
                all_settled = false;
                break;
            }
        }
        if all_settled {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    panic!("paper ingest jobs did not settle for nodes {node_ids:?}");
}

pub(super) async fn drain_personal_files(
    ts: &TestServer,
    org_id: &str,
    user_id: &str,
    names: &[&str],
) {
    let org_store = ts.app.store().for_org(org_id).expect("org store");
    let root = org_store
        .ensure_personal_root(user_id)
        .await
        .expect("personal root");
    let mut ids = Vec::with_capacity(names.len());
    for name in names {
        let node = org_store
            .resolve_dav_path(&root.id, &[name])
            .await
            .expect("lookup")
            .target
            .unwrap_or_else(|| panic!("missing personal DAV node {name}"));
        ids.push(node.id);
    }
    drain_dav_nodes(ts, org_id, &ids).await;
}

async fn upload_korean_and_zotero_corpus(ts: &TestServer, token: &str) {
    let pdf_korean = build_unicode_pdf(&[
        "비공개 논문 검토 보고서 요약",
        "인공지능 자연어 처리 핵심 실험 결과",
        "PostgreSQL 18 기반 논문 검색 아키텍처",
    ]);
    let pdf_plain = build_unicode_pdf(&["공개 문서 일반 안내서"]);
    dav_put_ok(
        ts,
        token,
        "/dav/personal/korean-rag.pdf",
        pdf_korean,
        "application/pdf",
    )
    .await;
    dav_put_ok(
        ts,
        token,
        "/dav/personal/plain-public.pdf",
        pdf_plain,
        "application/pdf",
    )
    .await;

    let zotero_pdf = build_unicode_pdf(&["협력사는 계약 조항을 분석한다"]);
    let zb64_name = zotero_zb64_name("한국어_논문.pdf");
    let zotero_zip = build_zip(&[
        ("._junk.pdf", b"not a pdf"),
        (".DS_Store", b"junk"),
        ("__MACOSX/hidden.pdf", b"junk"),
        (".zotero-ft-info", b"meta"),
        (&zb64_name, &zotero_pdf),
    ]);
    let prop_xml =
        b"<properties version=\"1\"><mtime>1700000000000</mtime><hash>abc123</hash></properties>"
            .to_vec();
    dav_put_ok(
        ts,
        token,
        "/dav/personal/ABCD2345.prop",
        prop_xml,
        "application/xml",
    )
    .await;
    dav_put_ok(
        ts,
        token,
        "/dav/personal/ABCD2345.zip",
        zotero_zip,
        "application/zip",
    )
    .await;

    let (cp949_bytes, _, _) = EUC_KR.encode("한글논문.pdf");
    let cp949_zip = build_raw_name_zip(
        &cp949_bytes,
        &build_unicode_pdf(&["전통 한국어 형태소 색인 테스트"]),
    );
    dav_put_ok(
        ts,
        token,
        "/dav/personal/EFGH6789.zip",
        cp949_zip,
        "application/zip",
    )
    .await;
}

async fn resolve_test_org_id(ts: &TestServer) -> (String, String) {
    let alice_id = ts.client.me().await.id;
    let org_id = ts
        .app
        .store()
        .resolve_workspace(&alice_id, TEST_WORKSPACE_ID)
        .await
        .expect("ws")
        .expect("ws")
        .org_id;
    (alice_id, org_id)
}

async fn assert_bounded_pages_and_mcp(ts: &TestServer, dav_id: &str) {
    let pages: Value = ts
        .client
        .get(&format!(
            "{TEST_WS}/library/pages?davNodeId={dav_id}&fromPage=1&toPage=3"
        ))
        .await
        .ok_json();
    assert_eq!(pages["pages"].as_array().map(Vec::len), Some(3), "{pages}");
    ts.client
        .get(&format!(
            "{TEST_WS}/library/pages?davNodeId={dav_id}&fromPage=1&toPage=12"
        ))
        .await
        .check_bad_request();

    let agent = agent_of(ts, &ts.client, "read", &[TEST_WORKSPACE_ID]).await;
    let mcp_hits = called(
        &agent,
        "paper_search",
        &json!({"workspaceId": TEST_WORKSPACE_ID, "query": "아키텍처"}),
    )
    .await;
    assert_eq!(mcp_hits["hits"][0]["pageNumber"], 3, "{mcp_hits}");
    let mcp_pages = called(
        &agent,
        "paper_read_pages",
        &json!({"workspaceId": TEST_WORKSPACE_ID, "davNodeId": dav_id, "fromPage": 2, "toPage": 3}),
    )
    .await;
    assert_eq!(
        mcp_pages["pages"].as_array().map(Vec::len),
        Some(2),
        "{mcp_pages}"
    );
    let too_many: Value = send(
        &agent,
        &request(
            "tools/call",
            &json!({"name": "paper_read_pages", "arguments": {"workspaceId": TEST_WORKSPACE_ID, "davNodeId": dav_id, "fromPage": 1, "toPage": 11}}),
        ),
    )
    .await
    .ok_json();
    assert_eq!(too_many["error"]["code"], -32602, "{too_many}");
}

#[tokio::test]
async fn dav_and_zotero_ingest_search_snippets_pages_and_purge() {
    let ts = Setup::native().start().await.init_basic().await;
    let (alice_id, org_id) = resolve_test_org_id(&ts).await;
    let tok = issue_dav_token(
        &ts.client,
        json!({"name": "zotero", "scopes": ["dav"], "orgId": org_id}),
    )
    .await;

    upload_korean_and_zotero_corpus(&ts, &tok.token).await;
    drain_personal_files(
        &ts,
        &org_id,
        &alice_id,
        &[
            "korean-rag.pdf",
            "plain-public.pdf",
            "ABCD2345.zip",
            "EFGH6789.zip",
        ],
    )
    .await;

    let hits: Value = ts
        .client
        .get(&format!("{TEST_WS}/library/search?q=자연어"))
        .await
        .ok_json();
    let hit = &hits["hits"][0];
    assert_eq!(hit["pageNumber"], 2);
    let snippet = hit["snippet"].as_str().expect("snippet");
    assert!(
        snippet.contains("자연어 처리"),
        "original NFC snippet: {snippet}"
    );
    assert_ne!(hit["highlights"].as_array().expect("highlights").len(), 0);

    let neg: Value = ts
        .client
        .get(&format!("{TEST_WS}/library/search?q=비공개"))
        .await
        .ok_json();
    let neg_hits = neg["hits"].as_array().expect("neg hits");
    assert_eq!(
        neg_hits.len(),
        1,
        "only 비공개 doc should match: {neg_hits:?}"
    );
    let z_hits: Value = ts
        .client
        .get(&format!("{TEST_WS}/library/search?q=협력사"))
        .await
        .ok_json();
    assert_ne!(z_hits["hits"].as_array().expect("z hits").len(), 0);
    let cp_hits: Value = ts
        .client
        .get(&format!("{TEST_WS}/library/search?q=형태소"))
        .await
        .ok_json();
    assert_ne!(cp_hits["hits"].as_array().expect("cp hits").len(), 0);

    let dav_id = hit["davNodeId"].as_str().expect("davNodeId");
    assert_bounded_pages_and_mcp(&ts, dav_id).await;

    dav_put_ok(
        &ts,
        &tok.token,
        "/dav/personal/korean-rag.pdf",
        build_unicode_pdf(&["완전히 새로운 교체 문서"]),
        "application/pdf",
    )
    .await;
    let stale: Value = ts
        .client
        .get(&format!("{TEST_WS}/library/search?q=자연어"))
        .await
        .ok_json();
    assert_eq!(stale["hits"].as_array().expect("hits").len(), 0);
    ts.teardown().await;
}

async fn upload_hostile_corpus(ts: &TestServer, token: &str) {
    for (path, bytes, ct) in [
        (
            "/dav/personal/encrypted.pdf",
            build_encrypted_pdf(),
            "application/pdf",
        ),
        (
            "/dav/personal/scanned.pdf",
            build_scanned_no_text_pdf(),
            "application/pdf",
        ),
        (
            "/dav/personal/corrupt.pdf",
            b"%PDF-1.7\nnot valid pdf".to_vec(),
            "application/pdf",
        ),
        (
            "/dav/personal/SXZP2345.zip",
            build_zip(&[("../evil.pdf", b"%PDF-1.7")]),
            "application/zip",
        ),
        (
            "/dav/personal/SYMX2345.zip",
            build_symlink_zip(),
            "application/zip",
        ),
        (
            "/dav/personal/BMBZ2345.zip",
            build_zip_bomb(),
            "application/zip",
        ),
    ] {
        dav_put_ok(ts, token, path, bytes, ct).await;
    }
}

#[tokio::test]
async fn hostile_pdfs_and_zotero_zips_record_skip_reasons_and_survive() {
    let ts = Setup::native().start().await.init_basic().await;
    let (alice_id, org_id) = resolve_test_org_id(&ts).await;
    let tok = issue_dav_token(
        &ts.client,
        json!({"name": "hostile", "scopes": ["dav"], "orgId": org_id}),
    )
    .await;
    upload_hostile_corpus(&ts, &tok.token).await;
    drain_personal_files(
        &ts,
        &org_id,
        &alice_id,
        &[
            "encrypted.pdf",
            "scanned.pdf",
            "corrupt.pdf",
            "SXZP2345.zip",
            "SYMX2345.zip",
            "BMBZ2345.zip",
        ],
    )
    .await;
    let hits: Value = ts
        .client
        .get(&format!("{TEST_WS}/library/search?q=evil"))
        .await
        .ok_json();
    assert_eq!(hits["hits"].as_array().expect("hits").len(), 0);

    let org_store = ts.app.store().for_org(&org_id).expect("org");
    let root = org_store
        .ensure_personal_root(&alice_id)
        .await
        .expect("personal root");
    let status_of = async |name: &str| {
        let node = org_store
            .resolve_dav_path(&root.id, &[name])
            .await
            .expect("lookup")
            .target
            .expect("dav node");
        let info = org_store
            .get_library_ingest_info(&node.id)
            .await
            .expect("ingest info");
        (info.status, info.skip_reason)
    };
    assert_eq!(
        status_of("encrypted.pdf").await,
        (IngestStatus::Skipped, Some(SkipReason::Encrypted))
    );
    assert_eq!(
        status_of("scanned.pdf").await,
        (IngestStatus::Skipped, Some(SkipReason::ScannedNoText))
    );
    assert_eq!(
        status_of("corrupt.pdf").await,
        (IngestStatus::Skipped, Some(SkipReason::NotAPdf))
    );
    assert_eq!(status_of("SXZP2345.zip").await.0, IngestStatus::DeadLetter);
    assert_eq!(status_of("SYMX2345.zip").await.0, IngestStatus::DeadLetter);
    assert_eq!(status_of("BMBZ2345.zip").await.0, IngestStatus::DeadLetter);
    ts.teardown().await;
}

async fn assert_bob_cannot_see_private_item(ts: &TestServer, item_key: &str, dav_id: &str) {
    let bob_list: Value = ts
        .client2
        .get(&format!("{TEST_WS}/library/items"))
        .await
        .ok_json();
    assert_eq!(bob_list["total"], 0, "bob list should be empty");
    ts.client2
        .get(&format!("{TEST_WS}/library/items/{item_key}"))
        .await
        .check_not_found();
    ts.client2
        .get(&format!(
            "{TEST_WS}/library/pages?itemKey={item_key}&fromPage=1&toPage=1"
        ))
        .await
        .check_not_found();
    ts.client2
        .get(&format!("{TEST_WS}/library/files/{dav_id}"))
        .await
        .check_not_found();
    let bob_agent = agent_of(ts, &ts.client2, "read", &[TEST_WORKSPACE_ID]).await;
    assert_eq!(
        called(
            &bob_agent,
            "paper_search",
            &json!({"workspaceId": TEST_WORKSPACE_ID, "query": "은밀한"})
        )
        .await["hits"]
            .as_array()
            .expect("hits")
            .len(),
        0,
        "bob MCP search must see 0 hits while private"
    );
}

async fn assert_unauthorized_visibility_tokens(
    ts: &TestServer,
    org_id: &str,
    dav_only_token: &str,
    share_body: &Value,
) {
    let vis_url = format!("{TEST_WS}/library/visibility");
    let bob_vis: Value = ts.client2.post(&vis_url, share_body).await.ok_json();
    assert_eq!(bob_vis["updated"], 0, "bob cannot change alice visibility");
    let pat = agent_of(ts, &ts.client, "write", &[TEST_WORKSPACE_ID]).await;
    let wrong_ws = issue_dav_token(
        &ts.client,
        json!({"name": "wrong-ws", "scopes": ["library_sync"], "orgId": org_id, "workspaceId": ROOT_WORKSPACE_ID}),
    )
    .await;
    for tok in [dav_only_token, &pat.token, &wrong_ws.token] {
        assert_eq!(
            bearer_post(ts, tok, &vis_url, share_body).await.0,
            StatusCode::FORBIDDEN,
            "unauthorized token must be 403"
        );
    }
}

#[tokio::test]
async fn private_by_default_visibility_and_bearer_library_sync_contract() {
    let ts = Setup::native().start().await.init_basic().await;
    let (alice_id, org_id) = resolve_test_org_id(&ts).await;
    let dav_only = issue_dav_token(
        &ts.client,
        json!({"name": "dav-only", "scopes": ["dav"], "orgId": org_id}),
    )
    .await;
    let sync_tok = issue_dav_token(
        &ts.client,
        json!({"name": "zotero-sync", "scopes": ["dav", "library_sync"], "orgId": org_id}),
    )
    .await;

    let pdf = build_unicode_pdf(&["은밀한 비공개 연구 노트 내용"]);
    dav_put_ok(
        &ts,
        &dav_only.token,
        "/dav/personal/PRIV2345.zip",
        build_zip(&[("secret.pdf", &pdf)]),
        "application/zip",
    )
    .await;
    drain_personal_files(&ts, &org_id, &alice_id, &["PRIV2345.zip"]).await;

    let alice_list: Value = ts
        .client
        .get(&format!("{TEST_WS}/library/items"))
        .await
        .ok_json();
    let item_key = alice_list["items"][0]["itemKey"]
        .as_str()
        .expect("itemKey")
        .to_owned();
    let dav_id = alice_list["items"][0]["davNodeId"]
        .as_str()
        .expect("davNodeId")
        .to_owned();
    assert_bob_cannot_see_private_item(&ts, &item_key, &dav_id).await;

    let vis_url = format!("{TEST_WS}/library/visibility");
    let share_body = json!({"items": [{"libraryId": "users/1", "itemKey": item_key}], "visibility": "workspace"});
    assert_unauthorized_visibility_tokens(&ts, &org_id, &dav_only.token, &share_body).await;

    assert_eq!(
        bearer_post(&ts, &sync_tok.token, &vis_url, &share_body).await,
        (StatusCode::OK, json!({"updated": 1, "rekeyed": []}))
    );
    assert_shared_pages_backlinks_and_large_dav_body(
        &ts,
        &alice_id,
        &item_key,
        &sync_tok.token,
        &vis_url,
        &share_body,
    )
    .await;

    let bob_search: Value = ts
        .client2
        .get(&format!("{TEST_WS}/library/search?q=은밀한"))
        .await
        .ok_json();
    assert_eq!(bob_search["hits"].as_array().map(Vec::len), Some(1));
    let shared_dav = bob_search["hits"][0]["davNodeId"]
        .as_str()
        .expect("shared dav");
    let dl = ts
        .client2
        .get(&format!("{TEST_WS}/library/files/{shared_dav}"))
        .await;
    dl.check_ok();
    assert!(dl.body.starts_with(b"PK\x03\x04"));

    let unshare =
        json!({"items": [{"libraryId": "users/1", "itemKey": item_key}], "visibility": "owner"});
    assert_eq!(
        bearer_post(&ts, &sync_tok.token, &vis_url, &unshare).await,
        (StatusCode::OK, json!({"updated": 1, "rekeyed": []}))
    );
    ts.client2
        .get(&format!("{TEST_WS}/library/items/{item_key}"))
        .await
        .check_not_found();
    ts.teardown().await;
}

async fn assert_shared_pages_backlinks_and_large_dav_body(
    ts: &TestServer,
    alice_id: &str,
    item_key: &str,
    sync_token: &str,
    vis_url: &str,
    share_body: &Value,
) {
    let bob_pages: Value = ts
        .client2
        .get(&format!(
            "{TEST_WS}/library/pages?itemKey={item_key}&ownerId={alice_id}&libraryId=users/1&fromPage=1&toPage=1"
        ))
        .await
        .ok_json();
    assert_eq!(
        bob_pages["pages"].as_array().map(Vec::len),
        Some(1),
        "{bob_pages}"
    );
    let bob_bl: Value = ts
        .client2
        .get(&format!(
            "{TEST_WS}/library/backlinks?itemKey={item_key}&ownerId={alice_id}&libraryId=users/1"
        ))
        .await
        .ok_json();
    assert!(bob_bl["backlinks"].is_array(), "{bob_bl}");

    let padded_body = format!(
        "{}{}",
        " ".repeat(70 * 1024),
        serde_json::to_string(share_body).expect("json")
    );
    let large_resp = reqwest::Client::new()
        .post(format!("{}/api/v1{vis_url}", ts.base_url))
        .bearer_auth(sync_token)
        .header("content-type", "application/json")
        .body(padded_body)
        .send()
        .await
        .expect("large bearer post");
    assert_eq!(
        large_resp.status(),
        StatusCode::OK,
        "P3-4 > 64 KiB library_sync body"
    );
}

async fn seed_guest_populated_drive(
    ts: &TestServer,
    org_id: &str,
    alice_id: &str,
) -> (String, String) {
    let org_store = ts.app.store().for_org(org_id).expect("org");
    let alice_dav = issue_dav_token(
        &ts.client,
        json!({"name": "alice-dav", "scopes": ["dav"], "orgId": org_id}),
    )
    .await;
    let ws_pdf = build_unicode_pdf(&["기밀 워크스페이스 드라이브 문건"]);
    dav_put_ok(
        ts,
        &alice_dav.token,
        &format!("/dav/w/{TEST_WORKSPACE_ID}/confidential.pdf"),
        ws_pdf,
        "application/pdf",
    )
    .await;
    dav_put_ok(
        ts,
        &alice_dav.token,
        &format!("/dav/w/{TEST_WORKSPACE_ID}/salary.csv"),
        b"alice,100000\n".to_vec(),
        "text/csv",
    )
    .await;
    let shared_pdf = build_unicode_pdf(&["공유 학술 논문 본문"]);
    dav_put_ok(
        ts,
        &alice_dav.token,
        "/dav/personal/GUST2345.zip",
        build_zip(&[("shared.pdf", &shared_pdf)]),
        "application/zip",
    )
    .await;
    drain_personal_files(ts, org_id, alice_id, &["GUST2345.zip"]).await;
    let ws_root = org_store
        .ensure_workspace_root(TEST_WORKSPACE_ID, alice_id)
        .await
        .expect("ws root");
    let ws_pdf_node = org_store
        .resolve_dav_path(&ws_root.id, &["confidential.pdf"])
        .await
        .expect("resolve pdf")
        .target
        .expect("pdf node");
    let csv_node = org_store
        .resolve_dav_path(&ws_root.id, &["salary.csv"])
        .await
        .expect("resolve csv")
        .target
        .expect("csv node");
    drain_dav_nodes(ts, org_id, std::slice::from_ref(&ws_pdf_node.id)).await;
    (ws_pdf_node.id, csv_node.id)
}

#[tokio::test]
async fn guest_blocked_on_all_library_routes_mcp_and_non_pdf_downloads() {
    let ts = Setup::native().start().await.init_basic().await;
    let (alice_id, org_id) = resolve_test_org_id(&ts).await;
    let carol = ts.add_user("carol-populated-guest").await;
    let carol_id = carol.me().await.id;
    // Mint an MCP token while Carol is still a Member, then demote her to Guest so we prove
    // live role enforcement blocks MCP paper tools even on a pre-existing PAT.
    let carol_mcp = agent_of(&ts, &carol, "write", &[TEST_WORKSPACE_ID]).await;
    ts.app
        .store()
        .for_org(&org_id)
        .expect("org")
        .change_workspace_role(
            TEST_WORKSPACE_ID,
            &carol_id,
            (WorkspaceRole::Member, WorkspaceRole::Guest),
            &alice_id,
        )
        .await
        .expect("demote carol");

    let (ws_pdf_node_id, csv_node_id) = seed_guest_populated_drive(&ts, &org_id, &alice_id).await;
    ts.client
        .get(&format!("{TEST_WS}/library/files/{csv_node_id}"))
        .await
        .check_not_found();

    ts.client
        .post(
            &format!("{TEST_WS}/library/visibility"),
            &json!({"items": [{"libraryId": "users/1", "itemKey": "GUST2345"}], "visibility": "workspace"}),
        )
        .await
        .check_ok();
    let board = ts
        .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Open)
        .await;
    let card: Value = ts
        .client
        .post(
            &format!("{TEST_WS}/boards/{}/cards", board.id),
            &json!({"title": "Invited Board Card"}),
        )
        .await
        .created_json();
    let card_id = card["id"].as_str().expect("card id");
    ts.client
        .add_member_in(
            TEST_WORKSPACE_ID,
            &ContainerMember {
                container_id: board.id.clone(),
                user_id: carol_id,
                role: ContainerRole::Editor,
                synthetic: false,
                inherited_role: None,
            },
        )
        .await
        .check_ok();
    ts.client
        .post(
            &format!("{TEST_WS}/cards/{card_id}/citations"),
            &json!({"itemKey": "GUST2345", "page": 1, "quote": "public quote"}),
        )
        .await
        .check_created();

    assert_guest_blocked_on_library_http(&ts, &carol, &org_id, &ws_pdf_node_id).await;
    assert_guest_blocked_on_mcp_and_citations(
        &carol_mcp,
        &carol,
        &alice_id,
        &ws_pdf_node_id,
        card_id,
    )
    .await;
    ts.teardown().await;
}

async fn assert_guest_blocked_on_library_http(
    ts: &TestServer,
    carol: &crate::common::Client,
    org_id: &str,
    ws_pdf_node_id: &str,
) {
    for path in [
        format!("{TEST_WS}/library/items"),
        format!("{TEST_WS}/library/items/GUST2345"),
        format!("{TEST_WS}/library/search?q=기밀"),
        format!("{TEST_WS}/library/pages?davNodeId={ws_pdf_node_id}&fromPage=1&toPage=1"),
        format!("{TEST_WS}/library/files/{ws_pdf_node_id}"),
        format!("{TEST_WS}/library/backlinks?itemKey=GUST2345"),
    ] {
        carol.get(&path).await.check_not_found();
    }
    carol
        .post(
            &format!("{TEST_WS}/library/visibility"),
            &json!({"items": [{"libraryId": "users/1", "itemKey": "GUST2345"}], "visibility": "owner"}),
        )
        .await
        .check_not_found();
    carol
        .post(
            &format!("{TEST_WS}/library/ingest/identifier"),
            &json!({"identifier": "arXiv:2401.12345"}),
        )
        .await
        .check_not_found();
    let bib_resp = crate::common::Client::send(
        carol
            .request(
                reqwest::Method::POST,
                &format!("{TEST_WS}/library/import/bibliography"),
            )
            .header("Content-Type", "text/plain")
            .body("@article{g1, title={Guest}, year={2026}}"),
    )
    .await;
    bib_resp.check_not_found();
    let carol_sync = issue_dav_token(
        carol,
        json!({"name": "carol-sync", "scopes": ["library_sync"], "orgId": org_id}),
    )
    .await;
    let (dav_vis_status, _) = bearer_post(
        ts,
        &carol_sync.token,
        &format!("{TEST_WS}/library/visibility"),
        &json!({"items": [{"libraryId": "users/1", "itemKey": "GUST2345"}], "visibility": "owner"}),
    )
    .await;
    assert_eq!(
        dav_vis_status,
        StatusCode::NOT_FOUND,
        "guest dav token on /library/visibility"
    );
}

async fn assert_guest_blocked_on_mcp_and_citations(
    carol_mcp: &crate::common::Client,
    carol: &crate::common::Client,
    alice_id: &str,
    ws_pdf_node_id: &str,
    card_id: &str,
) {
    for (tool, args) in [
        (
            "paper_search",
            json!({"workspaceId": TEST_WORKSPACE_ID, "query": "기밀"}),
        ),
        (
            "paper_read_pages",
            json!({"workspaceId": TEST_WORKSPACE_ID, "davNodeId": ws_pdf_node_id, "fromPage": 1, "toPage": 1}),
        ),
        (
            "paper_ingest_identifier",
            json!({"workspaceId": TEST_WORKSPACE_ID, "identifier": "arXiv:2401.12345"}),
        ),
    ] {
        let err = refused(carol_mcp, tool, &args).await;
        assert_eq!(err["status"], 404, "guest MCP {tool} must be 404: {err}");
    }

    let carol_cites: Value = carol
        .get(&format!("{TEST_WS}/cards/{card_id}/citations"))
        .await
        .ok_json();
    assert_eq!(
        carol_cites.as_array().map(Vec::len),
        Some(1),
        "guest sees citation snapshot: {carol_cites}"
    );
    assert_eq!(carol_cites[0]["canOpenFile"], false, "{carol_cites}");
    assert!(carol_cites[0]["ownerId"].is_null(), "{carol_cites}");
    assert!(carol_cites[0]["davNodeId"].is_null(), "{carol_cites}");
    carol
        .post(
            &format!("{TEST_WS}/cards/{card_id}/citations"),
            &json!({"ownerId": alice_id, "libraryId": "users/1", "itemKey": "GUST2345"}),
        )
        .await
        .check_not_found();
    carol
        .post(
            &format!("{TEST_WS}/cards/{card_id}/citations"),
            &json!({"davNodeId": ws_pdf_node_id}),
        )
        .await
        .check_not_found();
}
