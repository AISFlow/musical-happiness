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
use fvoci_model::WorkspaceRole;
use fvoci_model::paper::{IngestStatus, SkipReason};
use reqwest::StatusCode;
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use crate::common::{Client, ROOT_WORKSPACE_ID, Setup, TEST_WORKSPACE_ID, TEST_WS, TestServer};
use crate::dav_client::{dav_send, issue_dav_token};
use crate::mcp::agent_of;
use crate::steps::Steps;
use fixtures::{
    build_encrypted_pdf, build_raw_name_zip, build_scanned_no_text_pdf, build_symlink_zip,
    build_unicode_pdf, build_zip, build_zip_bomb, zotero_zb64_name,
};

pub(crate) async fn dav_put_ok(ts: &TestServer, token: &str, path: &str, body: Vec<u8>, ct: &str) {
    let headers = [("content-type", ct)];
    let resp = dav_send(&ts.base_url, "PUT", path, Some(token), &headers, body).await;
    let (status, told) = (resp.status, resp.text());
    let put = status == StatusCode::CREATED || status == StatusCode::NO_CONTENT;
    assert!(put, "PUT {path} failed with {status}: {told}");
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
            let info = org_store.get_library_ingest_info(id).await;
            let status = info.expect("ingest info").status;
            all_settled &= !matches!(status, IngestStatus::Pending | IngestStatus::Running);
        }
        if all_settled {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    panic!("paper ingest jobs did not settle for nodes {node_ids:?}");
}

/// The node of a file at the root of a person's own drive.
async fn personal_node(ts: &TestServer, org_id: &str, user_id: &str, name: &str) -> String {
    let org_store = ts.app.store().for_org(org_id).expect("org store");
    let root = org_store.ensure_personal_root(user_id).await;
    let root = root.expect("personal root").id;
    let found = org_store.resolve_dav_path(&root, &[name]).await;
    let node = found.expect("lookup").target;
    node.unwrap_or_else(|| panic!("missing personal DAV node {name}"))
        .id
}

pub(super) async fn drain_personal_files(
    ts: &TestServer,
    org_id: &str,
    user_id: &str,
    names: &[&str],
) {
    let mut ids = Vec::with_capacity(names.len());
    for name in names {
        ids.push(personal_node(ts, org_id, user_id, name).await);
    }
    drain_dav_nodes(ts, org_id, &ids).await;
}

async fn resolve_test_org_id(ts: &TestServer) -> (String, String) {
    let alice_id = ts.client.me().await.id;
    let store = ts.app.store();
    let entry = store.resolve_workspace(&alice_id, TEST_WORKSPACE_ID).await;
    (alice_id, entry.expect("ws").expect("ws").org_id)
}

/// Alice, the first user, and her papers: `{alice}` and `{org}` are named in the steps,
/// and Bob, the second user, is `member`.
struct Papers {
    ts: TestServer,
    steps: Steps,
    alice_id: String,
    org_id: String,
    /// A token of hers for WebDAV alone.
    dav_only: String,
}

impl Papers {
    async fn start() -> Self {
        let ts = Setup::native().start().await.init_basic().await;
        let (alice_id, org_id) = resolve_test_org_id(&ts).await;
        let mut steps = Steps::of(&ts);
        steps.name("alice", &alice_id);
        steps.name("org", &org_id);
        let mut papers = Self {
            ts,
            steps,
            alice_id,
            org_id,
            dav_only: String::new(),
        };
        papers.dav_only = papers.dav_token(&papers.ts.client, &["dav"], None).await;
        papers
    }

    async fn dav_token(&self, of: &Client, scopes: &[&str], workspace: Option<&str>) -> String {
        let mut asked = json!({"name": "papers", "scopes": scopes, "orgId": self.org_id});
        if let Some(workspace) = workspace {
            asked["workspaceId"] = json!(workspace);
        }
        issue_dav_token(of, asked).await.token
    }

    /// Puts each file at its path under `/dav/`, as of the type its name says.
    async fn put(&self, files: Vec<(&str, Vec<u8>)>) {
        for (path, bytes) in files {
            let kind = match path.rsplit('.').next() {
                Some("pdf") => "application/pdf",
                Some("zip") => "application/zip",
                Some("prop") => "application/xml",
                _ => "text/csv",
            };
            let path = format!("/dav/{path}");
            dav_put_ok(&self.ts, &self.dav_only, &path, bytes, kind).await;
        }
    }

    /// Waits until these files of her own drive were read.
    async fn read(&self, names: &[&str]) {
        drain_personal_files(&self.ts, &self.org_id, &self.alice_id, names).await;
    }

    /// The node of a file at the root of the workspace's drive.
    async fn workspace_node(&self, name: &str) -> String {
        let store = self.ts.app.store().for_org(&self.org_id).expect("org");
        let root = store.ensure_workspace_root(TEST_WORKSPACE_ID, &self.alice_id);
        let root = root.await.expect("ws root").id;
        let found = store.resolve_dav_path(&root, &[name]).await;
        found.expect("lookup").target.expect("a node").id
    }
}

#[tokio::test]
async fn dav_and_zotero_ingest_search_snippets_pages_and_purge() {
    let mut papers = Papers::start().await;
    let zotero_pdf = build_unicode_pdf(&["협력사는 계약 조항을 분석한다"]);
    let zotero_zip = build_zip(&[
        ("._junk.pdf", b"not a pdf"),
        (".DS_Store", b"junk"),
        ("__MACOSX/hidden.pdf", b"junk"),
        (".zotero-ft-info", b"meta"),
        (&zotero_zb64_name("한국어_논문.pdf"), &zotero_pdf),
    ]);
    let prop =
        b"<properties version=\"1\"><mtime>1700000000000</mtime><hash>abc123</hash></properties>";
    let (cp949_name, _, _) = EUC_KR.encode("한글논문.pdf");
    let cp949_pdf = build_unicode_pdf(&["전통 한국어 형태소 색인 테스트"]);
    let korean = build_unicode_pdf(&[
        "비공개 논문 검토 보고서 요약",
        "인공지능 자연어 처리 핵심 실험 결과",
        "PostgreSQL 18 기반 논문 검색 아키텍처",
    ]);
    let plain = build_unicode_pdf(&["공개 문서 일반 안내서"]);
    let files = vec![
        ("personal/korean-rag.pdf", korean),
        ("personal/plain-public.pdf", plain),
        ("personal/ABCD2345.prop", prop.to_vec()),
        ("personal/ABCD2345.zip", zotero_zip),
        (
            "personal/EFGH6789.zip",
            build_raw_name_zip(&cp949_name, &cp949_pdf),
        ),
    ];
    papers.put(files).await;
    let read = "korean-rag.pdf plain-public.pdf ABCD2345.zip EFGH6789.zip";
    papers.read(&read.split(' ').collect::<Vec<_>>()).await;

    let agent = agent_of(&papers.ts, &papers.ts.client, "read", &[TEST_WORKSPACE_ID]).await;
    papers.steps.person("agent", &agent);
    // The snippet is the original in NFC, and `비공개` is not found in the document that is
    // `공개`. Ten pages are read at once and no more.
    let asked = r#"
GET {ws}/library/search?q=자연어 => 200 | node=/hits/0/davNodeId | /hits/0/pageNumber is 2
  | /hits/0/snippet with 자연어 처리 | /hits/0/highlights/0 not null
GET {ws}/library/search?q=비공개 => 200 | /hits len 1
GET {ws}/library/search?q=협력사 => 200 | /hits/0 not null
GET {ws}/library/search?q=형태소 => 200 | /hits/0 not null
GET {ws}/library/pages?davNodeId={node}&fromPage=1&toPage=3 => 200 | /pages len 3
GET {ws}/library/pages?davNodeId={node}&fromPage=1&toPage=12 => 400
agent: TOOL paper_search {"workspaceId": "{workspace}", "query": "아키텍처"} => 200 | /hits/0/pageNumber is 3
agent: TOOL paper_read_pages {"workspaceId": "{workspace}", "davNodeId": "{node}", "fromPage": 2, "toPage": 3}
  => 200 | /pages len 2
agent: MISCALL paper_read_pages {"workspaceId": "{workspace}", "davNodeId": "{node}", "fromPage": 1, "toPage": 11}
  => 200 | /code is -32602"#;
    papers.steps.run(asked).await;
    // Replaced, it is no longer found by what it said.
    let replaced = build_unicode_pdf(&["완전히 새로운 교체 문서"]);
    papers
        .put(vec![("personal/korean-rag.pdf", replaced)])
        .await;
    let asked = "GET {ws}/library/search?q=자연어 => 200 | /hits is []";
    papers.steps.run(asked).await;
    papers.ts.teardown().await;
}

#[tokio::test]
async fn hostile_pdfs_and_zotero_zips_record_skip_reasons_and_survive() {
    use IngestStatus::{DeadLetter, Skipped};
    let mut papers = Papers::start().await;
    let corrupt = b"%PDF-1.7\nnot valid pdf".to_vec();
    let escaping = build_zip(&[("../evil.pdf", b"%PDF-1.7")]);
    let files = vec![
        ("personal/encrypted.pdf", build_encrypted_pdf()),
        ("personal/scanned.pdf", build_scanned_no_text_pdf()),
        ("personal/corrupt.pdf", corrupt),
        ("personal/SXZP2345.zip", escaping),
        ("personal/SYMX2345.zip", build_symlink_zip()),
        ("personal/BMBZ2345.zip", build_zip_bomb()),
    ];
    papers.put(files).await;
    let ended = [
        ("encrypted.pdf", Skipped, Some(SkipReason::Encrypted)),
        ("scanned.pdf", Skipped, Some(SkipReason::ScannedNoText)),
        ("corrupt.pdf", Skipped, Some(SkipReason::NotAPdf)),
        ("SXZP2345.zip", DeadLetter, None),
        ("SYMX2345.zip", DeadLetter, None),
        ("BMBZ2345.zip", DeadLetter, None),
    ];
    papers.read(&ended.map(|(name, ..)| name)).await;
    let asked = "GET {ws}/library/search?q=evil => 200 | /hits is []";
    papers.steps.run(asked).await;
    let store = papers.ts.app.store().for_org(&papers.org_id).expect("org");
    for (name, status, reason) in ended {
        let node = personal_node(&papers.ts, &papers.org_id, &papers.alice_id, name).await;
        let info = store.get_library_ingest_info(&node).await;
        let info = info.expect("ingest info");
        assert_eq!(info.status, status, "{name}");
        if reason.is_some() {
            assert_eq!(info.skip_reason, reason, "{name}");
        }
    }
    papers.ts.teardown().await;
}

#[tokio::test]
async fn private_by_default_visibility_and_bearer_library_sync_contract() {
    let mut papers = Papers::start().await;
    let (alice, bob) = (&papers.ts.client, &papers.ts.client2);
    let sync = papers.dav_token(alice, &["dav", "library_sync"], None);
    let sync = sync.await;
    let elsewhere = papers.dav_token(alice, &["library_sync"], Some(ROOT_WORKSPACE_ID));
    let people = [
        ("sync", papers.ts.client_with_token(&sync)),
        ("dav-only", papers.ts.client_with_token(&papers.dav_only)),
        ("elsewhere", papers.ts.client_with_token(&elsewhere.await)),
        (
            "pat",
            agent_of(&papers.ts, alice, "write", &[TEST_WORKSPACE_ID]).await,
        ),
        (
            "bobs-agent",
            agent_of(&papers.ts, bob, "read", &[TEST_WORKSPACE_ID]).await,
        ),
    ];
    for (who, client) in &people {
        papers.steps.person(who, client);
    }
    let pdf = build_unicode_pdf(&["은밀한 비공개 연구 노트 내용"]);
    let zip = build_zip(&[("secret.pdf", &pdf)]);
    papers.put(vec![("personal/PRIV2345.zip", zip)]).await;
    papers.read(&["PRIV2345.zip"]).await;
    // Private until its owner shares it: Bob finds nothing of it and shares nothing, and a
    // token that is not for the library of this workspace is refused.
    let asked = r#"
GET {ws}/library/items => 200 | item=/items/0/itemKey | node=/items/0/davNodeId
member: GET {ws}/library/items => 200 | /total is 0
member: GET {ws}/library/items/{item} => 404
member: GET {ws}/library/pages?itemKey={item}&fromPage=1&toPage=1 => 404
member: GET {ws}/library/files/{node} => 404
bobs-agent: TOOL paper_search {"workspaceId": "{workspace}", "query": "은밀한"} => 200 | /hits is []"#;
    papers.steps.run(asked).await;
    let item = papers.steps.named("item");
    let shared =
        json!({"items": [{"libraryId": "users/1", "itemKey": item}], "visibility": "workspace"});
    papers.steps.name("shared", shared.to_string());
    let asked = r#"
member: POST {ws}/library/visibility {shared} => 200 | /updated is 0
dav-only, pat, elsewhere: POST {ws}/library/visibility {shared} => 403
sync: POST {ws}/library/visibility {shared} => 200 | is {"updated": 1, "rekeyed": []}
member: GET {ws}/library/pages?itemKey={item}&ownerId={alice}&libraryId=users/1&fromPage=1&toPage=1
  => 200 | /pages len 1
member: GET {ws}/library/backlinks?itemKey={item}&ownerId={alice}&libraryId=users/1 => 200 | /backlinks is []
member: GET {ws}/library/search?q=은밀한 => 200 | /hits len 1 | found=/hits/0/davNodeId"#;
    papers.steps.run(asked).await;
    // A body of `library_sync` may be larger than 64 KiB.
    let padded = format!("{}{shared}", " ".repeat(70 * 1024));
    let asked = people[0].1.request(
        reqwest::Method::POST,
        &format!("{TEST_WS}/library/visibility"),
    );
    let asked = asked.header("content-type", "application/json");
    Client::send(asked.body(padded)).await.check_ok();
    let asked = "member: GET {ws}/library/files/{found} => 200";
    let zipped = papers.steps.run(asked).await;
    assert!(zipped.body.starts_with(b"PK\x03\x04"));
    let asked = r#"
sync: POST {ws}/library/visibility {"items": [{"libraryId": "users/1", "itemKey": "{item}"}], "visibility": "owner"}
  => 200 | is {"updated": 1, "rekeyed": []}
member: GET {ws}/library/items/{item} => 404"#;
    papers.steps.run(asked).await;
    papers.ts.teardown().await;
}

#[tokio::test]
async fn guest_blocked_on_all_library_routes_mcp_and_non_pdf_downloads() {
    let mut papers = Papers::start().await;
    papers.steps.new_person(&papers.ts, "carol").await;
    let carol = papers.steps.client("carol").clone();
    // Mint an MCP token while Carol is still a Member, then demote her to Guest so we prove
    // live role enforcement blocks MCP paper tools even on a pre-existing PAT.
    let agent = agent_of(&papers.ts, &carol, "write", &[TEST_WORKSPACE_ID]).await;
    papers.steps.person("carols-agent", &agent);
    let store = papers.ts.app.store().for_org(&papers.org_id).expect("org");
    let demoted = (WorkspaceRole::Member, WorkspaceRole::Guest);
    let carol_id = papers.steps.named("carol");
    let demoted =
        store.change_workspace_role(TEST_WORKSPACE_ID, carol_id, demoted, &papers.alice_id);
    demoted.await.expect("demote carol");
    let sync = papers.dav_token(&carol, &["library_sync"], None).await;
    let sync = papers.ts.client_with_token(&sync);
    papers.steps.person("carols-sync", &sync);

    let [pdf, csv] = ["confidential.pdf", "salary.csv"];
    let [pdf_path, csv_path] = [pdf, csv].map(|name| format!("w/{TEST_WORKSPACE_ID}/{name}"));
    let secret = build_unicode_pdf(&["기밀 워크스페이스 드라이브 문건"]);
    let shared = build_unicode_pdf(&["공유 학술 논문 본문"]);
    let files = vec![
        (&*pdf_path, secret),
        (&*csv_path, b"alice,100000\n".to_vec()),
        (
            "personal/GUST2345.zip",
            build_zip(&[("shared.pdf", &shared)]),
        ),
    ];
    papers.put(files).await;
    papers.read(&["GUST2345.zip"]).await;
    for (called, name) in [("pdf", pdf), ("csv", csv)] {
        let node = papers.workspace_node(name).await;
        papers.steps.name(called, node);
    }
    let pdf = papers.steps.named("pdf").to_owned();
    drain_dav_nodes(&papers.ts, &papers.org_id, &[pdf]).await;

    // Carol, an editor of a board, reads the citation of a card on it as it was made, and
    // nothing of the library behind it, however she asks.
    let asked = r#"
GET {ws}/library/files/{csv} => 404
POST {ws}/library/visibility {"items": [{"libraryId": "users/1", "itemKey": "GUST2345"}], "visibility": "workspace"}
  => 200
POST {ws}/boards {"visibility": "open"} => 201 | b=/id
POST {ws}/boards/{b}/cards {"title": "Invited Board Card"} => 201 | c=/id
POST {ws}/containers/{b}/members {"userId": "{carol}", "role": "editor"} => 200
POST {ws}/cards/{c}/citations {"itemKey": "GUST2345", "page": 1, "quote": "public quote"} => 201
carol: GET {ws}/library/items => 404
carol: GET {ws}/library/items/GUST2345 => 404
carol: GET {ws}/library/search?q=기밀 => 404
carol: GET {ws}/library/pages?davNodeId={pdf}&fromPage=1&toPage=1 => 404
carol: GET {ws}/library/files/{pdf} => 404
carol: GET {ws}/library/backlinks?itemKey=GUST2345 => 404
carol, carols-sync: POST {ws}/library/visibility
  {"items": [{"libraryId": "users/1", "itemKey": "GUST2345"}], "visibility": "owner"} => 404
carol: POST {ws}/library/ingest/identifier {"identifier": "arXiv:2401.12345"} => 404
carols-agent: TOOL paper_search {"workspaceId": "{workspace}", "query": "기밀"} => 404
carols-agent: TOOL paper_read_pages
  {"workspaceId": "{workspace}", "davNodeId": "{pdf}", "fromPage": 1, "toPage": 1} => 404
carols-agent: TOOL paper_ingest_identifier {"workspaceId": "{workspace}", "identifier": "arXiv:2401.12345"} => 404
carol: GET {ws}/cards/{c}/citations => 200 | len 1 | /0/canOpenFile is false | /0/ownerId is null
  | /0/davNodeId is null
carol: POST {ws}/cards/{c}/citations {"ownerId": "{alice}", "libraryId": "users/1", "itemKey": "GUST2345"} => 404
carol: POST {ws}/cards/{c}/citations {"davNodeId": "{pdf}"} => 404"#;
    papers.steps.run(asked).await;
    let path = format!("{TEST_WS}/library/import/bibliography");
    let import = carol.request(reqwest::Method::POST, &path);
    let import = import.header("Content-Type", "text/plain");
    let import = import.body("@article{g1, title={Guest}, year={2026}}");
    Client::send(import).await.check_not_found();
    papers.ts.teardown().await;
}
