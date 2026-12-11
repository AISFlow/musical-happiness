//! The papers likest one (`GET /w/{id}/library/similar`, MCP `paper_similar`): by the
//! vectors the job made of their pages, with the tests' fake embedding service. A member's
//! private paper is never among another member's, whether they ask by their own paper or
//! by its file; one shared with the workspace is. Asking sends nothing to the service; and
//! before the organization's model is active nothing is asked, and the answer says so, as
//! it does, in the search's time, where the vectors are held.

use fvoci_server::config::search::SearchSettings;
use reqwest::StatusCode;
use serde_json::{Value, json};

use super::fixtures::{build_unicode_pdf, build_zip};
use super::{bearer_post, dav_put_ok, drain_personal_files, resolve_test_org_id};
use crate::common::{Client, Setup, TEST_WORKSPACE_ID, TEST_WS, TestServer};
use crate::dav_client::issue_dav_token;
use crate::embedding_job::until_quiet;
use crate::fake_embedder::FakeEmbedder;
use crate::mcp::{agent_of, called};

/// The files of the papers like `asked` that `client` is answered with, and what the
/// answer says of the vectors.
async fn like(client: &Client, asked: &str) -> (Vec<String>, String) {
    let answer: Value = client
        .get(&format!("{TEST_WS}/library/similar?{asked}"))
        .await
        .ok_json();
    files_of(&answer)
}

fn files_of(answer: &Value) -> (Vec<String>, String) {
    let files = answer["hits"]
        .as_array()
        .expect("papers")
        .iter()
        .map(|paper| paper["davNodeId"].as_str().expect("a file").to_owned())
        .collect();
    let vectors = answer["vectors"].as_str().expect("a word").to_owned();
    (files, vectors)
}

/// The file of the item `key` of the caller's library.
async fn item(client: &Client, key: &str) -> String {
    let listed: Value = client
        .get(&format!("{TEST_WS}/library/items?scope=mine"))
        .await
        .ok_json();
    listed["items"]
        .as_array()
        .expect("items")
        .iter()
        .find(|item| item["itemKey"] == key)
        .and_then(|item| item["davNodeId"].as_str())
        .unwrap_or_else(|| panic!("the item {key}: {listed}"))
        .to_owned()
}

/// Alice's two papers of protein folding, one private and one shared with the workspace,
/// and Bob's own, private: the files of each.
struct Papers {
    private: String,
    shared: String,
    bobs: String,
}

async fn three_papers(ts: &TestServer) -> Papers {
    let (alice_id, org_id) = resolve_test_org_id(ts).await;
    let bob_id = ts.client2.me().await.id;
    let alice = issue_dav_token(
        &ts.client,
        json!({"name": "zotero", "scopes": ["dav", "library_sync"], "orgId": org_id}),
    )
    .await;
    let bob = issue_dav_token(
        &ts.client2,
        json!({"name": "zotero", "scopes": ["dav"], "orgId": org_id}),
    )
    .await;
    for (key, text) in [
        ("PRIV2345", "protein folding private draft"),
        ("SHRD2345", "protein folding shared review"),
    ] {
        let pdf = build_unicode_pdf(&[text]);
        let zip = build_zip(&[("paper.pdf", &pdf)]);
        let path = format!("/dav/personal/{key}.zip");
        dav_put_ok(ts, &alice.token, &path, zip, "application/zip").await;
    }
    let pdf = build_unicode_pdf(&["protein folding study of bob"]);
    dav_put_ok(
        ts,
        &bob.token,
        "/dav/personal/bob.pdf",
        pdf,
        "application/pdf",
    )
    .await;
    drain_personal_files(ts, &org_id, &alice_id, &["PRIV2345.zip", "SHRD2345.zip"]).await;
    drain_personal_files(ts, &org_id, &bob_id, &["bob.pdf"]).await;

    let share = json!({"items": [{"libraryId": "users/1", "itemKey": "SHRD2345"}], "visibility": "workspace"});
    let shared = bearer_post(
        ts,
        &alice.token,
        &format!("{TEST_WS}/library/visibility"),
        &share,
    )
    .await;
    assert_eq!(shared.0, StatusCode::OK, "{shared:?}");
    let bobs: Value = ts
        .client2
        .get(&format!("{TEST_WS}/library/search?q=bob&scope=mine"))
        .await
        .ok_json();
    Papers {
        private: item(&ts.client, "PRIV2345").await,
        shared: item(&ts.client, "SHRD2345").await,
        bobs: bobs["hits"][0]["davNodeId"]
            .as_str()
            .expect("bob's file")
            .to_owned(),
    }
}

#[tokio::test]
async fn a_private_paper_is_never_like_another_members_and_asking_sends_nothing() {
    let fake = FakeEmbedder::start().await;
    let ts = Setup::native()
        .search(SearchSettings {
            search_requests_per_second: 0,
            ..fake.settings()
        })
        .start()
        .await
        .init_basic()
        .await;
    let papers = three_papers(&ts).await;
    let bobs = format!("davNodeId={}", papers.bobs);
    assert_eq!(
        like(&ts.client2, &bobs).await,
        (vec![], "indexing".to_owned())
    );

    until_quiet(&ts).await;
    let heard = fake.heard().len();
    let (found, said) = like(&ts.client2, &bobs).await;
    assert_eq!(said, "on");
    assert_eq!(
        found,
        std::slice::from_ref(&papers.shared),
        "the shared paper alone"
    );
    let (found, _) = like(
        &ts.client2,
        &format!("itemKey=SHRD2345&ownerId={}", ts.client.me().await.id),
    )
    .await;
    assert!(!found.contains(&papers.private), "{found:?}");
    let (found, _) = like(&ts.client2, &format!("davNodeId={}", papers.private)).await;
    assert!(
        found.is_empty(),
        "a file Bob does not read has none like it: {found:?}"
    );
    ts.client2
        .get(&format!("{TEST_WS}/library/similar?itemKey=PRIV2345"))
        .await
        .check_not_found();

    let (found, _) = like(&ts.client, "itemKey=PRIV2345").await;
    assert_eq!(
        found,
        std::slice::from_ref(&papers.shared),
        "Alice's own, not Bob's"
    );
    let agent = agent_of(&ts, &ts.client2, "read", &[TEST_WORKSPACE_ID]).await;
    let answer = called(
        &agent,
        "paper_similar",
        &json!({"workspaceId": TEST_WORKSPACE_ID, "davNodeId": papers.bobs}),
    )
    .await;
    assert_eq!(files_of(&answer), (vec![papers.shared], "on".to_owned()));
    assert_eq!(
        fake.heard().len(),
        heard,
        "asking sent nothing to the service"
    );

    let vectors = crate::search_bounds::hold(&ts, "page_vectors").await;
    let sent = std::time::Instant::now();
    let held = like(&ts.client2, &format!("davNodeId={}", papers.bobs)).await;
    let took = sent.elapsed();
    vectors.await.expect("the hold ends");
    assert_eq!(held, (Vec::new(), "timeout".to_owned()), "none, and why");
    assert!(
        took < std::time::Duration::from_millis(4_500),
        "the search's time: {took:?}"
    );
}

#[tokio::test]
async fn similar_reports_indexing_for_unembedded_seed_and_validates_mcp_args() {
    let fake = FakeEmbedder::start().await;
    let ts = Setup::native()
        .search(SearchSettings {
            search_requests_per_second: 0,
            ..fake.settings()
        })
        .start()
        .await
        .init_basic()
        .await;
    let papers = three_papers(&ts).await;
    until_quiet(&ts).await;

    // Upload a brand-new paper while the org is already active, extract pages, but do NOT embed yet.
    let (alice_id, org_id) = resolve_test_org_id(&ts).await;
    let alice = issue_dav_token(
        &ts.client,
        json!({"name": "zotero", "scopes": ["dav"], "orgId": org_id}),
    )
    .await;
    let pdf = build_unicode_pdf(&["brand new protein folding preprint"]);
    dav_put_ok(
        &ts,
        &alice.token,
        "/dav/personal/fresh.pdf",
        pdf,
        "application/pdf",
    )
    .await;
    drain_personal_files(&ts, &org_id, &alice_id, &["fresh.pdf"]).await;
    let listed: Value = ts
        .client
        .get(&format!("{TEST_WS}/library/search?q=preprint&scope=mine"))
        .await
        .ok_json();
    let fresh_id = listed["hits"][0]["davNodeId"]
        .as_str()
        .expect("fresh file")
        .to_owned();

    // Another member does not read Alice's personal paper: asked by its file, the answer is
    // the one for a file that is not there, never whether a job is queued for it.
    let asked = |id: &str| format!("{TEST_WS}/library/similar?davNodeId={id}");
    let unreadable: Value = ts.client2.get(&asked(&fresh_id)).await.ok_json();
    let unknown: Value = ts
        .client2
        .get(&asked(&fvoci_model::new_id()))
        .await
        .ok_json();
    assert_eq!(
        unreadable, unknown,
        "a paper the caller does not read, its job queued, answers as no paper"
    );

    // Seed has no vector yet (its embedding job is queued) -> must report "indexing", not "on".
    // (Its job was queued, then, when the other member asked.)
    let (hits, said) = like(&ts.client, &format!("davNodeId={fresh_id}")).await;
    assert!(hits.is_empty(), "{hits:?}");
    assert_eq!(
        said, "indexing",
        "queued seed without vectors must report indexing"
    );

    // MCP `paper_similar` with neither itemKey nor davNodeId must return JSON-RPC -32602.
    let agent = agent_of(&ts, &ts.client2, "read", &[TEST_WORKSPACE_ID]).await;
    let bad = crate::mcp::send(
        &agent,
        &crate::mcp::request(
            "tools/call",
            &json!({"name": "paper_similar", "arguments": {"workspaceId": TEST_WORKSPACE_ID}}),
        ),
    )
    .await
    .ok_json::<Value>();
    assert_eq!(
        bad["error"]["code"],
        json!(-32602),
        "missing both itemKey and davNodeId must be InvalidParams (-32602): {bad}"
    );

    // MCP `paper_similar` with whitespace-only itemKey falls back to davNodeId.
    let trimmed = called(
        &agent,
        "paper_similar",
        &json!({"workspaceId": TEST_WORKSPACE_ID, "itemKey": "   ", "davNodeId": papers.bobs}),
    )
    .await;
    assert_eq!(files_of(&trimmed), (vec![papers.shared], "on".to_owned()));
}

#[tokio::test]
async fn similar_enforces_rate_limit_before_item_lookup() {
    let fake = FakeEmbedder::start().await;
    let ts = Setup::native()
        .search(SearchSettings {
            search_requests_per_second: 1,
            ..fake.settings()
        })
        .start()
        .await
        .init_basic()
        .await;
    // Exhaust the 1 req/s (+ burst) allowance.
    let mut statuses = Vec::new();
    for _ in 0..6 {
        let resp = ts
            .client
            .get(&format!("{TEST_WS}/library/similar?itemKey=MISS0001"))
            .await;
        statuses.push(resp.status);
    }
    assert!(
        statuses.contains(&StatusCode::TOO_MANY_REQUESTS),
        "rate limit must reject missing itemKey with 429 before item lookup: {statuses:?}"
    );
}
