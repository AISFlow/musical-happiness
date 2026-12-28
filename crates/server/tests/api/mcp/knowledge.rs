//! What an agent is told of how notes hang together: what links to one, what names it
//! without a link, the graph of a workspace and the versions kept of a page; and nothing
//! of what the person does not read.

use serde_json::json;

use super::expansion::rpc_code;
use super::records::{each, here, in_workspace};
use crate::api_tokens::agent_writing;
use crate::common::{Setup, TEST_WORKSPACE_ID, TEST_WS, UNKNOWN_ID};
use crate::mcp::{agent_of, called, refused};
use crate::obsidian_vault::{page_of, says, text, wiki_of};
use crate::own_space::own_workspace;
use crate::references::let_read;

#[tokio::test]
async fn links_mentions_and_the_graph_hold_what_the_person_reads_and_nothing_else() {
    let ts = Setup::native().start().await.init_basic().await;
    let (owner, other) = (&ts.client, &ts.client2);
    let wiki = wiki_of(owner, TEST_WS, "Research").await;
    let ledger = page_of(owner, TEST_WS, &wiki, "Ledger").await;
    let linking = page_of(owner, TEST_WS, &wiki, "Linking").await;
    let naming = page_of(owner, TEST_WS, &wiki, "Naming").await;
    let link = json!({"type": "reference", "attrs": {"id": ledger}});
    let pages = format!("{TEST_WS}/wikis/{wiki}/pages");
    says(
        owner,
        &format!("{pages}/{linking}"),
        json!([text("see "), link]),
    )
    .await;
    says(
        owner,
        &format!("{pages}/{naming}"),
        json!([text("the ledger is due")]),
    )
    .await;
    // Another member reads the note, and links and names it where the person does not read.
    let_read(owner, &wiki, &other.me().await.id).await;
    let hidden = wiki_of(other, TEST_WS, "hidden-title").await;
    for content in [json!([link]), json!([text("a hidden ledger")])] {
        let page = page_of(other, TEST_WS, &hidden, "hidden-title").await;
        let page = format!("{TEST_WS}/wikis/{hidden}/pages/{page}");
        says(other, &page, content).await;
    }

    let agent = agent_of(&ts, owner, "read", &[TEST_WORKSPACE_ID]).await;
    let theirs = agent_of(&ts, other, "read", &[TEST_WORKSPACE_ID]).await;
    let item = here(&json!({"itemId": ledger}));
    for (tool, list, id, found) in [
        ("list_page_backlinks", "backlinks", "id", &linking),
        ("list_unlinked_mentions", "mentions", "sourceId", &naming),
    ] {
        let told = called(&agent, tool, &item).await;
        assert_eq!(each(&told, list, id), [found], "{told}");
        assert!(!told.to_string().contains("hidden"), "{told}");
        let told = called(&theirs, tool, &item).await;
        assert_eq!(each(&told, list, id).len(), 2, "theirs too: {told}");
        for nothing in [UNKNOWN_ID, "no-id"] {
            let nothing = here(&json!({"itemId": nothing}));
            assert_eq!(refused(&agent, tool, &nothing).await["status"], 404);
        }
    }

    let many = here(&json!({"itemId": ledger, "perPage": 201}));
    assert_eq!(rpc_code(&agent, "list_page_backlinks", &many).await, -32602);

    let graph = called(&agent, "get_workspace_graph", &here(&json!({}))).await;
    let ids = each(&graph, "nodes", "id");
    assert!(ids.contains(&&json!(ledger)) && ids.contains(&&json!(linking)));
    assert!(!graph.to_string().contains("hidden"), "{graph}");
    let around = json!({"focusId": ledger, "depth": 1, "kinds": ["page"]});
    let around = called(&agent, "get_workspace_graph", &here(&around)).await;
    let mut ids = each(&around, "nodes", "id");
    ids.sort_by_key(|id| id.as_str());
    let (ledger, linking) = (json!(ledger), json!(linking));
    let mut linked = vec![&ledger, &linking];
    linked.sort_by_key(|id| id.as_str());
    assert_eq!(ids, linked, "{around}");
    let one = called(&agent, "get_workspace_graph", &here(&json!({"limit": 1}))).await;
    assert_eq!(each(&one, "nodes", "id").len(), 1, "{one}");

    for wrong in [
        json!({"limit": 0}),
        json!({"limit": 501}),
        json!({"depth": 2}),
        json!({"depth": 3, "focusId": ledger}),
        json!({"focusId": ledger, "containerId": wiki}),
        json!({"kinds": ["diary"]}),
        json!({"kinds": vec!["page"; 9]}),
    ] {
        let code = rpc_code(&agent, "get_workspace_graph", &here(&wrong)).await;
        assert_eq!(code, -32602, "{wrong}");
    }
    let own = own_workspace(owner).await.id;
    let of_own = refused(
        &agent,
        "get_workspace_graph",
        &in_workspace(&own, &json!({})),
    )
    .await;
    assert_eq!(of_own["status"], 404, "{of_own}");
    ts.teardown().await;
}

#[tokio::test]
async fn the_versions_of_a_page_are_listed_by_who_reads_it() {
    let ts = Setup::native().start().await.init_basic().await;
    let wiki = wiki_of(&ts.client, TEST_WS, "Research").await;
    let page = page_of(&ts.client, TEST_WS, &wiki, "Plan").await;
    let path = format!("{TEST_WS}/wikis/{wiki}/pages/{page}");
    says(&ts.client, &path, json!([text("a private draft")])).await;
    let writer = agent_writing(&ts, &ts.client).await;
    says(&writer, &path, json!([text("rewritten")])).await;

    let agent = agent_of(&ts, &ts.client, "read", &[TEST_WORKSPACE_ID]).await;
    let asked = json!({"wikiId": wiki, "pageId": page});
    let told = called(&agent, "list_page_revisions", &here(&asked)).await;
    assert_eq!(told["title"], "Plan");
    assert_eq!(
        each(&told, "revisions", "cause"),
        ["agent", "auto"],
        "{told}"
    );
    let newest = &told["revisions"][0];
    assert_eq!(newest["agentTokenName"], "agent", "{told}");
    assert_eq!(newest["editors"], json!([ts.client.me().await.id]));
    assert!(newest["keptAt"].is_i64(), "{told}");
    assert!(!told.to_string().contains("draft"), "no body: {told}");
    let one = json!({"wikiId": wiki, "pageId": page, "limit": 1});
    let one = called(&agent, "list_page_revisions", &here(&one)).await;
    assert_eq!(each(&one, "revisions", "cause"), ["agent"]);
    assert_eq!(one["total"], 2, "{one}");
    for limit in [0, 101] {
        let wrong = here(&json!({"wikiId": wiki, "pageId": page, "limit": limit}));
        assert_eq!(
            rpc_code(&agent, "list_page_revisions", &wrong).await,
            -32602
        );
    }

    let stranger = agent_of(&ts, &ts.client2, "read", &[TEST_WORKSPACE_ID]).await;
    let problem = refused(&stranger, "list_page_revisions", &here(&asked)).await;
    assert!(
        problem["status"] == 403 || problem["status"] == 404,
        "{problem}"
    );
    ts.teardown().await;
}
