//! A board's canvas view as JSON Canvas and back (`exportCanvas`, `importCanvas`): the
//! cards where the view placed them or draws them, their relations as edges, read back
//! onto another board as cards placed where their nodes were and related as the edges
//! say; what an import refuses, of what size and of whom; and that the pages and the papers
//! a whiteboard refers to are told to nobody who reads or copies the board from outside.

use fvoci_model::UserWorkspace;
use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::common::{Client, Setup, TEST_WORKSPACE_ID, TEST_WS};
use crate::references::made;
use crate::references_to::card_of;
use crate::rooms::Peer;

/// A board with a property of relations (`rel`) and a canvas view: the board and the view.
async fn board_with_canvas(client: &Client, title: &str) -> (String, String) {
    let board = client
        .post(
            &format!("{TEST_WS}/boards"),
            &json!({"visibility": "private", "title": title,
                    "cardProperties": [{"id": "rel", "name": "After", "type": "relation", "options": []}]}),
        )
        .await;
    board.check_created();
    let board = board.value()["id"].as_str().expect("a board").to_owned();
    let view = client
        .post(
            &format!("{TEST_WS}/boards/{board}/views"),
            &json!({"title": "Plane", "viewType": "canvas"}),
        )
        .await;
    view.check_created();
    let view = view.value()["view"]["id"]
        .as_str()
        .expect("a view")
        .to_owned();
    (board, view)
}

fn node<'a>(canvas: &'a Value, id: &str) -> &'a Value {
    canvas["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["id"] == id)
        .unwrap_or_else(|| panic!("{id} in {canvas}"))
}

#[tokio::test]
async fn a_canvas_goes_out_and_comes_back_onto_another_board() {
    let th = Setup::local_mode().start().await.init_basic().await;
    let client = &th.client;
    let (board, view) = board_with_canvas(client, "Plan").await;
    let first = card_of(client, TEST_WS, &board, "First").await;
    let second = card_of(client, TEST_WS, &board, "Second").await;
    let mut peer = Peer::connect(client, 1).await;
    peer.join(TEST_WORKSPACE_ID, &first).await;
    peer.write_acked("unflushed collab note").await;
    client
        .patch(
            &format!("{TEST_WS}/cards/{second}"),
            &json!({"updatedProperties": {"rel": [{"card": first, "kind": "fs"}]}}),
        )
        .await
        .check_ok();
    let view_path = format!("{TEST_WS}/boards/{board}/views/{view}");
    client
        .patch(
            &view_path,
            &json!({"updatedFields": {"canvasPositions": {first.clone(): {"x": 10, "y": -20}}}}),
        )
        .await
        .check_ok();

    let exported = client.get(&format!("{view_path}/export-canvas")).await;
    exported.check_ok();
    let saved_as = exported.header("content-disposition");
    assert!(saved_as.contains("Plane.canvas"), "{saved_as}");
    let canvas = exported.value();
    let placed = node(&canvas, &first);
    assert_eq!(
        (&placed["x"], &placed["y"], &placed["type"]),
        (&json!(10), &json!(-20), &json!("text"))
    );
    assert_eq!(placed["text"], "# First\n\nunflushed collab note");
    // The second was placed nowhere: it is drawn in the second slot of the grid.
    let drawn = node(&canvas, &second);
    assert_eq!(
        (&drawn["x"], &drawn["y"]),
        (&json!(252), &json!(0)),
        "{canvas}"
    );
    let edges = canvas["edges"].as_array().expect("edges");
    assert_eq!(edges.len(), 1, "{canvas}");
    assert_eq!(
        (
            &edges[0]["fromNode"],
            &edges[0]["toNode"],
            &edges[0]["label"]
        ),
        (&json!(first), &json!(second), &json!("After"))
    );

    let (copy, copy_view) = board_with_canvas(client, "Copy").await;
    let imported = client
        .post(
            &format!("{TEST_WS}/boards/{copy}/import-canvas?viewId={copy_view}"),
            &canvas,
        )
        .await;
    imported.check_ok();
    let imported = imported.value();
    assert_eq!(
        (
            &imported["relations"],
            &imported["skippedEdges"],
            &imported["placed"]
        ),
        (&json!(1), &json!(0), &json!(true)),
        "{imported}"
    );
    let made: Vec<&str> = imported["createdCardIds"]
        .as_array()
        .expect("cards")
        .iter()
        .map(|card| card.as_str().expect("an id"))
        .collect();
    let [copied_first, copied_second] = made.as_slice() else {
        panic!("two cards: {imported}");
    };
    let again = client
        .get(&format!(
            "{TEST_WS}/boards/{copy}/views/{copy_view}/export-canvas"
        ))
        .await
        .value();
    let first_again = node(&again, copied_first);
    assert_eq!(
        (&first_again["x"], &first_again["y"]),
        (&json!(10), &json!(-20))
    );
    assert_eq!(first_again["text"], "# First\n\nunflushed collab note");
    let edges = again["edges"].as_array().expect("edges");
    assert_eq!(
        (&edges[0]["fromNode"], &edges[0]["toNode"]),
        (&json!(copied_first), &json!(copied_second)),
        "{again}"
    );
    th.teardown().await;
}

fn assert_refused(res: &crate::common::ApiResponse, pointer: &str, reason: &str) {
    assert_eq!(res.status, StatusCode::BAD_REQUEST, "{}", res.text());
    assert_eq!(
        res.value()["errors"],
        json!([{"pointer": pointer, "reason": reason}]),
        "{}",
        res.text()
    );
}

#[tokio::test]
async fn an_import_is_refused_past_its_limits_and_to_whom_may_not_add_cards() {
    let th = Setup::local_mode().start().await.init_basic().await;
    let client = &th.client;
    let (board, view) = board_with_canvas(client, "Plan").await;
    let import = format!("{TEST_WS}/boards/{board}/import-canvas");
    let nodes: Vec<Value> = (0..501)
        .map(|n| json!({"id": format!("n{n}"), "type": "text", "x": 0, "y": 0, "width": 1, "height": 1, "text": "a"}))
        .collect();
    let many = client.post(&import, &json!({"nodes": nodes})).await;
    assert_refused(&many, "/nodes", "too_long");
    let twice = json!({"nodes": [
        {"id": "a", "type": "text", "x": 0, "y": 0, "width": 1, "height": 1, "text": "a"},
        {"id": "a", "type": "text", "x": 0, "y": 0, "width": 1, "height": 1, "text": "b"},
    ]});
    let refused = client.post(&import, &twice).await;
    assert_refused(&refused, "/nodes/1/id", "duplicate");
    let blank = json!({"nodes": [
        {"id": "", "type": "text", "x": 0, "y": 0, "width": 1, "height": 1, "text": "a"},
    ]});
    let empty_id = client.post(&import, &blank).await;
    assert_refused(&empty_id, "/nodes/0/id", "required");
    assert_eq!(
        client.post(&import, &json!([[], []])).await.status,
        StatusCode::BAD_REQUEST
    );
    let huge = json!({"nodes": [], "padding": "x".repeat(5 * 1024 * 1024)});
    let too_large = client.post(&import, &huge).await;
    let fits = json!({"nodes": [], "padding": "x".repeat(5 * 1024 * 1024 - 64)});
    client.post(&import, &fits).await.check_ok();
    assert_eq!(
        too_large.status,
        StatusCode::PAYLOAD_TOO_LARGE,
        "{}",
        too_large.text()
    );
    let too_large_problem = too_large.value();
    assert_eq!(
        too_large_problem["limit"],
        json!(5 * 1024 * 1024),
        "{too_large_problem}"
    );
    let too_large_detail = too_large_problem["detail"].as_str().expect("detail");
    assert!(
        !too_large_detail.contains("5 MiB") && !too_large_detail.contains("5242880"),
        "too_large detail must not hardcode byte prose: {too_large_detail}"
    );

    // The second member is on no board of the first's.
    let theirs = th.client2.post(&import, &twice).await;
    assert!(!theirs.status.is_success(), "{}", theirs.text());
    let unread = th
        .client2
        .get(&format!(
            "{TEST_WS}/boards/{board}/views/{view}/export-canvas"
        ))
        .await;
    assert!(!unread.status.is_success(), "{}", unread.text());
    // A view of another board is none of this one's.
    let (other, other_view) = board_with_canvas(client, "Other").await;
    let elsewhere = client
        .get(&format!(
            "{TEST_WS}/boards/{board}/views/{other_view}/export-canvas"
        ))
        .await;
    assert_eq!(
        elsewhere.status,
        StatusCode::NOT_FOUND,
        "{}",
        elsewhere.text()
    );
    let placed_elsewhere = client
        .post(
            &format!("{import}?viewId={other_view}"),
            &json!({"nodes": []}),
        )
        .await;
    assert_eq!(placed_elsewhere.status, StatusCode::NOT_FOUND, "{other}");
    // Nothing was made by any of them.
    let left = client
        .get(&format!(
            "{TEST_WS}/boards/{board}/views/{view}/export-canvas"
        ))
        .await
        .value();
    assert_eq!(left["nodes"], json!([]), "{left}");
    th.teardown().await;
}

/// The kinds of the items of a view and the kinds its arrows join, a card one of no kind.
fn whiteboard(view: &Value) -> (Vec<&str>, Vec<(&str, &str)>) {
    let items = &view["fields"]["canvasItems"];
    let kind = |id: &Value| {
        items[id.as_str().expect("an end")]["kind"]
            .as_str()
            .unwrap_or("card")
    };
    let set = |field: &str| {
        view["fields"][field]
            .as_object()
            .expect("an object")
            .clone()
    };
    let mut kinds: Vec<&str> = set("canvasItems")
        .keys()
        .map(|id| kind(&json!(id)))
        .collect();
    kinds.sort_unstable();
    let ends = &view["fields"]["canvasEdges"];
    let mut joined: Vec<(&str, &str)> = set("canvasEdges")
        .keys()
        .map(|id| (kind(&ends[id]["from"]), kind(&ends[id]["to"])))
        .collect();
    joined.sort_unstable();
    (kinds, joined)
}

/// Without a view the whiteboard of `canvas` makes nothing, no card of a note either; on the
/// view `import` goes to, which has no room for all of a file, nothing is made, however often
/// it is tried.
async fn assert_nothing_is_made_where_there_is_no_room(
    client: &Client,
    board: &str,
    import: &str,
    canvas: &Value,
) {
    let unplaced = format!("{TEST_WS}/boards/{board}/import-canvas");
    let unplaced = client.post(&unplaced, canvas).await.value();
    assert_eq!(
        (
            unplaced["createdCardIds"].as_array().map(Vec::len),
            &unplaced["skippedNodes"],
            &unplaced["skippedEdges"],
        ),
        (Some(1), &json!(4), &json!(2)),
        "{unplaced}"
    );
    let cards = format!("{TEST_WS}/boards/{board}/cards");
    let before = client.get(&cards).await.value();
    let group = |n| json!({"id": format!("g{n}"), "type": "group", "x": 0, "y": 0, "width": 90, "height": 90});
    let mut full: Vec<Value> = (0..497).map(group).collect();
    full.push(json!({"id": "c", "type": "text", "x": 0, "y": 0, "width": 90, "height": 90, "text": "Late"}));
    for _ in 0..2 {
        let refused = client.post(import, &json!({"nodes": full})).await;
        assert_eq!(
            refused.status,
            StatusCode::BAD_REQUEST,
            "{}",
            refused.text()
        );
    }
    let after = client.get(&cards).await.value();
    assert_eq!(after, before, "cards of refused imports");
}

#[tokio::test]
async fn a_whiteboard_goes_along_with_its_cards_in_a_file_and_in_a_copy_of_the_board() {
    let th = Setup::local_mode().start().await.init_basic().await;
    let client = &th.client;
    let (board, view) = board_with_canvas(client, "Plan").await;
    let card = card_of(client, TEST_WS, &board, "Card").await;
    let path = format!("{TEST_WS}/boards/{board}/views/{view}");
    let at = |mut item: Value| {
        for (member, number) in [("x", 0), ("y", 40), ("width", 200), ("height", 120)] {
            item[member] = json!(number);
        }
        item
    };
    let fields = json!({
        "canvasItems": {
            "note": at(json!({"kind": "sticky", "text": "Idea", "color": "pink"})),
            "intro": at(json!({"kind": "frame", "title": "Intro", "order": 2})),
            "gate": at(json!({"kind": "shape", "shape": "diamond", "label": "Go?"})),
            "paper": at(json!({"kind": "reference", "targetKind": "paper", "targetId": "kim2026"})),
        },
        "canvasEdges": {
            "e_why": {"from": card, "to": "note", "label": "because", "dashed": true},
            "e_next": {"from": "gate", "to": card},
        },
    });
    client
        .patch(&path, &json!({"updatedFields": fields}))
        .await
        .check_ok();
    let kinds = vec!["frame", "reference", "shape", "sticky"];
    let joined = vec![("card", "sticky"), ("shape", "card")];

    let canvas = client.get(&format!("{path}/export-canvas")).await.value();
    assert_eq!(node(&canvas, "intro")["type"], "group");
    let (other, other_view) = board_with_canvas(client, "Other").await;
    let import = format!("{TEST_WS}/boards/{other}/import-canvas?viewId={other_view}");
    let imported = client.post(&import, &canvas).await.value();
    assert_eq!(imported["createdCardIds"].as_array().map(Vec::len), Some(1));
    assert_eq!(
        (
            &imported["skippedNodes"],
            &imported["skippedEdges"],
            &imported["placed"]
        ),
        (&json!(0), &json!(0), &json!(true)),
        "{imported}"
    );
    let copied = crate::boards::duplicate_board(client, &board, "")
        .await
        .value();
    let copied = copied["containers"][0]["id"]
        .as_str()
        .expect("a board")
        .to_owned();
    for (board, made) in [
        (&other, &imported["createdCardIds"][0]),
        (&copied, &Value::Null),
    ] {
        let views = client
            .get(&format!("{TEST_WS}/boards/{board}/views"))
            .await
            .value();
        let plane = views
            .as_array()
            .expect("views")
            .iter()
            .find(|view| view["fields"]["viewType"] == "canvas")
            .expect("the canvas view");
        assert_eq!(
            whiteboard(plane),
            (kinds.clone(), joined.clone()),
            "{plane}"
        );
        let drawn = plane["fields"]["canvasEdges"].as_object().expect("edges");
        let why = drawn
            .values()
            .find(|edge| edge["dashed"] == true)
            .expect("the dashed one");
        assert_ne!(
            why["from"],
            json!(card),
            "the copy of the card, not the card"
        );
        assert!(made.is_null() || why["from"] == *made, "{plane}");
    }

    assert_nothing_is_made_where_there_is_no_room(client, &other, &import, &canvas).await;

    let diary = at(json!({"kind": "reference", "targetKind": "diary", "targetId": card}));
    let refused = client
        .patch(
            &path,
            &json!({"updatedFields": {"canvasItems": {"day": diary}}}),
        )
        .await;
    assert_eq!(
        refused.status,
        StatusCode::BAD_REQUEST,
        "{}",
        refused.text()
    );
    th.teardown().await;
}

/// A whiteboard that names a page and a paper of its workspace: whoever reads the board by
/// its link or its site, and whoever copies the site elsewhere, gets the note and is told of
/// neither, nor of the arrow to one.
#[tokio::test]
async fn a_whiteboard_read_or_copied_from_outside_names_no_page_and_no_paper() {
    let th = Setup::local_mode()
        .configure(|config| "open".clone_into(&mut config.org_creation))
        .start()
        .await
        .init_basic()
        .await;
    let owner = &th.client;
    let mine = made(owner, TEST_WS, "private", "Plan").await;
    let at = |kind: Value| {
        let mut item = kind;
        for (member, number) in [("x", 0), ("y", 40), ("width", 200), ("height", 120)] {
            item[member] = json!(number);
        }
        item
    };
    let fields = json!({
        "canvasItems": {
            "note": at(json!({"kind": "sticky", "text": "Idea"})),
            "page": at(json!({"kind": "reference", "targetKind": "wiki", "targetId": mine.page})),
            "paper": at(json!({"kind": "reference", "targetKind": "paper", "targetId": "kim2026"})),
        },
        "canvasEdges": {"e_1": {"from": "note", "to": "page"}, "e_2": {"from": "paper", "to": "note"}},
    });
    let views = format!("{TEST_WS}/boards/{}/views", mine.board);
    let plane = json!({"title": "Plane", "viewType": "canvas", "fields": fields});
    owner.post(&views, &plane).await.check_created();
    let site = format!("{TEST_WS}/containers/{}/public-site", mine.board);
    let open = json!({"slug": "plan", "enabled": true, "allowTemplateClone": true});
    owner.put(&site, &open).await.check_ok();
    let token = th.share(&mine.board).await;

    let reader = &th.client2;
    let theirs: UserWorkspace = reader
        .post("/org", &json!({"name": "Readers"}))
        .await
        .created_json();
    let into = json!({"workspaceId": theirs.id});
    let copied = reader.post("/public/sites/plan/clone", &into).await;
    copied.check_created();
    let copy = copied.value()["container"]["id"].clone();
    let copy = copy.as_str().expect("a copy");
    let shared = format!("/shared/{}/blocks?type=view&readToken={token}", mine.board);
    for (client, path) in [
        (&th.anonymous(), shared),
        (&th.anonymous(), "/public/sites/plan".to_owned()),
        (reader, format!("/w/{}/boards/{copy}/views", theirs.id)),
    ] {
        let read = client.get(&path).await;
        read.check_ok();
        let text = read.text();
        assert!(text.contains("Idea"), "{path}: {text}");
        for named in [mine.page.as_str(), "kim2026", "targetId", "e_1", "e_2"] {
            assert!(!text.contains(named), "{path} tells of {named}: {text}");
        }
    }
    th.teardown().await;
}
