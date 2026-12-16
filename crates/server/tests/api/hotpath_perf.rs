//! DB pool checkout regression tests for Lane 1 hot paths:
//! session bootstrap, `account_today` / `workspace_today`, `board_snapshot`,
//! `board_computed`, `cross_workspace_copy`, and `page_from_stub`.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use fvoci_model::{
    AccountToday, Container, ContainerVisibility, OrgKind, UserWorkspace, WorkspaceToday, new_id,
};
use fvoci_store::{Access, Call, Observer};
use reqwest::StatusCode;
use serde_json::{Value, json};
use sqlx::Connection as _;
use sqlx::postgres::PgConnection;

use crate::boards::new_board;
use crate::common::{Setup, TEST_WORKSPACE_ID, TEST_WS, TestServer};
use crate::content_search::set_role;
use crate::obsidian_vault::{page_of, says, text, wiki_of};
use crate::oidc::org_of;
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

async fn warm_hotpath_caches(ts: &TestServer, fx: &HotpathFixtures) {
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
    warm_hotpath_caches(&ts, &fx).await;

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
    settle(&ts).await;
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

    // 6. POST from-stub with 15 linking source pages (bounded batches of 4)
    settle(&ts).await;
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
    assert!(stub_15sources.0 <= 36, "stub_15sources={stub_15sources:?}");

    ts.teardown().await;
}

#[tokio::test]
async fn today_pins_org_and_workspace_names_for_shared_and_personal() {
    let ts = Setup::local_mode().start().await.init_basic().await;
    let org_id = org_of(&ts).await;
    let org_name = "Acme Research Lab";
    ts.client
        .patch(&format!("/org/{org_id}"), &json!({"name": org_name}))
        .await
        .check_ok();
    let workspaces: Vec<UserWorkspace> = ts.client.get("/users/me/workspaces").await.ok_json();
    let shared_ws = workspaces
        .iter()
        .find(|w| w.id == TEST_WORKSPACE_ID)
        .expect("test workspace");
    let ws_name = shared_ws.name.clone();
    let personal_ws = workspaces
        .iter()
        .find(|w| w.kind == OrgKind::Personal)
        .expect("personal workspace")
        .id
        .clone();
    let user1_id = ts.client.me().await.id;

    let ws_today_probe: WorkspaceToday = ts.client.get(&format!("{TEST_WS}/today")).await.ok_json();
    let today_iso = ws_today_probe.today.clone();

    let add_due_card = async |ws_id: &str, title: &str| {
        let board: Container = ts
            .client
            .post(
                &format!("/w/{ws_id}/boards"),
                &json!({"visibility": "private", "title": format!("{title} Board"), "scaffold": true}),
            )
            .await
            .created_json();
        let due_prop = board.due_date_property_id.clone().expect("due prop");
        let assignee_prop = board
            .card_properties
            .iter()
            .find(|p| p.property_type == fvoci_model::PropertyType::Person)
            .expect("person prop")
            .id
            .clone();
        let card: Value = ts
            .client
            .post(
                &format!("/w/{ws_id}/boards/{}/cards", board.id),
                &json!({
                    "title": title,
                    "properties": {
                        due_prop: {"from": today_iso},
                        assignee_prop: user1_id,
                    }
                }),
            )
            .await
            .created_json();
        card["id"].as_str().expect("card id").to_owned()
    };

    let shared_card_id = add_due_card(TEST_WORKSPACE_ID, "Shared Due").await;
    let personal_card_id = add_due_card(&personal_ws, "Personal Due").await;

    let ws_today: WorkspaceToday = ts.client.get(&format!("{TEST_WS}/today")).await.ok_json();
    assert_eq!(ws_today.workspace.org_name, org_name);
    assert_eq!(ws_today.workspace.workspace_name, ws_name);
    assert!(!ws_today.workspace.is_personal);
    let ws_card = ws_today
        .cards
        .iter()
        .find(|c| c.card_id == shared_card_id)
        .expect("shared card in workspace today");
    assert_eq!(ws_card.workspace.org_name, org_name);
    assert_eq!(ws_card.workspace.workspace_name, ws_name);

    let acct_today: AccountToday = ts.client.get("/users/me/today").await.ok_json();
    let acct_shared = acct_today
        .cards
        .iter()
        .find(|c| c.card_id == shared_card_id)
        .expect("shared card in account today");
    assert_eq!(acct_shared.workspace.org_name, org_name);
    assert_eq!(acct_shared.workspace.workspace_name, ws_name);
    assert!(!acct_shared.workspace.is_personal);

    let acct_personal = acct_today
        .cards
        .iter()
        .find(|c| c.card_id == personal_card_id)
        .expect("personal card in account today");
    assert_eq!(acct_personal.workspace.org_name, "");
    assert_eq!(acct_personal.workspace.workspace_name, "");
    assert!(acct_personal.workspace.is_personal);

    ts.teardown().await;
}

#[tokio::test]
async fn demoted_or_removed_workspace_member_cannot_copy_open_template() {
    let ts = Setup::local_mode().start().await.init_basic().await;
    let user2_id = ts.client2.me().await.id;
    let user2_personal = ts
        .client2
        .get("/users/me/workspaces")
        .await
        .ok_json::<Vec<UserWorkspace>>()
        .into_iter()
        .find(|w| w.kind == OrgKind::Personal)
        .expect("user2 personal workspace")
        .id;

    let template: Container = ts
        .client
        .create_board(&Container {
            is_template: true,
            ..new_board(
                TEST_WORKSPACE_ID,
                ContainerVisibility::Open,
                "Open Template",
            )
        })
        .await
        .created_json();
    let copy_path = format!("{TEST_WS}/containers/{}/copy-to-workspace", template.id);
    let body = json!({"targetWorkspaceId": user2_personal});

    // While user2 is a workspace Member, copying an OpenTemplate is allowed.
    ts.client2.post(&copy_path, &body).await.check_created();

    // Demoting user2 to Guest revokes OpenTemplate access immediately.
    set_role(&ts, &user2_id, "guest").await;
    let as_guest = ts.client2.post(&copy_path, &body).await;
    assert_eq!(
        as_guest.status,
        StatusCode::NOT_FOUND,
        "demoted guest must not copy open template: {}",
        as_guest.text()
    );

    // Removing user2 from the workspace also revokes OpenTemplate access.
    ts.app
        .store()
        .remove_workspace_member(TEST_WORKSPACE_ID, &user2_id, "")
        .await
        .expect("remove user2 from workspace");
    let removed = ts.client2.post(&copy_path, &body).await;
    assert_eq!(
        removed.status,
        StatusCode::NOT_FOUND,
        "removed member must not copy open template: {}",
        removed.text()
    );

    ts.teardown().await;
}

async fn assert_stub_source_linked(
    ts: &TestServer,
    path: &str,
    target_id: &str,
    preserved_text: &str,
    label: &str,
) {
    let body = ts.client.get(path).await.value().to_string();
    assert!(
        body.contains(target_id) && !body.contains("[[Target]]") && body.contains(preserved_text),
        "{label} (expected preserved text `{preserved_text}`): {body}"
    );
}

#[tokio::test]
async fn stub_link_retries_stale_preload_conflict_rechecks_empty_and_falls_back() {
    let ts = Setup::local_mode().start().await.init_basic().await;
    let user1_id = ts.client.me().await.id;
    let org_id = org_of(&ts).await;
    let wiki_id = wiki_of(&ts.client, TEST_WS, "RetryWiki").await;
    let target_id = page_of(&ts.client, TEST_WS, &wiki_id, "Target").await;

    let s_conflict = page_of(&ts.client, TEST_WS, &wiki_id, "ConflictSrc").await;
    let conflict_path = format!("{TEST_WS}/wikis/{wiki_id}/pages/{s_conflict}");
    says(&ts.client, &conflict_path, json!([text("ref [[Target]]")])).await;

    let s_stale_empty = page_of(&ts.client, TEST_WS, &wiki_id, "StaleEmptySrc").await;
    let stale_empty_path = format!("{TEST_WS}/wikis/{wiki_id}/pages/{s_stale_empty}");
    says(&ts.client, &stale_empty_path, json!([text("no link yet")])).await;

    let s_fallback = page_of(&ts.client, TEST_WS, &wiki_id, "FallbackSrc").await;
    let fallback_path = format!("{TEST_WS}/wikis/{wiki_id}/pages/{s_fallback}");
    says(&ts.client, &fallback_path, json!([text("via [[Target]]")])).await;

    let org_app = ts
        .app
        .scoped(fvoci_store::Tenant::org(&org_id).expect("org tenant"))
        .in_workspace(TEST_WORKSPACE_ID);
    let wiki = org_app.container(&wiki_id).await.expect("wiki container");
    let preloaded_conflict = org_app
        .page_of(&wiki_id, &s_conflict)
        .await
        .expect("preload conflict source");
    let preloaded_empty = org_app
        .page_of(&wiki_id, &s_stale_empty)
        .await
        .expect("preload stale-empty source");

    // Advance DB rows after preload: conflict page gets a concurrent edit keeping [[Target]],
    // and stale-empty page gains [[Target]] after the batch snapshot.
    says(
        &ts.client,
        &conflict_path,
        json!([text("edited concurrently, still [[Target]]")]),
    )
    .await;
    says(
        &ts.client,
        &stale_empty_path,
        json!([text("added [[Target]] after batch")]),
    )
    .await;

    let target = ("Target", target_id.as_str());
    for (source_id, path, preload, preserved_text, label) in [
        (
            s_conflict.as_str(),
            conflict_path.as_str(),
            Some(preloaded_conflict),
            "edited concurrently, still ",
            "stale-preload conflict",
        ),
        (
            s_stale_empty.as_str(),
            stale_empty_path.as_str(),
            Some(preloaded_empty),
            "added ",
            "stale-empty recheck",
        ),
        (
            s_fallback.as_str(),
            fallback_path.as_str(),
            None,
            "via ",
            "None preload fallback",
        ),
    ] {
        let linked = org_app
            .link_title_in_with_preload(&user1_id, &wiki, source_id, preload, target, None)
            .await
            .expect(label);
        assert!(linked, "{label}");
        assert_stub_source_linked(&ts, path, &target_id, preserved_text, label).await;
    }

    let missing_id = new_id();
    let linked_missing = org_app
        .link_title_in_with_preload(&user1_id, &wiki, &missing_id, None, target, None)
        .await
        .expect("missing page is skipped best-effort");
    assert!(!linked_missing, "missing page returns false");

    ts.teardown().await;
}

#[derive(Debug, Clone, Default)]
struct AccessLog(Arc<Mutex<Vec<Access>>>);

impl AccessLog {
    fn clear(&self) {
        self.0.lock().expect("access log").clear();
    }

    fn snapshot(&self) -> Vec<Access> {
        self.0.lock().expect("access log").clone()
    }
}

impl Observer for AccessLog {
    fn called(&self, call: Call) {
        if !fvoci_server::scheduler::in_http_request() {
            return;
        }
        self.0.lock().expect("access log").push(call.access);
    }

    fn waited_for_connection(&self, _waited: Duration) {}
}

/// Resolving 15 stub source pages issues >= 4 bounded preload batches interleaved with
/// page rewrites (rather than 1 unbounded preload batch before all 15 rewrites).
#[tokio::test]
async fn stub_preload_issues_bounded_batches_for_15_sources() {
    let ts = Setup::local_mode().start().await.init_basic().await;
    let wiki_id = wiki_of(&ts.client, TEST_WS, "BoundedBatchWiki").await;
    for i in 0..15 {
        let p = page_of(&ts.client, TEST_WS, &wiki_id, &format!("BatchSrc {i}")).await;
        let path = format!("{TEST_WS}/wikis/{wiki_id}/pages/{p}");
        says(&ts.client, &path, json!([text("link [[BoundedTarget]]")])).await;
    }
    settle(&ts).await;

    let log = AccessLog::default();
    assert!(
        ts.app.store().observe(Box::new(log.clone())),
        "access log observer installed"
    );
    log.clear();

    let stub = ts
        .client
        .post(
            &format!("{TEST_WS}/wikis/{wiki_id}/pages/from-stub"),
            &json!({"title": "BoundedTarget"}),
        )
        .await;
    stub.check_created();
    assert_eq!(stub.value()["linkedSources"], 15);

    let events = log.snapshot();
    // Skip writes before `page_for_stub` (none), then count reads preceding each of the
    // 15 source page rewrites after `page_for_stub`: each batch boundary issues a
    // `pages_of_wiki` read plus the page's `has_unwritten_body` check (>= 2 reads),
    // whereas an unbounded single preload has only 1 such boundary.
    let mut after_first_write = events.iter().skip_while(|&&access| access != Access::Write);
    assert_eq!(after_first_write.next(), Some(&Access::Write));
    let mut reads_before_rewrite = Vec::new();
    let mut reads = 0_usize;
    for &access in after_first_write {
        match access {
            Access::Read => reads += 1,
            Access::Write => {
                reads_before_rewrite.push(reads);
                reads = 0;
            }
        }
    }
    assert_eq!(
        reads_before_rewrite.len(),
        15,
        "expected 15 source rewrite transactions, got {reads_before_rewrite:?}"
    );
    let batch_boundaries = reads_before_rewrite
        .iter()
        .filter(|&&count| count >= 2)
        .count();
    assert!(
        batch_boundaries >= 4,
        "15 stub sources must trigger >= 4 bounded preload batches, got reads_before_rewrite={reads_before_rewrite:?}"
    );

    ts.teardown().await;
}

/// Holding `ACCESS EXCLUSIVE` on `container_members` lets `enter_workspace` finish with
/// the copier's initial `Member` role and blocks `access_facts`. Demoting the copier to
/// `Guest` and flipping the private template to `Open` while blocked must yield `404`
/// once the lock releases (never combining the stale `Member` role with the newly `Open`
/// template).
#[tokio::test]
async fn mid_request_copy_role_revocation_race_returns_not_found() {
    let ts = Setup::local_mode().start().await.init_basic().await;
    let user2_id = ts.client2.me().await.id;
    let user2_personal = ts
        .client2
        .get("/users/me/workspaces")
        .await
        .ok_json::<Vec<UserWorkspace>>()
        .into_iter()
        .find(|w| w.kind == OrgKind::Personal)
        .expect("user2 personal workspace")
        .id;

    let template: Container = ts
        .client
        .create_board(&Container {
            is_template: true,
            ..new_board(
                TEST_WORKSPACE_ID,
                ContainerVisibility::Private,
                "Private Template Race",
            )
        })
        .await
        .created_json();
    let copy_path = format!("{TEST_WS}/containers/{}/copy-to-workspace", template.id);
    let body = json!({"targetWorkspaceId": user2_personal});

    let mut lock_conn = PgConnection::connect(&ts.config.database_connection)
        .await
        .expect("lock connection");
    let mut held = lock_conn.begin().await.expect("lock transaction");
    sqlx::query("LOCK TABLE container_members IN ACCESS EXCLUSIVE MODE")
        .execute(&mut *held)
        .await
        .expect("hold ACCESS EXCLUSIVE lock on container_members");

    let copier = ts.client2.clone();
    let copy_task = tokio::spawn(async move { copier.post(&copy_path, &body).await });

    let waiting = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let count: i64 = sqlx::query_scalar(
                "SELECT count(*) FROM pg_locks \
                 WHERE database = (SELECT oid FROM pg_database WHERE datname = current_database()) \
                 AND relation = 'container_members'::regclass \
                 AND mode = 'AccessShareLock' AND NOT granted",
            )
            .fetch_one(&mut *held)
            .await
            .expect("observe waiting access_facts");
            if count >= 1 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
    assert!(
        waiting.is_ok(),
        "copy request must finish enter_workspace and block on container_members"
    );

    // While copy_task is blocked after enter_workspace, demote user2 to Guest and flip
    // the private template to Open (neither touches container_members).
    set_role(&ts, &user2_id, "guest").await;
    let flipped = ts
        .app
        .store()
        .execute_unchecked(&format!(
            "UPDATE containers SET visibility = 'open' WHERE id = '{}'",
            template.id
        ))
        .await
        .expect("flip private template to open");
    assert_eq!(flipped, 1, "private template flipped to open");

    held.commit().await.expect("release container_members lock");
    lock_conn.close().await.expect("close lock connection");

    let response = copy_task.await.expect("copy task finishes");
    assert_eq!(
        response.status,
        StatusCode::NOT_FOUND,
        "mid-request demoted guest must not copy newly opened template: {}",
        response.text()
    );

    ts.teardown().await;
}
