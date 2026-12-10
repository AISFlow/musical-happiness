//! The papers in the workspace's one search (26A): found with the cards for a session of
//! one who works in the workspace, each at its page, ranked among them; never for a
//! personal API token, nor by the assistant's tool (`search_workspace`), which reach no
//! paper, nor for a guest; of another's, only what they shared with the workspace. A
//! scope and a kind that say otherwise of each other are 400.

use fvoci_model::{Container, ContainerVisibility, WorkspaceRole};
use serde_json::{Value, json};

use super::fixtures::build_unicode_pdf;
use super::{dav_put_ok, drain_dav_nodes, drain_personal_files, resolve_test_org_id};
use crate::boards::new_board;
use crate::common::{TEST_WORKSPACE_ID, TEST_WS};
use crate::content_search::{new_card, search_with, started};
use crate::dav_client::issue_dav_token;
use crate::mcp::{agent_of, called};

fn kinds(hits: &[Value]) -> Vec<&str> {
    hits.iter()
        .map(|hit| hit["kind"].as_str().unwrap_or_default())
        .collect()
}

#[tokio::test]
async fn the_one_search_finds_papers_at_their_page_for_a_session_alone() {
    let ts = started().await;
    let (alice_id, org_id) = resolve_test_org_id(&ts).await;
    let dav = issue_dav_token(
        &ts.client,
        json!({"name": "drive", "scopes": ["dav"], "orgId": org_id}),
    )
    .await;
    let pdf = build_unicode_pdf(&["표지와 목차", "형태소 분석기의 색인 실험 결과"]);
    dav_put_ok(
        &ts,
        &dav.token,
        "/dav/personal/experiment-notes.pdf",
        pdf,
        "application/pdf",
    )
    .await;
    drain_personal_files(&ts, &org_id, &alice_id, &["experiment-notes.pdf"]).await;
    let board: Container = ts
        .client
        .create_board(&new_board(
            TEST_WORKSPACE_ID,
            ContainerVisibility::Private,
            "회의록",
        ))
        .await
        .created_json();
    let card = new_card(&ts.client, &board.id, "색인 회의", "형태소 색인을 정리한다").await;
    let ask = |scope: &'static str| [("q", "색인"), ("scope", scope)];

    let all: Vec<Value> = search_with(&ts.client, TEST_WS, &[("q", "색인")])
        .await
        .ok_json();
    let mut found = kinds(&all);
    found.sort_unstable();
    assert_eq!(found, ["card", "paper"], "{all:?}");
    let paper = all
        .iter()
        .find(|hit| hit["kind"] == "paper")
        .expect("the paper");
    assert_eq!(paper["page"], 2, "{paper}");
    assert!(paper["paper"]["davNodeId"].is_string(), "{paper}");
    assert!(paper.get("containerId").is_none(), "{paper}");
    assert!(
        paper["snippet"]
            .as_array()
            .is_some_and(|parts| !parts.is_empty()),
        "{paper}"
    );

    let papers: Vec<Value> = search_with(&ts.client, TEST_WS, &ask("papers"))
        .await
        .ok_json();
    assert_eq!(kinds(&papers), ["paper"]);
    let boards: Vec<Value> = search_with(&ts.client, TEST_WS, &ask("boards"))
        .await
        .ok_json();
    assert_eq!(kinds(&boards), ["card"]);
    assert_eq!(boards[0]["id"], card.id.as_str());
    let wikis: Vec<Value> = search_with(&ts.client, TEST_WS, &ask("wikis"))
        .await
        .ok_json();
    assert!(wikis.is_empty(), "{wikis:?}");

    let contradicting = search_with(
        &ts.client,
        TEST_WS,
        &[("q", "색인"), ("scope", "papers"), ("kind", "card")],
    )
    .await;
    contradicting.check_bad_request();
    assert_eq!(
        contradicting.check_problem()["errors"][0]["parameter"],
        "kind"
    );
    let unknown = search_with(&ts.client, TEST_WS, &ask("everything")).await;
    unknown.check_bad_request();
    assert_eq!(unknown.check_problem()["errors"][0]["parameter"], "scope");

    // A token, and the assistant's tool through it: the cards alone.
    let reader = agent_of(&ts, &ts.client, "read", &[TEST_WORKSPACE_ID]).await;
    let by_token: Vec<Value> = search_with(&reader, TEST_WS, &[("q", "색인")])
        .await
        .ok_json();
    assert_eq!(kinds(&by_token), ["card"]);
    let papers_by_token: Vec<Value> = search_with(&reader, TEST_WS, &ask("papers"))
        .await
        .ok_json();
    assert!(papers_by_token.is_empty(), "{papers_by_token:?}");
    let said = called(
        &reader,
        "search_workspace",
        &json!({"workspaceId": TEST_WORKSPACE_ID, "q": "색인"}),
    )
    .await;
    let tool_hits = said["hits"].as_array().cloned().unwrap_or_default();
    assert_eq!(kinds(&tool_hits), ["card"], "{said}");
    ts.teardown().await;
}

/// The papers the search finds for `client`, of `scope`, for `q`.
async fn papers_found(client: &crate::common::Client, scope: &str, q: &str) -> Vec<Value> {
    let hits: Vec<Value> = search_with(client, TEST_WS, &[("q", q), ("scope", scope)])
        .await
        .ok_json();
    hits.into_iter()
        .filter(|hit| hit["kind"] == "paper")
        .collect()
}

#[tokio::test]
async fn a_member_finds_no_paper_of_another_but_what_is_shared_and_a_guest_finds_none() {
    let ts = started().await;
    let (alice_id, org_id) = resolve_test_org_id(&ts).await;
    let dav = issue_dav_token(
        &ts.client,
        json!({"name": "drive", "scopes": ["dav"], "orgId": org_id}),
    )
    .await;
    let mine = build_unicode_pdf(&["앨리스만 보는 형태소 실험"]);
    dav_put_ok(
        &ts,
        &dav.token,
        "/dav/personal/mine.pdf",
        mine,
        "application/pdf",
    )
    .await;
    drain_personal_files(&ts, &org_id, &alice_id, &["mine.pdf"]).await;
    let shared = build_unicode_pdf(&["함께 보는 형태소 실험"]);
    let shared_path = format!("/dav/w/{TEST_WORKSPACE_ID}/shared.pdf");
    dav_put_ok(&ts, &dav.token, &shared_path, shared, "application/pdf").await;
    let org_store = ts.app.store().for_org(&org_id).expect("the organization");
    let root = org_store
        .ensure_workspace_root(TEST_WORKSPACE_ID, &alice_id)
        .await
        .expect("the workspace's drive");
    let shared_node = org_store
        .resolve_dav_path(&root.id, &["shared.pdf"])
        .await
        .expect("the path")
        .target
        .expect("the shared paper");
    drain_dav_nodes(&ts, &org_id, std::slice::from_ref(&shared_node.id)).await;
    let bob = ts.add_user("bob-papers-member").await;
    let carol = ts.add_user("carol-papers-guest").await;
    let carol_id = carol.me().await.id;
    org_store
        .change_workspace_role(
            TEST_WORKSPACE_ID,
            &carol_id,
            (WorkspaceRole::Member, WorkspaceRole::Guest),
            &alice_id,
        )
        .await
        .expect("carol is a guest");

    let alices = papers_found(&ts.client, "papers", "형태소").await;
    let bobs = papers_found(&bob, "papers", "형태소").await;
    let bobs_everywhere = papers_found(&bob, "all", "형태소").await;
    let carols = papers_found(&carol, "papers", "형태소").await;
    let carols_everywhere = papers_found(&carol, "all", "형태소").await;
    ts.teardown().await;

    assert_eq!(alices.len(), 2, "her own and the shared: {alices:?}");
    for found in [&bobs, &bobs_everywhere] {
        assert_eq!(found.len(), 1, "the shared alone: {found:?}");
        assert_eq!(found[0]["paper"]["davNodeId"], shared_node.id.as_str());
    }
    assert!(carols.is_empty(), "a guest finds no paper: {carols:?}");
    assert!(carols_everywhere.is_empty(), "{carols_everywhere:?}");
}
