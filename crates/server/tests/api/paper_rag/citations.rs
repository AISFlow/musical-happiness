//! Citations, Lab Citation Backlinks, DOI/arXiv ingest + entitlement gate, `.bib`/`.ris`,
//! and PDF `file_text` integration tests for Wave 25B.

use std::sync::atomic::Ordering;

use fvoci_model::{ContainerMember, ContainerRole, ContainerVisibility, WorkspaceRole};
use fvoci_server::app::PaperRemoteOverride;
use fvoci_server::egress::Addresses;
use reqwest::{Method, StatusCode};
use serde_json::{Value, json};

use super::fixtures::{build_unicode_pdf, start_mock_paper_remote};
use super::{bearer_post, dav_put_ok, drain_dav_nodes, drain_personal_files};
use crate::common::{Client, Setup, TEST_WORKSPACE_ID, TEST_WS, TestServer};
use crate::dav_client::issue_dav_token;
use crate::files::{upload, uploaded_id};
use crate::mcp::{agent_of, called, refused};
use crate::plans::on as entitlements_on;

async fn setup_citation_targets(
    ts: &TestServer,
    org_id: &str,
) -> (Client, String, String, String, String) {
    let alice_id = ts.client.me().await.id;
    let carol = ts.add_user("carol-guest").await;
    let carol_id = carol.me().await.id;
    ts.app
        .store()
        .for_org(org_id)
        .expect("org")
        .change_workspace_role(
            TEST_WORKSPACE_ID,
            &carol_id,
            (WorkspaceRole::Member, WorkspaceRole::Guest),
            &alice_id,
        )
        .await
        .expect("guest");

    let board_open = ts
        .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Open)
        .await;
    let board_secret = ts
        .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Private)
        .await;
    let card_open: Value = ts
        .client
        .post(
            &format!("{TEST_WS}/boards/{}/cards", board_open.id),
            &json!({"title": "Open Lab Card"}),
        )
        .await
        .created_json();
    let card_secret: Value = ts
        .client
        .post(
            &format!("{TEST_WS}/boards/{}/cards", board_secret.id),
            &json!({"title": "Top Secret Card"}),
        )
        .await
        .created_json();
    let wiki_val: Value = ts
        .client
        .post(
            &format!("{TEST_WS}/wikis"),
            &json!({"title": "Open Lab Wiki", "visibility": "open"}),
        )
        .await
        .created_json();
    let wiki_open = wiki_val["id"].as_str().expect("wiki id").to_owned();
    let page_val: Value = ts
        .client
        .post(
            &format!("{TEST_WS}/wikis/{wiki_open}/pages"),
            &json!({"title": "Literature Notes"}),
        )
        .await
        .created_json();
    let page_open = page_val["id"].as_str().expect("page id").to_owned();

    let bob_id = ts.client2.me().await.id;
    ts.client
        .add_member_in(
            TEST_WORKSPACE_ID,
            &ContainerMember {
                container_id: board_open.id.clone(),
                user_id: bob_id,
                role: ContainerRole::Editor,
                synthetic: false,
                inherited_role: None,
            },
        )
        .await
        .check_ok();
    ts.client
        .add_member_in(
            TEST_WORKSPACE_ID,
            &ContainerMember {
                container_id: board_open.id,
                user_id: carol_id,
                role: ContainerRole::Viewer,
                synthetic: false,
                inherited_role: None,
            },
        )
        .await
        .check_ok();
    (
        carol,
        card_open["id"].as_str().expect("id").to_owned(),
        card_secret["id"].as_str().expect("id").to_owned(),
        wiki_open,
        page_open,
    )
}

async fn assert_citation_validation(
    ts: &TestServer,
    carol: &Client,
    org_id: &str,
    alice_id: &str,
    sync_token: &str,
    item_key: &str,
    card_open_id: &str,
) {
    let url = format!("{TEST_WS}/cards/{card_open_id}/citations");
    let (s0, _) = bearer_post(
        ts,
        sync_token,
        &url,
        &json!({"itemKey": item_key, "page": 0}),
    )
    .await;
    assert_eq!(s0, StatusCode::BAD_REQUEST, "page 0 rejected");
    let (sq, _) = bearer_post(
        ts,
        sync_token,
        &url,
        &json!({"itemKey": item_key, "quote": "a".repeat(2001)}),
    )
    .await;
    assert_eq!(sq, StatusCode::BAD_REQUEST, "quote > 2000 rejected");
    let carol_sync = issue_dav_token(
        carol,
        json!({"name": "carol-zot", "scopes": ["library_sync"], "orgId": org_id}),
    )
    .await;
    let (sc, _) = bearer_post(
        ts,
        &carol_sync.token,
        &url,
        &json!({"ownerId": alice_id, "libraryId": "users/1", "itemKey": item_key}),
    )
    .await;
    assert_eq!(sc, StatusCode::FORBIDDEN, "viewer cannot cite");
}

async fn assert_citation_validation_and_backlinks(
    ts: &TestServer,
    carol: &Client,
    org_id: &str,
    alice_id: &str,
    sync_token: &str,
    item_key: &str,
    targets: (&str, &str, &str),
) {
    let (card_open_id, card_secret_id, page_open) = targets;
    assert_citation_validation(
        ts,
        carol,
        org_id,
        alice_id,
        sync_token,
        item_key,
        card_open_id,
    )
    .await;

    let bob_cites: Value = ts
        .client2
        .get(&format!("{TEST_WS}/cards/{card_open_id}/citations"))
        .await
        .ok_json();
    assert_eq!(
        bob_cites[0]["title"], "Attention Is All You Need",
        "{bob_cites}"
    );
    assert_eq!(bob_cites[0]["canOpenFile"], false, "{bob_cites}");
    assert!(bob_cites[0]["ownerId"].is_null(), "{bob_cites}");
    ts.client
        .post(&format!("{TEST_WS}/library/visibility"), &json!({"items": [{"libraryId": "users/1", "itemKey": item_key}], "visibility": "workspace"}))
        .await
        .check_ok();
    let bob_shared: Value = ts
        .client2
        .get(&format!("{TEST_WS}/cards/{card_open_id}/citations"))
        .await
        .ok_json();
    // P3-3: metadata-only citation (no backing file) reveals item metadata once shared,
    // while keeping `canOpenFile == false`.
    assert_eq!(bob_shared[0]["ownerId"], alice_id, "{bob_shared}");
    assert_eq!(bob_shared[0]["canOpenFile"], false, "{bob_shared}");
    // P2-4: non-owner Bob can cite Alice's shared item omitting `ownerId`.
    let created_by_bob: Value = ts
        .client2
        .post(
            &format!("{TEST_WS}/cards/{card_open_id}/citations"),
            &json!({"itemKey": item_key, "page": 2, "quote": "bob cites shared paper"}),
        )
        .await
        .created_json();
    assert_eq!(created_by_bob["ownerId"], alice_id, "{created_by_bob}");

    let alice_bl: Value = ts
        .client
        .get(&format!("{TEST_WS}/library/backlinks?itemKey={item_key}"))
        .await
        .ok_json();
    assert_eq!(
        alice_bl["backlinks"].as_array().map(Vec::len),
        Some(4),
        "{alice_bl}"
    );
    let bob_bl: Value = ts
        .client2
        .get(&format!(
            "{TEST_WS}/library/backlinks?itemKey={item_key}&ownerId={alice_id}&libraryId=users/1"
        ))
        .await
        .ok_json();
    assert_eq!(
        bob_bl["backlinks"].as_array().map(Vec::len),
        Some(3),
        "{bob_bl}"
    );
    assert!(
        !bob_bl.to_string().contains(card_secret_id),
        "secret card leaked: {bob_bl}"
    );
    // P0-1: Guest Carol is blocked with 404 on `/library/backlinks`.
    carol
        .get(&format!("{TEST_WS}/library/backlinks?itemKey={item_key}"))
        .await
        .check_not_found();
    let _ = page_open;
    let bob_detail: Value = ts
        .client2
        .get(&format!("{TEST_WS}/library/items/{item_key}"))
        .await
        .ok_json();
    assert!(
        !bob_detail.to_string().contains(card_secret_id),
        "secret card leaked in detail"
    );
}

#[tokio::test]
async fn card_and_wiki_citations_and_lab_backlinks_negative_permissions() {
    let ts = Setup::native().start().await.init_basic().await;
    let alice_id = ts.client.me().await.id;
    let org_id = ts
        .app
        .store()
        .resolve_workspace(&alice_id, TEST_WORKSPACE_ID)
        .await
        .expect("ws")
        .expect("ws")
        .org_id;
    let (carol, card_open_id, card_secret_id, wiki_open, page_open) =
        setup_citation_targets(&ts, &org_id).await;

    let bib = "@article{attn2017,\n  title = {Attention Is All You Need},\n  author = {Vaswani, Ashish},\n  year = {2017},\n  doi = {10.48550/arXiv.1706.03762}\n}\n";
    let imp = Client::send(
        ts.client
            .request(
                Method::POST,
                &format!("{TEST_WS}/library/import/bibliography"),
            )
            .header("Content-Type", "text/plain")
            .body(bib),
    )
    .await
    .value();
    let item_key = imp["items"][0]["itemKey"].as_str().expect("key").to_owned();

    let sync_tok = issue_dav_token(
        &ts.client,
        json!({"name": "zot", "scopes": ["library_sync"], "orgId": org_id}),
    )
    .await;
    let (st, created) = bearer_post(
        &ts,
        &sync_tok.token,
        &format!("{TEST_WS}/cards/{card_open_id}/citations"),
        &json!({"libraryId": "users/1", "itemKey": item_key, "page": 4, "quote": "scaled dot-product attention"}),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    for key in [
        "id",
        "cardId",
        "ownerId",
        "libraryId",
        "itemKey",
        "davNodeId",
        "title",
        "authors",
        "year",
        "doi",
        "citekey",
        "page",
        "quote",
        "createdAt",
    ] {
        assert!(
            created.get(key).is_some(),
            "locked citation key `{key}` missing: {created}"
        );
    }
    assert_eq!(created["cardId"], card_open_id);
    assert_eq!(created["ownerId"], alice_id);
    assert_eq!(created["page"], 4);

    ts.client
        .post(
            &format!("{TEST_WS}/cards/{card_secret_id}/citations"),
            &json!({"itemKey": item_key, "page": 7, "quote": "classified finding"}),
        )
        .await
        .check_created();
    ts.client
        .post(
            &format!("{TEST_WS}/containers/{wiki_open}/blocks/{page_open}/citations"),
            &json!({"itemKey": item_key, "page": 2, "quote": "wiki summary"}),
        )
        .await
        .check_created();

    assert_citation_validation_and_backlinks(
        &ts,
        &carol,
        &org_id,
        &alice_id,
        &sync_tok.token,
        &item_key,
        (&card_open_id, &card_secret_id, &page_open),
    )
    .await;
    ts.teardown().await;
}

async fn assert_ris_dedup_and_size_limit(ts: &TestServer) {
    let ris = "TY  - JOUR\nTI  - Korean RAG Evaluation\nAU  - Kim, Sora\nPY  - 2026\nDO  - 10.1000/ris-dedup\nJO  - KCC\nER  -\n";
    let first: Value = Client::send(
        ts.client
            .request(
                Method::POST,
                &format!("{TEST_WS}/library/import/bibliography?format=ris"),
            )
            .header("Content-Type", "text/plain")
            .body(ris),
    )
    .await
    .ok_json();
    assert_eq!(
        (first["imported"].as_u64(), first["updated"].as_u64()),
        (Some(1), Some(0)),
        "{first}"
    );
    let second: Value = Client::send(
        ts.client
            .request(
                Method::POST,
                &format!("{TEST_WS}/library/import/bibliography?format=ris"),
            )
            .header("Content-Type", "text/plain")
            .body(ris),
    )
    .await
    .ok_json();
    assert_eq!(
        (second["imported"].as_u64(), second["updated"].as_u64()),
        (Some(0), Some(1)),
        "{second}"
    );

    let big_resp = Client::send(
        ts.client
            .request(
                Method::POST,
                &format!("{TEST_WS}/library/import/bibliography"),
            )
            .header("Content-Type", "text/plain")
            .body(vec![b' '; 2 * 1024 * 1024 + 16]),
    )
    .await;
    assert_eq!(
        big_resp.status,
        StatusCode::PAYLOAD_TOO_LARGE,
        "oversized bibliography must be rejected with 413 Payload Too Large: {}",
        big_resp.status
    );
}

async fn assert_doi_entitlement_gate() {
    let gated = Setup::native()
        .configure(entitlements_on)
        .start()
        .await
        .init_basic()
        .await;
    let denied = gated
        .client
        .post(
            &format!("{TEST_WS}/library/ingest/identifier"),
            &json!({"identifier": "arXiv:2401.12345"}),
        )
        .await;
    denied.check_forbidden();
    assert_eq!(
        denied.error_reason(),
        "plan_limit",
        "entitlement gate must return plan_limit"
    );
    assert!(
        denied.text().contains("can_ingest_doi_arxiv"),
        "{}",
        denied.text()
    );
    let mcp_writer = agent_of(&gated, &gated.client, "write", &[TEST_WORKSPACE_ID]).await;
    let mcp_denied = refused(
        &mcp_writer,
        "paper_ingest_identifier",
        &json!({"workspaceId": TEST_WORKSPACE_ID, "identifier": "arXiv:2401.12345"}),
    )
    .await;
    assert!(
        mcp_denied.to_string().contains("plan_limit"),
        "{mcp_denied}"
    );
    gated.teardown().await;
}

async fn assert_same_citekey_and_reingest_visibility(
    ts: &TestServer,
    org_id: &str,
    alice_id: &str,
) {
    let same_a: Value = ts
        .client
        .post(
            &format!("{TEST_WS}/library/ingest/identifier"),
            &json!({"identifier": "10.1000/same-citekey-a"}),
        )
        .await
        .created_json();
    let same_b: Value = ts
        .client
        .post(
            &format!("{TEST_WS}/library/ingest/identifier"),
            &json!({"identifier": "10.1000/same-citekey-b"}),
        )
        .await
        .created_json();
    assert_ne!(
        same_a["item"]["davNodeId"], same_b["item"]["davNodeId"],
        "distinct DOIs with identical citekey must keep distinct DAV files"
    );

    let dav_tok = issue_dav_token(
        &ts.client,
        json!({"name": "reingest-dav", "scopes": ["dav"], "orgId": org_id}),
    )
    .await;
    dav_put_ok(
        ts,
        &dav_tok.token,
        "/dav/personal/reingest-linked.pdf",
        build_unicode_pdf(&["재수집 가시성 전환 본문"]),
        "application/pdf",
    )
    .await;
    drain_personal_files(ts, org_id, alice_id, &["reingest-linked.pdf"]).await;
    let first_meta: Value = ts
        .client
        .post(
            &format!("{TEST_WS}/library/ingest/identifier"),
            &json!({"identifier": "10.1000/reingest-vis", "visibility": "owner"}),
        )
        .await
        .created_json();
    let reingest_key = first_meta["item"]["itemKey"]
        .as_str()
        .expect("key")
        .to_owned();
    let org_store = ts.app.store().for_org(org_id).expect("org");
    let p_root = org_store
        .ensure_personal_root(alice_id)
        .await
        .expect("root");
    let linked_pdf = org_store
        .resolve_dav_path(&p_root.id, &["reingest-linked.pdf"])
        .await
        .expect("resolve")
        .target
        .expect("pdf");
    org_store
        .upsert_library_item(&fvoci_model::dav::library_item::UpsertLibraryItem {
            owner_id: alice_id.to_owned(),
            library_id: fvoci_model::dav::library_item::ZoteroLibraryId::User(1),
            item_key: fvoci_model::dav::library_item::ZoteroItemKey::parse(&reingest_key)
                .expect("k"),
            visibility: fvoci_model::dav::library_item::LibraryVisibility::Owner,
            title: Some("Reingest Visibility Paper".to_owned()),
            authors: None,
            year: Some(2026),
            doi: Some("10.1000/reingest-vis".to_owned()),
            venue: None,
            citekey: Some("park2026reingest".to_owned()),
            dav_node_id: Some(linked_pdf.id),
        })
        .await
        .expect("link pdf");
    let transitioned: Value = ts
        .client
        .post(
            &format!("{TEST_WS}/library/ingest/identifier"),
            &json!({"identifier": "10.1000/reingest-vis", "visibility": "workspace"}),
        )
        .await
        .created_json();
    assert_eq!(
        transitioned["item"]["visibility"], "workspace",
        "{transitioned}"
    );
    assert_eq!(
        transitioned["item"]["citekey"], "park2026reingest",
        "the key the item has stays when its DOI is added again: {transitioned}"
    );
    let bob_seen: Value = ts
        .client2
        .get(&format!("{TEST_WS}/library/items/{reingest_key}"))
        .await
        .ok_json();
    assert_eq!(bob_seen["item"]["canOpenFile"], true, "{bob_seen}");
}

#[tokio::test]
async fn doi_arxiv_ingest_entitlement_gate_ssrf_and_bib_ris_import() {
    assert_doi_entitlement_gate().await;

    let ts = Setup::native().start().await.init_basic().await;
    let alice_id = ts.client.me().await.id;
    let org_id = ts
        .app
        .store()
        .resolve_workspace(&alice_id, TEST_WORKSPACE_ID)
        .await
        .expect("ws")
        .expect("ws")
        .org_id;
    let (mock_base, _hits, mock_handle) =
        start_mock_paper_remote(build_unicode_pdf(&["PostgreSQL 18 오픈액세스 논문 본문"])).await;
    ts.app.set_paper_remote_override(Some(PaperRemoteOverride {
        crossref_base: mock_base.clone(),
        arxiv_api_base: mock_base.clone(),
        arxiv_pdf_base: mock_base,
        allowed_hosts: vec!["127.0.0.1".to_owned()],
        addresses: Addresses::Any,
    }));
    let doi_res: Value = ts
        .client
        .post(
            &format!("{TEST_WS}/library/ingest/identifier"),
            &json!({"identifier": "https://doi.org/10.48550/arXiv.2401.12345"}),
        )
        .await
        .created_json();
    assert_eq!(doi_res["pdfQueued"], true);
    let arxiv_res: Value = ts
        .client
        .post(
            &format!("{TEST_WS}/library/ingest/identifier"),
            &json!({"identifier": "arXiv:2401.12345"}),
        )
        .await
        .created_json();
    assert_eq!(arxiv_res["pdfQueued"], true);
    let trap_res: Value = ts
        .client
        .post(
            &format!("{TEST_WS}/library/ingest/identifier"),
            &json!({"identifier": "10.1000/evil-redirect"}),
        )
        .await
        .created_json();
    assert_eq!(trap_res["pdfQueued"], false);

    assert_same_citekey_and_reingest_visibility(&ts, &org_id, &alice_id).await;

    let doi_node = doi_res["item"]["davNodeId"]
        .as_str()
        .expect("doi node")
        .to_owned();
    drain_dav_nodes(&ts, &org_id, &[doi_node]).await;
    let found: Value = ts
        .client
        .get(&format!("{TEST_WS}/library/search?q=오픈액세스"))
        .await
        .ok_json();
    assert_ne!(found["hits"].as_array().expect("hits").len(), 0);

    assert_ris_dedup_and_size_limit(&ts).await;
    mock_handle.abort();
    ts.teardown().await;
}

#[tokio::test]
async fn personal_space_refuses_doi_arxiv_ingest_with_zero_outbound_http() {
    let ts = Setup::native().start().await.init_basic().await;
    let (mock_base, hits, mock_handle) =
        start_mock_paper_remote(build_unicode_pdf(&["never fetched"])).await;
    ts.app.set_paper_remote_override(Some(PaperRemoteOverride {
        crossref_base: mock_base.clone(),
        arxiv_api_base: mock_base.clone(),
        arxiv_pdf_base: mock_base,
        allowed_hosts: vec!["127.0.0.1".to_owned()],
        addresses: Addresses::Any,
    }));

    let workspaces: Value = ts.client.get("/users/me/workspaces").await.ok_json();
    let personal_ws = workspaces
        .as_array()
        .expect("workspaces array")
        .iter()
        .find(|w| w["kind"].as_str() == Some("personal"))
        .and_then(|w| w["id"].as_str())
        .expect("personal workspace id")
        .to_owned();

    ts.client
        .post(
            &format!("/w/{personal_ws}/library/ingest/identifier"),
            &json!({"identifier": "arXiv:2401.12345"}),
        )
        .await
        .check_not_found();

    let issued: fvoci_model::IssuedApiToken = ts
        .client
        .post(
            "/users/me/api-tokens",
            &json!({
                "name": "personal-paper-agent",
                "scope": "write",
                "workspaceIds": [],
                "allowPersonalSpace": true,
                "password": crate::common::PASSWORD,
            }),
        )
        .await
        .created_json();
    let agent = ts.client_with_token(&issued.token);
    let mcp_refused = refused(
        &agent,
        "paper_ingest_identifier",
        &json!({"workspaceId": personal_ws, "identifier": "10.48550/arXiv.2401.12345"}),
    )
    .await;
    assert_eq!(mcp_refused["status"], 404, "{mcp_refused}");
    assert_eq!(
        hits.load(Ordering::SeqCst),
        0,
        "Personal Space must make ZERO outbound HTTP requests on identifier ingest"
    );

    mock_handle.abort();
    ts.teardown().await;
}

#[tokio::test]
async fn file_text_extracts_pdf_attachment_via_mcp_get_file_text() {
    let ts = Setup::native().start().await.init_basic().await;
    let board = ts
        .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Open)
        .await;
    let pdf = build_unicode_pdf(&["카드 첨부 한국어 PDF 본문 테스트"]);
    let up = upload(&ts.client, &board.id, "attachment.pdf", &pdf).await;
    up.check_created();
    let file_id = uploaded_id(&up);
    let agent = agent_of(&ts, &ts.client, "read", &[TEST_WORKSPACE_ID]).await;
    let text = called(
        &agent,
        "get_file_text",
        &json!({"workspaceId": TEST_WORKSPACE_ID, "containerId": board.id, "fileId": file_id}),
    )
    .await;
    assert!(
        text["searchText"]
            .as_str()
            .unwrap_or("")
            .contains("한국어 PDF 본문"),
        "{text}"
    );
    ts.teardown().await;
}
