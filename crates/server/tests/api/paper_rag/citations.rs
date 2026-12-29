//! Citations, Lab Citation Backlinks, DOI/arXiv ingest + entitlement gate, `.bib`/`.ris`,
//! and PDF `file_text` integration tests for Wave 25B.

use std::sync::atomic::Ordering;

use fvoci_model::ContainerVisibility::{Open, Private};
use fvoci_model::dav::library_item::{
    LibraryVisibility, UpsertLibraryItem, ZoteroItemKey, ZoteroLibraryId,
};
use fvoci_model::{ContainerMember, ContainerRole, WorkspaceRole};
use fvoci_server::app::PaperRemoteOverride;
use fvoci_server::egress::Addresses;
use reqwest::{Method, StatusCode};
use serde_json::{Value, json};

use super::fixtures::{build_unicode_pdf, start_mock_paper_remote};
use super::{bearer_post, dav_put_ok, drain_dav_nodes, drain_personal_files};
use crate::common::{ApiResponse, Client, Setup, TEST_WORKSPACE_ID, TEST_WS, TestServer};
use crate::dav_client::issue_dav_token;
use crate::files::{upload, uploaded_id};
use crate::mcp::{agent_of, called, refused};
use crate::plans::on as entitlements_on;
use crate::steps::Steps;

/// The members a citation is locked to have, a blank between them.
const LOCKED: &str = "id cardId ownerId libraryId itemKey davNodeId title authors year doi citekey page quote createdAt";

/// What Bob, Alice and the guest Carol see of the item `{item}` that Alice, `{alice}`,
/// cited on the cards `{open}` and `{hidden}` and on a page of the wiki.
const SHARED_AND_BACKLINKS: &str = r#"
member: GET {ws}/cards/{open}/citations => 200 | /0/title is "Attention Is All You Need"
    | /0/canOpenFile is false | /0/ownerId is null
POST {ws}/library/visibility
    {"items": [{"libraryId": "users/1", "itemKey": "{item}"}], "visibility": "workspace"} => 200
# P3-3: metadata-only citation (no backing file) reveals item metadata once shared,
# while keeping `canOpenFile == false`.
member: GET {ws}/cards/{open}/citations => 200 | /0/ownerId is "{alice}"
    | /0/canOpenFile is false
# P2-4: non-owner Bob can cite Alice's shared item omitting `ownerId`.
member: POST {ws}/cards/{open}/citations
    {"itemKey": "{item}", "page": 2, "quote": "bob cites shared paper"} => 201
    | /ownerId is "{alice}"
GET {ws}/library/backlinks?itemKey={item} => 200 | /backlinks len 4
# The secret card is not leaked.
member: GET {ws}/library/backlinks?itemKey={item}&ownerId={alice}&libraryId=users/1 => 200
    | /backlinks len 3 | without {hidden}
# P0-1: Guest Carol is blocked with 404 on `/library/backlinks`.
carol: GET {ws}/library/backlinks?itemKey={item} => 404
# Nor is the secret card leaked in the detail.
member: GET {ws}/library/items/{item} => 200 | without {hidden}"#;

/// The organization of the test workspace, in which the user is.
async fn org_of(ts: &TestServer, user_id: &str) -> String {
    let store = ts.app.store();
    let workspace = store.resolve_workspace(user_id, TEST_WORKSPACE_ID).await;
    workspace.expect("ws").expect("ws").org_id
}

/// The remotes of papers, all at the mock.
fn remote_at(mock_base: String) -> PaperRemoteOverride {
    PaperRemoteOverride {
        crossref_base: mock_base.clone(),
        arxiv_api_base: mock_base.clone(),
        arxiv_pdf_base: mock_base,
        allowed_hosts: vec!["127.0.0.1".to_owned()],
        addresses: Addresses::Any,
    }
}

/// Sends a bibliography to the test workspace as text.
async fn import_bibliography(
    ts: &TestServer,
    query: &str,
    text: impl Into<reqwest::Body>,
) -> ApiResponse {
    let path = format!("{TEST_WS}/library/import/bibliography{query}");
    let request = ts.client.request(Method::POST, &path);
    Client::send(request.header("Content-Type", "text/plain").body(text)).await
}

/// The steps of a server in which `carol` is a guest; `{open}` is a card on an open
/// board that Bob edits and Carol views, `{hidden}` one on a private board, and
/// `{page}` a page of the open wiki `{wiki}`.
async fn setup_citation_targets(ts: &TestServer, org_id: &str) -> Steps {
    let alice_id = ts.client.me().await.id;
    let carol = ts.add_user("carol-guest").await;
    let carol_id = carol.me().await.id;
    let org = ts.app.store().for_org(org_id).expect("org");
    let roles = (WorkspaceRole::Member, WorkspaceRole::Guest);
    let demoted = org.change_workspace_role(TEST_WORKSPACE_ID, &carol_id, roles, &alice_id);
    demoted.await.expect("guest");

    let board_open = ts.create_board(TEST_WORKSPACE_ID, Open).await;
    let board_secret = ts.create_board(TEST_WORKSPACE_ID, Private).await;
    let mut steps = Steps::of(ts);
    steps.person("carol", &carol);
    steps.name("board", &board_open.id);
    steps.name("private", &board_secret.id);
    let asked = r#"
POST {ws}/boards/{board}/cards {"title": "Open Lab Card"} => 201 | open=/id
POST {ws}/boards/{private}/cards {"title": "Top Secret Card"} => 201 | hidden=/id
POST {ws}/wikis {"title": "Open Lab Wiki", "visibility": "open"} => 201 | wiki=/id
POST {ws}/wikis/{wiki}/pages {"title": "Literature Notes"} => 201 | page=/id"#;
    steps.run(asked).await;

    let bob_id = ts.client2.me().await.id;
    let roles = [
        (bob_id, ContainerRole::Editor),
        (carol_id, ContainerRole::Viewer),
    ];
    for (user_id, role) in roles {
        let member = ContainerMember::new(&board_open.id, user_id, role);
        let added = ts.client.add_member_in(TEST_WORKSPACE_ID, &member).await;
        added.check_ok();
    }
    steps
}

async fn assert_citation_validation(
    ts: &TestServer,
    steps: &Steps,
    org_id: &str,
    sync_token: &str,
) {
    let url = steps.filled("{ws}/cards/{open}/citations");
    let page = steps.json(r#"{"itemKey": "{item}", "page": 0}"#);
    let (s0, _) = bearer_post(ts, sync_token, &url, &page).await;
    assert_eq!(s0, StatusCode::BAD_REQUEST, "page 0 rejected");
    let quote = json!({"itemKey": steps.named("item"), "quote": "a".repeat(2001)});
    let (sq, _) = bearer_post(ts, sync_token, &url, &quote).await;
    assert_eq!(sq, StatusCode::BAD_REQUEST, "quote > 2000 rejected");
    let carol_sync = json!({"name": "carol-zot", "scopes": ["library_sync"], "orgId": org_id});
    let carol_sync = issue_dav_token(steps.client("carol"), carol_sync).await;
    let cited = r#"{"ownerId": "{alice}", "libraryId": "users/1", "itemKey": "{item}"}"#;
    let (sc, _) = bearer_post(ts, &carol_sync.token, &url, &steps.json(cited)).await;
    assert_eq!(sc, StatusCode::FORBIDDEN, "viewer cannot cite");
}

#[tokio::test]
async fn card_and_wiki_citations_and_lab_backlinks_negative_permissions() {
    let ts = Setup::native().start().await.init_basic().await;
    let alice_id = ts.client.me().await.id;
    let org_id = org_of(&ts, &alice_id).await;
    let mut steps = setup_citation_targets(&ts, &org_id).await;

    let bib = "@article{attn2017,\n  title = {Attention Is All You Need},\n  author = {Vaswani, Ashish},\n  year = {2017},\n  doi = {10.48550/arXiv.1706.03762}\n}\n";
    let imp = import_bibliography(&ts, "", bib).await.value();
    steps.name("item", imp["items"][0]["itemKey"].as_str().expect("key"));
    steps.name("alice", &alice_id);

    let sync_tok = json!({"name": "zot", "scopes": ["library_sync"], "orgId": org_id});
    let sync_tok = issue_dav_token(&ts.client, sync_tok).await;
    let url = steps.filled("{ws}/cards/{open}/citations");
    let cited = r#"{"libraryId": "users/1", "itemKey": "{item}", "page": 4,
        "quote": "scaled dot-product attention"}"#;
    let (st, created) = bearer_post(&ts, &sync_tok.token, &url, &steps.json(cited)).await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    for key in LOCKED.split(' ') {
        assert!(created.get(key).is_some(), "no locked `{key}`: {created}");
    }
    assert_eq!(created["cardId"], steps.named("open"));
    assert_eq!(created["ownerId"], alice_id);
    assert_eq!(created["page"], 4);

    let asked = r#"
POST {ws}/cards/{hidden}/citations
    {"itemKey": "{item}", "page": 7, "quote": "classified finding"} => 201
POST {ws}/containers/{wiki}/blocks/{page}/citations
    {"itemKey": "{item}", "page": 2, "quote": "wiki summary"} => 201"#;
    steps.run(asked).await;

    assert_citation_validation(&ts, &steps, &org_id, &sync_tok.token).await;
    steps.run(SHARED_AND_BACKLINKS).await;
    ts.teardown().await;
}

async fn assert_ris_dedup_and_size_limit(ts: &TestServer) {
    let ris = "TY  - JOUR\nTI  - Korean RAG Evaluation\nAU  - Kim, Sora\nPY  - 2026\nDO  - 10.1000/ris-dedup\nJO  - KCC\nER  -\n";
    let first: Value = import_bibliography(ts, "?format=ris", ris).await.ok_json();
    let counted = (first["imported"].as_u64(), first["updated"].as_u64());
    assert_eq!(counted, (Some(1), Some(0)), "{first}");
    let second: Value = import_bibliography(ts, "?format=ris", ris).await.ok_json();
    let counted = (second["imported"].as_u64(), second["updated"].as_u64());
    assert_eq!(counted, (Some(0), Some(1)), "{second}");

    let big = vec![b' '; 2 * 1024 * 1024 + 16];
    let status = import_bibliography(ts, "", big).await.status;
    // An oversized bibliography must be rejected with 413 Payload Too Large.
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE, "oversized: {status}");
}

async fn assert_doi_entitlement_gate() {
    let setup = Setup::native().configure(entitlements_on);
    let gated = setup.start().await.init_basic().await;
    // The entitlement gate must return plan_limit.
    let denied = r#"POST {ws}/library/ingest/identifier {"identifier": "arXiv:2401.12345"} => 403
    | because plan_limit | with can_ingest_doi_arxiv"#;
    Steps::of(&gated).run(denied).await;
    let mcp_writer = agent_of(&gated, &gated.client, "write", &[TEST_WORKSPACE_ID]).await;
    let asked = json!({"workspaceId": TEST_WORKSPACE_ID, "identifier": "arXiv:2401.12345"});
    let mcp_denied = refused(&mcp_writer, "paper_ingest_identifier", &asked).await;
    let limited = mcp_denied.to_string().contains("plan_limit");
    assert!(limited, "{mcp_denied}");
    gated.teardown().await;
}

async fn assert_same_citekey_and_reingest_visibility(
    ts: &TestServer,
    steps: &mut Steps,
    org_id: &str,
    alice_id: &str,
) {
    let same_a = r#"POST {ws}/library/ingest/identifier {"identifier": "10.1000/same-citekey-a"}"#;
    let same_b = r#"POST {ws}/library/ingest/identifier {"identifier": "10.1000/same-citekey-b"}"#;
    let same_a: Value = steps.ask(same_a).await.created_json();
    let same_b: Value = steps.ask(same_b).await.created_json();
    // The identifiers as they were answered: a captured one is text whatever it was.
    let (node_a, node_b) = (&same_a["item"]["davNodeId"], &same_b["item"]["davNodeId"]);
    assert!(
        node_a.is_string() && node_b.is_string(),
        "{node_a} and {node_b}"
    );
    assert_ne!(
        node_a, node_b,
        "distinct DOIs with identical citekey must keep distinct DAV files"
    );

    let dav_tok = json!({"name": "reingest-dav", "scopes": ["dav"], "orgId": org_id});
    let dav_tok = issue_dav_token(&ts.client, dav_tok).await;
    let pdf = build_unicode_pdf(&["재수집 가시성 전환 본문"]);
    let path = "/dav/personal/reingest-linked.pdf";
    dav_put_ok(ts, &dav_tok.token, path, pdf, "application/pdf").await;
    let linked = ["reingest-linked.pdf"];
    drain_personal_files(ts, org_id, alice_id, &linked).await;
    let asked = r#"POST {ws}/library/ingest/identifier
    {"identifier": "10.1000/reingest-vis", "visibility": "owner"} => 201 | again=/item/itemKey"#;
    steps.run(asked).await;
    let org_store = ts.app.store().for_org(org_id).expect("org");
    let p_root = org_store.ensure_personal_root(alice_id).await;
    let p_root = p_root.expect("root");
    let linked_pdf = org_store.resolve_dav_path(&p_root.id, &linked).await;
    let linked_pdf = linked_pdf.expect("resolve").target.expect("pdf");
    let item = UpsertLibraryItem {
        owner_id: alice_id.to_owned(),
        library_id: ZoteroLibraryId::User(1),
        item_key: ZoteroItemKey::parse(steps.named("again")).expect("k"),
        visibility: LibraryVisibility::Owner,
        title: Some("Reingest Visibility Paper".to_owned()),
        authors: None,
        year: Some(2026),
        doi: Some("10.1000/reingest-vis".to_owned()),
        venue: None,
        citekey: Some("park2026reingest".to_owned()),
        dav_node_id: Some(linked_pdf.id),
    };
    let upserted = org_store.upsert_library_item(&item).await;
    upserted.expect("link pdf");
    let asked = r#"
# The key the item has stays when its DOI is added again.
POST {ws}/library/ingest/identifier
    {"identifier": "10.1000/reingest-vis", "visibility": "workspace"} => 201
    | /item/visibility is "workspace" | /item/citekey is "park2026reingest"
member: GET {ws}/library/items/{again} => 200 | /item/canOpenFile is true"#;
    steps.run(asked).await;
}

#[tokio::test]
async fn doi_arxiv_ingest_entitlement_gate_ssrf_and_bib_ris_import() {
    assert_doi_entitlement_gate().await;

    let ts = Setup::native().start().await.init_basic().await;
    let alice_id = ts.client.me().await.id;
    let org_id = org_of(&ts, &alice_id).await;
    let pdf = build_unicode_pdf(&["PostgreSQL 18 오픈액세스 논문 본문"]);
    let (mock_base, _hits, mock_handle) = start_mock_paper_remote(pdf).await;
    ts.app.set_paper_remote_override(Some(remote_at(mock_base)));
    let mut steps = Steps::of(&ts);
    let asked = r#"
POST {ws}/library/ingest/identifier
    {"identifier": "https://doi.org/10.48550/arXiv.2401.12345"} => 201
    | /pdfQueued is true | doi=/item/davNodeId
POST {ws}/library/ingest/identifier {"identifier": "arXiv:2401.12345"} => 201
    | /pdfQueued is true
POST {ws}/library/ingest/identifier {"identifier": "10.1000/evil-redirect"} => 201
    | /pdfQueued is false"#;
    steps.run(asked).await;

    assert_same_citekey_and_reingest_visibility(&ts, &mut steps, &org_id, &alice_id).await;

    let doi_node = steps.named("doi").to_owned();
    drain_dav_nodes(&ts, &org_id, &[doi_node]).await;
    let found = "GET {ws}/library/search?q=오픈액세스 => 200";
    let found = steps.run(found).await.value();
    assert_ne!(found["hits"].as_array().expect("hits").len(), 0);

    assert_ris_dedup_and_size_limit(&ts).await;
    mock_handle.abort();
    ts.teardown().await;
}

#[tokio::test]
async fn personal_space_refuses_doi_arxiv_ingest_with_zero_outbound_http() {
    let ts = Setup::native().start().await.init_basic().await;
    let pdf = build_unicode_pdf(&["never fetched"]);
    let (mock_base, hits, mock_handle) = start_mock_paper_remote(pdf).await;
    ts.app.set_paper_remote_override(Some(remote_at(mock_base)));

    let mut steps = Steps::of(&ts);
    let workspaces = steps.run("GET /users/me/workspaces => 200").await;
    let workspaces: Vec<Value> = workspaces.json();
    let personal = |w: &&Value| w["kind"].as_str() == Some("personal");
    let personal_ws = workspaces.iter().find(personal);
    let personal_ws = personal_ws.and_then(|w| w["id"].as_str());
    steps.name("own", personal_ws.expect("personal workspace id"));

    let asked = r#"
POST /w/{own}/library/ingest/identifier {"identifier": "arXiv:2401.12345"} => 404
POST /users/me/api-tokens {"name": "personal-paper-agent", "scope": "write",
    "workspaceIds": [], "allowPersonalSpace": true, "password": "{password}"} => 201"#;
    let issued: fvoci_model::IssuedApiToken = steps.run(asked).await.json();
    let agent = ts.client_with_token(&issued.token);
    let asked = r#"{"workspaceId": "{own}", "identifier": "10.48550/arXiv.2401.12345"}"#;
    let mcp_refused = refused(&agent, "paper_ingest_identifier", &steps.json(asked)).await;
    assert_eq!(mcp_refused["status"], 404, "{mcp_refused}");
    // Personal Space must make ZERO outbound HTTP requests on identifier ingest.
    assert_eq!(hits.load(Ordering::SeqCst), 0, "no outbound HTTP");

    mock_handle.abort();
    ts.teardown().await;
}

#[tokio::test]
async fn file_text_extracts_pdf_attachment_via_mcp_get_file_text() {
    let ts = Setup::native().start().await.init_basic().await;
    let board = ts.create_board(TEST_WORKSPACE_ID, Open).await;
    let pdf = build_unicode_pdf(&["카드 첨부 한국어 PDF 본문 테스트"]);
    let up = upload(&ts.client, &board.id, "attachment.pdf", &pdf).await;
    up.check_created();
    let file_id = uploaded_id(&up);
    let agent = agent_of(&ts, &ts.client, "read", &[TEST_WORKSPACE_ID]).await;
    let asked =
        json!({"workspaceId": TEST_WORKSPACE_ID, "containerId": board.id, "fileId": file_id});
    let text = called(&agent, "get_file_text", &asked).await;
    let found = text["searchText"].as_str().unwrap_or("");
    assert!(found.contains("한국어 PDF 본문"), "{text}");
    ts.teardown().await;
}
