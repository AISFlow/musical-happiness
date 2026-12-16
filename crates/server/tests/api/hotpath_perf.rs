//! DB pool checkout regression tests for Lane 1 hot paths:
//! session bootstrap, `account_today` / `workspace_today`, `board_snapshot`,
//! `board_computed`, `cross_workspace_copy`, and `page_from_stub`.

use fvoci_model::{Container, ContainerVisibility, OrgKind, UserWorkspace};
use serde_json::json;

use crate::common::{Setup, TEST_WORKSPACE_ID, TEST_WS, TestServer};
use crate::obsidian_vault::{page_of, says, text, wiki_of};
use crate::request_wall_perf::{install_counter, settle};

struct HotpathFixtures {
    workspaces: Vec<UserWorkspace>,
    personal_ws: String,
    snap_board_id: String,
    copy_source_id: String,
    wiki_id: String,
}

async fn seed_hotpath_fixtures(ts: &TestServer) -> HotpathFixtures {
    // `init_basic` already puts user1 in ROOT_WORKSPACE_ID, TEST_WORKSPACE_ID, and personal_ws.
    let workspaces: Vec<UserWorkspace> = ts.client.get("/users/me/workspaces").await.ok_json();
    let personal_ws = workspaces
        .iter()
        .find(|w| w.kind == OrgKind::Personal)
        .expect("personal workspace")
        .id
        .clone();
    assert_eq!(workspaces.len(), 3, "expected 3 unlocked workspaces");

    let snap_board = ts
        .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Private)
        .await;

    // Source board referencing cards across 10 distinct private boards (member) plus
    // 1 open board owned by user2 (readable without membership — must not leak titles).
    let mut ref_nodes = Vec::new();
    for i in 0..10 {
        let ext_board = ts
            .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Private)
            .await;
        let card: serde_json::Value = ts
            .client
            .post(
                &format!("{TEST_WS}/boards/{}/cards", ext_board.id),
                &json!({"title": format!("Ext {i}")}),
            )
            .await
            .created_json();
        let card_id = card["id"].as_str().expect("card id").to_owned();
        ref_nodes.push(json!({"type": "reference", "attrs": {"id": card_id}}));
    }
    let open_board: Container = ts
        .client2
        .post(
            &format!("{TEST_WS}/boards"),
            &json!({"visibility": "open", "title": "Open Non-Member", "scaffold": true}),
        )
        .await
        .created_json();
    let open_card: serde_json::Value = ts
        .client2
        .post(
            &format!("{TEST_WS}/boards/{}/cards", open_board.id),
            &json!({"title": "Open NonMember Secret"}),
        )
        .await
        .created_json();
    let open_card_id = open_card["id"].as_str().expect("open card id").to_owned();
    ref_nodes.push(json!({"type": "reference", "attrs": {"id": open_card_id}}));

    let copy_source: Container = ts
        .client
        .post(
            &format!("{TEST_WS}/boards"),
            &json!({"visibility": "private", "title": "Copy Source", "scaffold": true}),
        )
        .await
        .created_json();
    ts.client
        .post(
            &format!("{TEST_WS}/boards/{}/cards", copy_source.id),
            &json!({
                "title": "Hub Card",
                "body": {"type": "doc", "content": [{"type": "paragraph", "content": ref_nodes}]}
            }),
        )
        .await
        .check_created();

    let wiki_id = wiki_of(&ts.client, TEST_WS, "StubWiki").await;
    for i in 0..15 {
        let p = page_of(&ts.client, TEST_WS, &wiki_id, &format!("Src {i}")).await;
        let path = format!("{TEST_WS}/wikis/{wiki_id}/pages/{p}");
        says(
            &ts.client,
            &path,
            json!([text("link to [[TargetStub]] here")]),
        )
        .await;
    }

    HotpathFixtures {
        workspaces,
        personal_ws,
        snap_board_id: snap_board.id,
        copy_source_id: copy_source.id,
        wiki_id,
    }
}

async fn verify_copied_external_titles(ts: &TestServer, personal_ws: &str, copied_board_id: &str) {
    let copied_cards: Vec<serde_json::Value> = ts
        .client
        .get(&format!("/w/{personal_ws}/boards/{copied_board_id}/cards"))
        .await
        .ok_json();
    let copied_hub_id = copied_cards[0]["id"].as_str().expect("copied hub card id");
    let copied_hub: serde_json::Value = ts
        .client
        .get(&format!("/w/{personal_ws}/cards/{copied_hub_id}"))
        .await
        .ok_json();
    let hub_body_json = copied_hub["body"].to_string();
    for i in 0..10 {
        let expected = format!("Ext {i}");
        assert!(
            hub_body_json.contains(&expected),
            "copied hub card should preserve member external title `{expected}`: {hub_body_json}"
        );
    }
    assert!(
        !hub_body_json.contains("Open NonMember Secret"),
        "copied hub card must NOT leak non-member open-board title: {hub_body_json}"
    );
}

#[tokio::test]
async fn measure_hotpath_db_checkouts() {
    let ts = Setup::local_mode()
        .configure(|config| config.allow_public_links = true)
        .start()
        .await
        .init_basic()
        .await;
    let fx = seed_hotpath_fixtures(&ts).await;

    settle(&ts).await;
    let counter = install_counter(&ts);

    // Warm session, workspace, and board caches once to measure steady-state checkouts.
    ts.client.get("/users/me").await.check_ok();
    ts.client
        .get(&format!("{TEST_WS}/boards/{}/snapshot", fx.snap_board_id))
        .await
        .check_ok();
    ts.client
        .get(&format!("{TEST_WS}/boards/{}/computed", fx.snap_board_id))
        .await
        .check_ok();
    for ws in &fx.workspaces {
        ts.client
            .get(&format!("/w/{}/boards", ws.id))
            .await
            .check_ok();
    }

    // 1a. Legacy 4-request boot (warm)
    counter.reset();
    ts.client.get("/users/me").await.check_ok();
    ts.client.get("/users/me/workspaces").await.check_ok();
    ts.client.get("/users/me/settings").await.check_ok();
    ts.client.get("/client-config").await.check_ok();
    let boot_4req_warm = (counter.reads(), counter.writes(), counter.total());

    // 1b. Single-snapshot GET /users/me/bootstrap (warm)
    counter.reset();
    ts.client.get("/users/me/bootstrap").await.check_ok();
    let bootstrap_warm = (counter.reads(), counter.writes(), counter.total());

    // 2. GET /w/{ws}/today (warm)
    counter.reset();
    ts.client.get(&format!("{TEST_WS}/today")).await.check_ok();
    let ws_today_warm = (counter.reads(), counter.writes(), counter.total());

    // 3. GET /users/me/today across 3 unlocked workspaces (warm)
    counter.reset();
    ts.client.get("/users/me/today").await.check_ok();
    let acct_today_warm = (counter.reads(), counter.writes(), counter.total());

    // 4a. GET /w/{ws}/boards/{id}/snapshot with allow_public_links = true (warm)
    counter.reset();
    ts.client
        .get(&format!("{TEST_WS}/boards/{}/snapshot", fx.snap_board_id))
        .await
        .check_ok();
    let board_snap_warm = (counter.reads(), counter.writes(), counter.total());

    // 4b. GET /w/{ws}/boards/{id}/computed (warm)
    counter.reset();
    ts.client
        .get(&format!("{TEST_WS}/boards/{}/computed", fx.snap_board_id))
        .await
        .check_ok();
    let board_computed_warm = (counter.reads(), counter.writes(), counter.total());

    // 5. POST copy-to-workspace with 10 member external boards + 1 non-member open board
    counter.reset();
    let copied: serde_json::Value = ts
        .client
        .post(
            &format!(
                "{TEST_WS}/containers/{}/copy-to-workspace",
                fx.copy_source_id
            ),
            &json!({"targetWorkspaceId": fx.personal_ws}),
        )
        .await
        .created_json();
    let copy_10refs = (counter.reads(), counter.writes(), counter.total());
    let copied_board_id = copied["container"]["id"]
        .as_str()
        .expect("copied container id");
    verify_copied_external_titles(&ts, &fx.personal_ws, copied_board_id).await;

    // 6. POST from-stub with 15 linking source pages
    counter.reset();
    let stub = ts
        .client
        .post(
            &format!("{TEST_WS}/wikis/{}/pages/from-stub", fx.wiki_id),
            &json!({"title": "TargetStub"}),
        )
        .await;
    stub.check_created();
    assert_eq!(stub.value()["linkedSources"], 15);
    let stub_15sources = (counter.reads(), counter.writes(), counter.total());

    assert!(bootstrap_warm.2 <= 1, "bootstrap_warm={bootstrap_warm:?}");
    assert!(
        bootstrap_warm.2 < boot_4req_warm.2,
        "bootstrap={bootstrap_warm:?} vs boot_4req={boot_4req_warm:?}"
    );
    assert!(ws_today_warm.2 <= 1, "ws_today_warm={ws_today_warm:?}");
    assert!(
        acct_today_warm.2 <= 4,
        "acct_today_warm={acct_today_warm:?}"
    );
    assert!(
        board_snap_warm.2 <= 1,
        "board_snap_warm={board_snap_warm:?}"
    );
    assert!(
        board_computed_warm.2 <= 1,
        "board_computed_warm={board_computed_warm:?}"
    );
    assert!(copy_10refs.0 <= 35, "copy_10refs={copy_10refs:?}");
    assert!(stub_15sources.0 <= 32, "stub_15sources={stub_15sources:?}");

    ts.teardown().await;
}
