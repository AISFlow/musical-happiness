//! The local graph of a card, a page or a unit (`getWorkspaceGraph` with `focusId`):
//! what is one link away from it, or two, under the rules of the whole graph. A focus the
//! reader does not read, one in a diary, in the trash, of a kind not asked for and none
//! at all are answered alike, and what links to what the reader does not read changes no
//! byte of the answer.

use fvoci_model::GRAPH_LOCAL_MAX_NODES;
use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::blocks::trash_card;
use crate::common::{ApiResponse, Client, Setup, TEST_WORKSPACE_ID, TEST_WS, UNKNOWN_ID};
use crate::diaries::{a_diary, text_of, written};
use crate::references::{HIDDEN, made};
use crate::references_to::{card_names, card_of, comment_naming, page_names};

/// The local graph around `focus` as `client` reads it, with more of the query (empty,
/// or from `&`).
async fn around(client: &Client, focus: &str, more: &str) -> ApiResponse {
    client
        .get(&format!("{TEST_WS}/graph?focusId={focus}{more}"))
        .await
}

/// The identifiers, sorted.
fn sorted(ids: &[&str]) -> Vec<String> {
    let mut ids: Vec<String> = ids.iter().map(|&id| id.to_owned()).collect();
    ids.sort_unstable();
    ids
}

/// The identifiers of the nodes of a graph, sorted.
fn node_ids(graph: &Value) -> Vec<String> {
    let ids: Vec<&str> = graph["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .filter_map(|node| node["id"].as_str())
        .collect();
    sorted(&ids)
}

/// The edges of a graph as (source, target), sorted.
fn edges(graph: &Value) -> Vec<(String, String)> {
    let mut edges: Vec<(String, String)> = graph["edges"]
        .as_array()
        .expect("edges")
        .iter()
        .map(|edge| {
            let end = |member: &str| edge[member].as_str().expect("an end").to_owned();
            (end("sourceId"), end("targetId"))
        })
        .collect();
    edges.sort_unstable();
    edges
}

/// The edges, given as (source, target), sorted.
fn pairs(given: &[(&str, &str)]) -> Vec<(String, String)> {
    let mut pairs: Vec<(String, String)> = given
        .iter()
        .map(|&(source, target)| (source.to_owned(), target.to_owned()))
        .collect();
    pairs.sort_unstable();
    pairs
}

/// A refusal without what differs from one request to another.
fn comparable(response: &ApiResponse) -> (StatusCode, Value) {
    let mut body = response.value();
    if let Value::Object(members) = &mut body {
        members.remove("requestId");
        members.remove("instance");
    }
    (response.status, body)
}

#[tokio::test]
async fn a_local_graph_reaches_one_link_away_or_two() {
    let th = Setup::native().start().await.init_basic().await;
    let owner = &th.client;
    let open = made(owner, TEST_WS, "open", "open").await;
    let second = card_of(owner, TEST_WS, &open.board, "second").await;
    let third = card_of(owner, TEST_WS, &open.board, "third").await;
    let far = card_of(owner, TEST_WS, &open.board, "far").await;
    // card → page → second → third → far, and card → second
    card_names(owner, TEST_WS, &open.card, &[&open.page, &second]).await;
    page_names(owner, TEST_WS, &open, &[&second]).await;
    card_names(owner, TEST_WS, &second, &[&third]).await;
    card_names(owner, TEST_WS, &third, &[&far]).await;
    let reader = &th.client2;

    let one = around(reader, &open.page, "").await;
    one.check_ok();
    let value = one.value();
    assert_eq!(
        node_ids(&value),
        sorted(&[&open.card, &open.page, &second]),
        "what names it and what it names: {value}"
    );
    assert_eq!(
        edges(&value),
        pairs(&[
            (&open.card, &open.page),
            (&open.page, &second),
            (&open.card, &second)
        ]),
        "a link between two blocks one link away is an edge too"
    );
    assert_eq!(value["truncated"], false);
    let asked_one = around(reader, &open.page, "&depth=1").await;
    assert_eq!(asked_one.text(), one.text(), "one link away unless asked");

    let two = around(reader, &open.page, "&depth=2").await.value();
    assert_eq!(
        node_ids(&two),
        sorted(&[&open.card, &open.page, &second, &third]),
        "{two}"
    );
    assert_eq!(
        edges(&two),
        pairs(&[
            (&open.card, &open.page),
            (&open.page, &second),
            (&open.card, &second),
            (&second, &third)
        ])
    );

    // What a comment on a card names, the card names.
    comment_naming(owner, &open.board, &far, &[&open.page]).await;
    let commented = around(reader, &open.page, "").await.value();
    assert!(node_ids(&commented).contains(&far), "{commented}");
    assert!(
        edges(&commented).contains(&(far.clone(), open.page.clone())),
        "{commented}"
    );
    th.teardown().await;
}

#[tokio::test]
async fn a_local_graph_tells_nothing_of_what_the_reader_does_not_read() {
    let th = Setup::native().start().await.init_basic().await;
    let (owner, reader) = (&th.client, &th.client2);
    let open = made(owner, TEST_WS, "open", "open").await;
    let private = made(owner, TEST_WS, "private", HIDDEN).await;
    let before = around(reader, &open.card, "&depth=2").await;
    before.check_ok();
    card_names(owner, TEST_WS, &open.card, &[&private.card, &private.page]).await;
    page_names(owner, TEST_WS, &private, &[&open.card]).await;
    comment_naming(owner, &private.board, &private.card, &[&open.card]).await;

    let after = around(reader, &open.card, "&depth=2").await;
    after.check_ok();
    let text = after.text();
    for hidden in [
        HIDDEN,
        &private.board,
        &private.card,
        &private.wiki,
        &private.page,
    ] {
        assert!(!text.contains(hidden), "{hidden} is told: {text}");
    }
    assert_eq!(text, before.text(), "the graph is the same");
    let owners = around(owner, &open.card, "").await.value();
    assert!(node_ids(&owners).contains(&private.page), "{owners}");

    let nothing = around(reader, UNKNOWN_ID, "").await;
    assert_eq!(nothing.status, StatusCode::NOT_FOUND);
    let gone = card_of(owner, TEST_WS, &open.board, "gone").await;
    trash_card(owner, &open.board, &gone)
        .await
        .check_no_content();
    for focus in [private.card.as_str(), &private.page, &gone, "not-an-id"] {
        for more in ["", "&depth=2"] {
            let asked = around(reader, focus, more).await;
            assert_eq!(comparable(&asked), comparable(&nothing), "{focus}{more}");
        }
    }
    // A page asked for with the kinds of a board is no focus of that graph.
    let page = around(reader, &open.page, "&kinds=board,card").await;
    assert_eq!(comparable(&page), comparable(&nothing));
    th.teardown().await;
}

#[tokio::test]
async fn a_diary_entry_is_no_node_nor_focus_of_a_local_graph() {
    let th = Setup::native().start().await.init_basic().await;
    let owner = &th.client;
    let own = crate::own_space::own_workspace(owner).await.id;
    let diary = a_diary(owner, &format!("/w/{own}")).await;
    let entry = written(owner, &diary, &json!({"date": "2024-03-01"})).await;
    let entry_id = text_of(&entry, "id");
    let open = made(owner, TEST_WS, "open", "open").await;
    let before = around(owner, &open.card, "&depth=2").await;
    before.check_ok();
    let naming = format!("{TEST_WS}/references/to/{}", open.card);
    let named_before = owner.get(&naming).await;
    named_before.check_ok();
    // The card names the entry, and the entry names and shows the card.
    card_names(owner, TEST_WS, &open.card, &[&entry_id]).await;
    let body = json!({"type": "doc", "content": [
        {"type": "paragraph", "content": [{"type": "reference", "attrs": {"id": open.card}}]},
        {"type": "transclusion", "attrs": {"id": open.card}},
    ]});
    owner
        .patch(
            &format!("{diary}/entries/{entry_id}"),
            &json!({"readAt": entry["updatedAt"], "body": body}),
        )
        .await
        .check_ok();

    let after = around(owner, &open.card, "&depth=2").await;
    assert!(!after.text().contains(&entry_id), "{}", after.text());
    assert_eq!(after.text(), before.text(), "the graph is the same");
    let named_after = owner.get(&naming).await;
    assert_eq!(named_after.text(), named_before.text(), "nothing names it");
    let nothing = around(owner, UNKNOWN_ID, "").await;
    for more in ["", "&depth=2"] {
        let asked = around(owner, &entry_id, more).await;
        assert_eq!(comparable(&asked), comparable(&nothing), "{more}");
    }
    // The own space, where the diary is, has no graph at all.
    let in_own = owner
        .get(&format!("/w/{own}/graph?focusId={entry_id}"))
        .await;
    let no_workspace = owner
        .get(&format!("/w/{UNKNOWN_ID}/graph?focusId={entry_id}"))
        .await;
    assert_eq!(in_own.status, StatusCode::NOT_FOUND);
    assert_eq!(comparable(&in_own), comparable(&no_workspace));
    th.teardown().await;
}

#[tokio::test]
async fn a_local_graph_is_asked_for_rightly_and_cut_at_its_most_nodes() {
    let th = Setup::native().start().await.init_basic().await;
    let (owner, reader) = (&th.client, &th.client2);
    let open = made(owner, TEST_WS, "open", "open").await;
    for query in [
        format!("?focusId={}&depth=0", open.card),
        format!("?focusId={}&depth=3", open.card),
        format!("?focusId={}&depth=x", open.card),
        format!("?focusId={}&depth=1.0", open.card),
        format!("?focusId={}&containerId={}", open.card, open.board),
        "?depth=1".to_owned(),
    ] {
        let asked = reader.get(&format!("{TEST_WS}/graph{query}")).await;
        assert_eq!(asked.status, StatusCode::BAD_REQUEST, "{query}");
    }

    let hub = card_of(owner, TEST_WS, &open.board, "hub").await;
    let mut spokes = Vec::new();
    for n in 0..=GRAPH_LOCAL_MAX_NODES + 4 {
        spokes.push(card_of(owner, TEST_WS, &open.board, &format!("spoke {n}")).await);
    }
    let named: Vec<&str> = spokes.iter().map(String::as_str).collect();
    card_names(owner, TEST_WS, &hub, &named).await;

    let all = around(reader, &hub, "&limit=500").await.value();
    assert_eq!(node_ids(&all).len(), GRAPH_LOCAL_MAX_NODES, "{all}");
    assert!(node_ids(&all).contains(&hub), "the focus is never cut");
    assert_eq!(all["truncated"], true);
    let few = around(reader, &hub, "&limit=3").await.value();
    assert_eq!(node_ids(&few).len(), 3, "{few}");
    assert_eq!(few["truncated"], true);
    let spoke = around(reader, &spokes[0], "").await.value();
    assert_eq!(node_ids(&spoke), sorted(&[&hub, &spokes[0]]), "{spoke}");
    assert_eq!(spoke["truncated"], false);
    let reached = around(reader, &spokes[0], "&depth=2").await.value();
    assert_eq!(node_ids(&reached).len(), GRAPH_LOCAL_MAX_NODES, "{reached}");
    assert_eq!(reached["truncated"], true);
    th.teardown().await;
}

/// `[P2-1]` Out-of-depth `(depth+1)` links from a frontier hub never cause false
/// `truncated = true` or drop legitimate intra-frontier edges during the post-loop pass.
#[tokio::test]
async fn out_of_depth_links_on_frontier_do_not_truncate_or_drop_intra_frontier_edges() {
    let th = Setup::native().start().await.init_basic().await;
    let (owner, reader) = (&th.client, &th.client2);
    let open = made(owner, TEST_WS, "open", "open").await;
    let a = card_of(owner, TEST_WS, &open.board, "focus A").await;
    let b = card_of(owner, TEST_WS, &open.board, "hub B").await;
    // Create 500 out-of-depth cards BEFORE C so their UUIDv7 identifiers sort before C.
    let mut extras = Vec::with_capacity(500);
    for n in 0..500 {
        extras.push(card_of(owner, TEST_WS, &open.board, &format!("extra {n}")).await);
    }
    let c = card_of(owner, TEST_WS, &open.board, "neighbor C").await;
    card_names(owner, TEST_WS, &a, &[&b, &c]).await;
    let mut b_targets: Vec<&str> = extras.iter().map(String::as_str).collect();
    b_targets.push(&c);
    card_names(owner, TEST_WS, &b, &b_targets).await;

    let value = around(reader, &a, "&depth=1&limit=120").await.value();
    assert_eq!(node_ids(&value), sorted(&[&a, &b, &c]), "{value}");
    assert_eq!(
        edges(&value),
        pairs(&[(&a, &b), (&a, &c), (&b, &c)]),
        "intra-frontier edge B -> C must survive 500 out-of-depth links: {value}"
    );
    assert_eq!(value["truncated"], false, "{value}");
    th.teardown().await;
}

/// `[P2-2]` Repeated comment mentions from one card to the focus collapse into weight 1
/// and do not skew neighbor ranking when `limit` cuts the graph.
#[tokio::test]
async fn repeated_comment_mentions_count_as_one_edge_in_local_graph_ranking() {
    let th = Setup::native().start().await.init_basic().await;
    let (owner, reader) = (&th.client, &th.client2);
    let open = made(owner, TEST_WS, "open", "open").await;
    let focus = card_of(owner, TEST_WS, &open.board, "focus").await;
    let noisy = card_of(owner, TEST_WS, &open.board, "noisy").await;
    let bridge = card_of(owner, TEST_WS, &open.board, "bridge").await;
    // `noisy` links to `focus` in its body and in 8 comments (still only 1 distinct edge).
    card_names(owner, TEST_WS, &noisy, &[&focus]).await;
    for _ in 0..8 {
        comment_naming(owner, &open.board, &noisy, &[&focus]).await;
    }
    // `bridge` has 2 distinct directed edges with `focus` (`focus -> bridge` and `bridge -> focus`).
    card_names(owner, TEST_WS, &focus, &[&bridge]).await;
    card_names(owner, TEST_WS, &bridge, &[&focus]).await;

    let cut = around(reader, &focus, "&depth=1&limit=2").await.value();
    assert_eq!(
        node_ids(&cut),
        sorted(&[&focus, &bridge]),
        "bridge (2 distinct edges) must outrank noisy (1 edge across 8 comments): {cut}"
    );
    assert_eq!(cut["truncated"], true);
    th.teardown().await;
}

/// `[P2-3]` Local graph discovers incoming `CardRelation` edges pointing into `focus`
/// symmetrically with outgoing relations, even with no body wikilink between them.
#[tokio::test]
async fn local_graph_discovers_incoming_card_relations_without_wikilinks() {
    let th = Setup::native().start().await.init_basic().await;
    let (owner, reader) = (&th.client, &th.client2);
    let board: Value = owner
        .post(
            &format!("{TEST_WS}/boards"),
            &json!({
                "workspaceId": TEST_WORKSPACE_ID, "visibility": "open", "title": "Deps",
                "cardProperties": [
                    {"id": "rel", "name": "Blocks", "type": "relation", "options": []},
                ],
            }),
        )
        .await
        .created_json();
    let board_id = board["id"].as_str().expect("board id");
    let card_a = card_of(owner, TEST_WS, board_id, "Card A").await;
    let card_b = card_of(owner, TEST_WS, board_id, "Card B").await;
    owner
        .patch(
            &format!("{TEST_WS}/cards/{card_b}"),
            &json!({"updatedProperties": {"rel": [{"card": card_a, "kind": "fs"}]}}),
        )
        .await
        .check_ok();

    let around_a = around(reader, &card_a, "&depth=1").await.value();
    assert_eq!(
        node_ids(&around_a),
        sorted(&[&card_a, &card_b]),
        "focusId=A must discover incoming Card B: {around_a}"
    );
    let rel_edge = around_a["edges"]
        .as_array()
        .expect("edges")
        .iter()
        .find(|e| e["kind"] == "card_relation")
        .unwrap_or_else(|| panic!("expected card_relation edge in {around_a}"));
    assert_eq!(rel_edge["sourceId"], card_b.as_str());
    assert_eq!(rel_edge["targetId"], card_a.as_str());
    assert_eq!(rel_edge["relationKind"], "fs");
    assert_eq!(around_a["truncated"], false);
    th.teardown().await;
}
