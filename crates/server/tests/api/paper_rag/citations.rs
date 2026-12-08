//! Citations, Lab Citation Backlinks, DOI/arXiv ingest + entitlement gate, `.bib`/`.ris`,
//! and PDF `file_text` integration tests for Wave 25B.

use fvoci_model::{ContainerMember, ContainerRole, ContainerVisibility, WorkspaceRole};
use fvoci_server::app::PaperRemoteOverride;
use fvoci_server::egress::Addresses;
use reqwest::{Method, StatusCode};
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use super::bearer_post;
use super::fixtures::{build_unicode_pdf, start_mock_paper_remote};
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
    assert_eq!(bob_shared[0]["canOpenFile"], true, "{bob_shared}");

    let alice_bl: Value = ts
        .client
        .get(&format!("{TEST_WS}/library/backlinks?itemKey={item_key}"))
        .await
        .ok_json();
    assert_eq!(
        alice_bl["backlinks"].as_array().map(Vec::len),
        Some(3),
        "{alice_bl}"
    );
    let bob_bl: Value = ts
        .client2
        .get(&format!("{TEST_WS}/library/backlinks?itemKey={item_key}"))
        .await
        .ok_json();
    assert_eq!(
        bob_bl["backlinks"].as_array().map(Vec::len),
        Some(2),
        "{bob_bl}"
    );
    assert!(
        !bob_bl.to_string().contains(card_secret_id),
        "secret card leaked: {bob_bl}"
    );
    let carol_bl: Value = carol
        .get(&format!("{TEST_WS}/library/backlinks?itemKey={item_key}"))
        .await
        .ok_json();
    assert_eq!(
        carol_bl["backlinks"].as_array().map(Vec::len),
        Some(1),
        "{carol_bl}"
    );
    assert!(
        carol_bl.to_string().contains(card_open_id),
        "open card missing: {carol_bl}"
    );
    assert!(
        !carol_bl.to_string().contains(page_open),
        "wiki leaked to guest: {carol_bl}"
    );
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
    assert!(
        matches!(
            big_resp.status,
            StatusCode::BAD_REQUEST | StatusCode::PAYLOAD_TOO_LARGE
        ),
        "oversized bibliography should fail: {}",
        big_resp.status
    );
}

#[tokio::test]
async fn doi_arxiv_ingest_entitlement_gate_ssrf_and_bib_ris_import() {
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
    assert_eq!(denied.error_reason(), "plan_limit");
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

    let ts = Setup::native().start().await.init_basic().await;
    let (mock_base, mock_handle) =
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

    fvoci_server::app::tend_paper_ingest(&ts.app, &CancellationToken::new())
        .await
        .expect("tend");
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
