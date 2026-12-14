//! API integration tests for atomic initial `members` on `createBoard` and `createWiki` (`5d`):
//! - Happy path: private board (with `firstView` and with `scaffold`) and private wiki
//!   created with initial direct user grants and workspace team grants in one transaction.
//! - Atomic rollback: invalid UUID, unknown user, cross-workspace user, cross-organization
//!   user, cross-workspace/cross-org team, workspace guest assigned `admin`
//!   (`guest_role_limit`), duplicate user/team, and creator with non-admin role leave zero
//!   containers, views, `container_members`, or `container_teams` rows in the database.

use fvoci_model::{
    Container, ContainerMember, ContainerRole, INITIAL_MEMBERS_MAX, WorkspaceRole, new_id,
};
use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::board_broadcasts::WorkspaceSocket;
use crate::board_snapshot::make_guest;
use crate::boards::another_workspace;
use crate::common::{ROOT_WORKSPACE_ID, ROOT_WS, Setup, TestServer};

#[derive(Debug, PartialEq, Eq)]
struct DbCounts {
    containers: i64,
    blocks: i64,
    container_members: i64,
    container_teams: i64,
}

async fn count_rows(th: &TestServer) -> DbCounts {
    let scalar = async |table: &str| -> i64 {
        let query = format!("SELECT COUNT(*)::text FROM {table}");
        th.app
            .store()
            .system()
            .texts_unchecked(&query)
            .await
            .expect("count query")
            .into_iter()
            .next()
            .expect("count row")
            .parse()
            .expect("integer count")
    };
    DbCounts {
        containers: scalar("containers").await,
        blocks: scalar("blocks").await,
        container_members: scalar("container_members").await,
        container_teams: scalar("container_teams").await,
    }
}

#[tokio::test]
async fn create_board_and_wiki_with_initial_users_and_teams_atomically() {
    let th = Setup::native().start().await.init_basic().await;
    let admin = &th.client;
    let admin_id = admin.me().await.id;
    let editor = &th.client2;
    let editor_id = editor.me().await.id;
    let viewer = th.add_user("init-viewer").await;
    let viewer_id = viewer.me().await.id;
    let team_user = th.add_user("init-team-user").await;
    let team_user_id = team_user.me().await.id;
    let boosted = th.add_user("init-boosted").await;
    let boosted_id = boosted.me().await.id;
    let outsider = th.add_user("init-outsider").await;

    let team: Value = admin
        .post(&format!("{ROOT_WS}/teams"), &json!({"name": "Reviewers"}))
        .await
        .ok_json();
    let team_id = team["id"].as_str().expect("team id");
    for uid in [&team_user_id, &boosted_id] {
        admin
            .put(
                &format!("{ROOT_WS}/teams/{team_id}/members/{uid}"),
                &json!({}),
            )
            .await
            .check_no_content();
    }

    let mut admin_ws = WorkspaceSocket::subscribe(&th, admin, ROOT_WORKSPACE_ID, &admin_id).await;
    let mut team_user_ws =
        WorkspaceSocket::subscribe(&th, &team_user, ROOT_WORKSPACE_ID, &team_user_id).await;

    // 1. Private board with firstView + initial users (including creator as admin and a
    //    direct viewer who also inherits commenter from the granted team) + team.
    let board: Container = admin
        .post(
            &format!("{ROOT_WS}/boards"),
            &json!({
                "visibility": "private",
                "title": "Secret Roadmap",
                "firstView": {"title": "Kanban", "viewType": "board"},
                "members": {
                    "users": [
                        {"userId": admin_id, "role": "admin"},
                        {"userId": editor_id, "role": "editor"},
                        {"userId": viewer_id, "role": "viewer"},
                        {"userId": boosted_id, "role": "viewer"},
                    ],
                    "teams": [
                        {"teamId": team_id, "role": "commenter"},
                    ],
                },
            }),
        )
        .await
        .created_json();

    // 5d `announce_created` WS broadcast for `boosted` must carry `inheritedRole` and
    // `effectiveRole` matching `getMembers`.
    let boosted_ev = admin_ws
        .expect("containerMemberChanged", "/member/userId", &boosted_id)
        .await;
    assert_eq!(boosted_ev["member"]["role"], json!("viewer"));
    assert_eq!(boosted_ev["member"]["inheritedRole"], json!("commenter"));
    assert_eq!(boosted_ev["member"]["effectiveRole"], json!("commenter"));

    // Team-only members receive the new board via `announce_created` (`containerChanged`
    // and bounded direct `containerMemberChanged`) with zero per-team-user
    // `containerMemberRemoved` fan-out.
    team_user_ws
        .expect("containerChanged", "/container/id", &board.id)
        .await;
    team_user_ws
        .expect("containerMemberChanged", "/member/userId", &admin_id)
        .await;
    for (label, rest) in [
        ("admin", admin_ws.drain().await),
        ("team_user", team_user_ws.drain().await),
    ] {
        assert!(
            rest.iter()
                .all(|ev| ev["type"] != json!("containerMemberRemoved")),
            "{label} must not receive per-team-user containerMemberRemoved events: {rest:?}"
        );
    }

    assert_initial_board_members_and_access(
        &board.id,
        (admin, &admin_id),
        (editor, &editor_id),
        (&viewer, &viewer_id),
        (&team_user, &team_user_id),
        &outsider,
    )
    .await;
    assert_scaffolded_board_and_wiki_initial_members(
        admin, editor, &editor_id, &team_user, team_id, &outsider,
    )
    .await;

    th.teardown().await;
}

async fn assert_initial_board_members_and_access(
    board_id: &str,
    (admin, admin_id): (&crate::common::Client, &str),
    (editor, editor_id): (&crate::common::Client, &str),
    (viewer, viewer_id): (&crate::common::Client, &str),
    (team_user, team_user_id): (&crate::common::Client, &str),
    outsider: &crate::common::Client,
) {
    let views: Vec<Value> = admin
        .get(&format!("{ROOT_WS}/boards/{board_id}/views"))
        .await
        .ok_json();
    assert_eq!(views.len(), 1, "firstView created in the same transaction");
    assert_eq!(views[0]["title"], json!("Kanban"), "first view title");

    let members: Vec<ContainerMember> = admin
        .get(&format!("{ROOT_WS}/containers/{board_id}/members"))
        .await
        .ok_json();
    let role_of = |uid: &str| {
        members
            .iter()
            .find(|m| m.user_id == uid)
            .map(ContainerMember::effective_role)
    };
    assert_eq!(role_of(admin_id), Some(ContainerRole::Admin), "admin role");
    assert_eq!(
        role_of(editor_id),
        Some(ContainerRole::Editor),
        "editor role"
    );
    assert_eq!(
        role_of(viewer_id),
        Some(ContainerRole::Viewer),
        "viewer role"
    );
    assert_eq!(
        role_of(team_user_id),
        Some(ContainerRole::Commenter),
        "team user effective role"
    );

    editor
        .post(
            &format!("{ROOT_WS}/boards/{board_id}/cards"),
            &json!({"title": "Editor Card"}),
        )
        .await
        .check_created();
    viewer
        .get(&format!("{ROOT_WS}/containers/{board_id}"))
        .await
        .check_ok();
    viewer
        .post(
            &format!("{ROOT_WS}/boards/{board_id}/cards"),
            &json!({"title": "Viewer Denied"}),
        )
        .await
        .check_forbidden();
    let team_perms: Value = team_user
        .get(&format!("{ROOT_WS}/containers/{board_id}/my-permissions"))
        .await
        .ok_json();
    assert_eq!(team_perms["canComment"], json!(true), "team canComment");
    assert_eq!(team_perms["canEdit"], json!(false), "team canEdit");
    outsider
        .get(&format!("{ROOT_WS}/containers/{board_id}"))
        .await
        .check_not_found();
}

async fn assert_scaffolded_board_and_wiki_initial_members(
    admin: &crate::common::Client,
    editor: &crate::common::Client,
    editor_id: &str,
    team_user: &crate::common::Client,
    team_id: &str,
    outsider: &crate::common::Client,
) {
    let scaffolded: Container = admin
        .post(
            &format!("{ROOT_WS}/boards"),
            &json!({
                "visibility": "private",
                "title": "Scaffolded Secret",
                "scaffold": true,
                "members": {"users": [{"userId": editor_id, "role": "editor"}]},
            }),
        )
        .await
        .created_json();
    assert_ne!(
        scaffolded.card_properties.len(),
        0,
        "scaffolded board has default properties"
    );
    editor
        .get(&format!("{ROOT_WS}/containers/{}", scaffolded.id))
        .await
        .check_ok();

    let wiki: Container = admin
        .post(
            &format!("{ROOT_WS}/wikis"),
            &json!({
                "visibility": "private",
                "title": "Private Knowledge",
                "members": {
                    "users": [{"userId": editor_id, "role": "editor"}],
                    "teams": [{"teamId": team_id, "role": "viewer"}],
                },
            }),
        )
        .await
        .created_json();
    editor
        .post(
            &format!("{ROOT_WS}/wikis/{}/pages", wiki.id),
            &json!({"title": "Design Doc"}),
        )
        .await
        .check_created();
    team_user
        .get(&format!("{ROOT_WS}/containers/{}", wiki.id))
        .await
        .check_ok();
    outsider
        .get(&format!("{ROOT_WS}/containers/{}", wiki.id))
        .await
        .check_not_found();
}

struct RollbackIds {
    admin_id: String,
    valid_user_id: String,
    guest_id: String,
    other_ws_user_id: String,
    other_ws_team: String,
    foreign_user_id: String,
    foreign_team_id: String,
}

async fn seed_rollback_ids(th: &TestServer) -> RollbackIds {
    let admin_id = th.client.me().await.id;
    let valid_user_id = th.client2.me().await.id;
    let guest_id = th.add_user("init-guest").await.me().await.id;
    make_guest(th, &guest_id).await;

    let other_ws_user_id = th.add_user("other-ws-user").await.me().await.id;
    let other_ws_id = another_workspace(th, &admin_id).await;
    th.app
        .store()
        .execute_unchecked(&format!(
            "UPDATE workspace_members SET role = 'admin' WHERE workspace_id = '{other_ws_id}' \
             AND user_id = '{admin_id}'"
        ))
        .await
        .expect("promote admin in other workspace");
    th.app
        .store()
        .add_workspace_member(&other_ws_id, &other_ws_user_id, WorkspaceRole::Member)
        .await
        .expect("join other workspace");
    th.app
        .store()
        .execute_unchecked(&format!(
            "DELETE FROM workspace_members WHERE workspace_id = '{ROOT_WORKSPACE_ID}' \
             AND user_id = '{other_ws_user_id}'"
        ))
        .await
        .expect("remove from root workspace");
    let other_ws_team = th
        .app
        .store()
        .create_team(&other_ws_id, "Other Workspace Team", &admin_id)
        .await
        .expect("create team in other workspace");

    let ws = fvoci_model::Workspace {
        id: new_id(),
        ..fvoci_model::Workspace::default()
    };
    let other_org_id = th
        .app
        .store()
        .system()
        .create_organization("Foreign Org", &ws)
        .await
        .expect("foreign org");
    let foreign_store = th
        .app
        .store()
        .system()
        .for_org(&other_org_id)
        .expect("foreign scoped store");
    let mut foreign_user = fvoci_model::User {
        id: new_id(),
        username: "foreign_user".to_owned(),
        email: "foreign_user@sample.com".to_owned(),
        ..fvoci_model::User::default()
    };
    foreign_store
        .create_user(&mut foreign_user)
        .await
        .expect("foreign user");
    foreign_store
        .execute_unchecked(&format!(
            "UPDATE workspace_members SET role = 'admin' WHERE workspace_id = '{}' AND user_id = '{}'",
            ws.id, foreign_user.id
        ))
        .await
        .expect("foreign ws admin");
    let foreign_team_id = foreign_store
        .create_team(&ws.id, "Foreign Team", &foreign_user.id)
        .await
        .expect("foreign team");

    RollbackIds {
        admin_id,
        valid_user_id,
        guest_id,
        other_ws_user_id,
        other_ws_team,
        foreign_user_id: foreign_user.id,
        foreign_team_id,
    }
}

async fn assert_board_and_wiki_rollback(
    th: &TestServer,
    label: &str,
    members: &Value,
    expected_status: StatusCode,
    expected_pointer: &str,
    before: &DbCounts,
) {
    for (kind, path, payload) in [
        (
            "board",
            format!("{ROOT_WS}/boards"),
            json!({
                "visibility": "private",
                "title": format!("Aborted Board {label}"),
                "firstView": {"title": "Aborted View", "viewType": "board"},
                "members": members,
            }),
        ),
        (
            "wiki",
            format!("{ROOT_WS}/wikis"),
            json!({
                "visibility": "private",
                "title": format!("Aborted Wiki {label}"),
                "members": members,
            }),
        ),
    ] {
        let resp = th.client.post(&path, &payload).await;
        assert_eq!(
            resp.status,
            expected_status,
            "{kind} ({label}): {}",
            resp.text()
        );
        let body: Value = resp.value();
        let pointer = body["pointer"]
            .as_str()
            .or_else(|| body["errors"][0]["pointer"].as_str());
        assert_eq!(pointer, Some(expected_pointer), "{kind} ({label}): {body}");
        if expected_status == StatusCode::FORBIDDEN {
            assert_eq!(
                body["reason"],
                json!("guest_role_limit"),
                "{kind} ({label})"
            );
        }
        assert_eq!(
            &count_rows(th).await,
            before,
            "{kind} ({label}) rolled back"
        );
    }
}

fn rollback_cases(ids: &RollbackIds) -> Vec<(&'static str, Value, StatusCode, &'static str)> {
    vec![
        (
            "unknown uuid",
            json!({"users": [{"userId": ids.valid_user_id, "role": "viewer"}, {"userId": new_id(), "role": "editor"}]}),
            StatusCode::BAD_REQUEST,
            "/members/users/1/userId",
        ),
        (
            "cross-workspace user",
            json!({"users": [{"userId": ids.valid_user_id, "role": "viewer"}, {"userId": ids.other_ws_user_id, "role": "editor"}]}),
            StatusCode::BAD_REQUEST,
            "/members/users/1/userId",
        ),
        (
            "cross-org user",
            json!({"users": [{"userId": ids.valid_user_id, "role": "viewer"}, {"userId": ids.foreign_user_id, "role": "editor"}]}),
            StatusCode::BAD_REQUEST,
            "/members/users/1/userId",
        ),
        (
            "cross-workspace team",
            json!({"users": [{"userId": ids.valid_user_id, "role": "viewer"}], "teams": [{"teamId": ids.other_ws_team, "role": "editor"}]}),
            StatusCode::BAD_REQUEST,
            "/members/teams/0/teamId",
        ),
        (
            "cross-org team",
            json!({"users": [{"userId": ids.valid_user_id, "role": "viewer"}], "teams": [{"teamId": ids.foreign_team_id, "role": "editor"}]}),
            StatusCode::BAD_REQUEST,
            "/members/teams/0/teamId",
        ),
        (
            "guest as admin",
            json!({"users": [{"userId": ids.valid_user_id, "role": "viewer"}, {"userId": ids.guest_id, "role": "admin"}]}),
            StatusCode::FORBIDDEN,
            "/members/users/1/role",
        ),
        (
            "duplicate user",
            json!({"users": [{"userId": ids.valid_user_id, "role": "viewer"}, {"userId": ids.valid_user_id, "role": "editor"}]}),
            StatusCode::BAD_REQUEST,
            "/members/users/1/userId",
        ),
        (
            "malformed user uuid",
            json!({"users": [{"userId": "not-a-uuid", "role": "viewer"}]}),
            StatusCode::BAD_REQUEST,
            "/members/users/0/userId",
        ),
        (
            "duplicate team",
            json!({"teams": [{"teamId": ids.other_ws_team, "role": "viewer"}, {"teamId": ids.other_ws_team, "role": "editor"}]}),
            StatusCode::BAD_REQUEST,
            "/members/teams/1/teamId",
        ),
        (
            "creator non-admin",
            json!({"users": [{"userId": ids.admin_id, "role": "viewer"}]}),
            StatusCode::BAD_REQUEST,
            "/members/users/0/role",
        ),
        (
            "over cap users (201)",
            json!({"users": (0..=INITIAL_MEMBERS_MAX).map(|_| json!({"userId": new_id(), "role": "viewer"})).collect::<Vec<_>>()}),
            StatusCode::BAD_REQUEST,
            "/members/users",
        ),
        (
            "over cap teams (201)",
            json!({"teams": (0..=INITIAL_MEMBERS_MAX).map(|_| json!({"teamId": new_id(), "role": "viewer"})).collect::<Vec<_>>()}),
            StatusCode::BAD_REQUEST,
            "/members/teams",
        ),
    ]
}

#[tokio::test]
async fn create_board_and_wiki_roll_back_atomically_on_invalid_or_cross_org_members() {
    let th = Setup::native().start().await.init_basic().await;
    let ids = seed_rollback_ids(&th).await;
    let before = count_rows(&th).await;

    for (label, members, status, ptr) in rollback_cases(&ids) {
        assert_board_and_wiki_rollback(&th, label, &members, status, ptr, &before).await;
    }

    for path in [format!("{ROOT_WS}/boards"), format!("{ROOT_WS}/wikis")] {
        let resp = th
            .client
            .post(
                &path,
                &json!({"visibility": "private", "title": "Null Members", "members": null}),
            )
            .await;
        assert_eq!(
            resp.status,
            StatusCode::BAD_REQUEST,
            "{path}: {}",
            resp.text()
        );
        assert_eq!(count_rows(&th).await, before);
    }

    th.teardown().await;
}

fn system_category_id(categories: &Value) -> String {
    categories
        .as_array()
        .expect("categories array")
        .iter()
        .find(|c| c["type"] == json!("system"))
        .expect("system category")["id"]
        .as_str()
        .expect("default category id")
        .to_owned()
}

fn categories_have_container(body: &Value, board_id: &str) -> bool {
    body.as_array()
        .expect("categories array")
        .iter()
        .flat_map(|c| c["containerMetadata"].as_array().into_iter().flatten())
        .any(|m| m["containerId"] == json!(board_id))
}

async fn added_notification_recipients(
    app: &fvoci_server::app::App,
    board_id: &str,
) -> Vec<String> {
    app.store()
        .system()
        .texts_unchecked(&format!(
            "SELECT recipient_id::text FROM notification_outbox \
             WHERE container_id = '{board_id}' AND kind = 'added_to_container'"
        ))
        .await
        .expect("outbox query")
}

#[tokio::test]
async fn deferred_initial_member_filing_notifies_preserves_custom_and_skips_removed() {
    let th = Setup::native().start().await.init_basic().await;
    let (admin, invitee) = (&th.client, &th.client2);
    let invitee_id = invitee.me().await.id;
    let removed = th.add_user("removed-initial").await;
    let removed_id = removed.me().await.id;
    let ws_id = crate::common::ROOT_WORKSPACE_ID;

    let created: Value = admin
        .post(
            &format!("{ROOT_WS}/boards"),
            &json!({
                "visibility": "private",
                "title": "Deferred Filing Board",
                "members": {"users": [
                    {"userId": invitee_id, "role": "editor"},
                    {"userId": removed_id, "role": "viewer"},
                ]}
            }),
        )
        .await
        .created_json();
    let board_id = created["id"].as_str().expect("board id");

    assert!(
        th.app
            .finish_background(std::time::Duration::from_secs(5))
            .await,
        "deferred initial member filing completes"
    );
    let entry: Value = invitee.get(&format!("{ROOT_WS}/entry")).await.ok_json();
    let cats = &entry["categories"];
    assert!(
        categories_have_container(cats, board_id),
        "invitee filed after background task: {cats}"
    );
    let outbox = added_notification_recipients(&th.app, board_id).await;
    assert!(
        outbox.contains(&invitee_id) && outbox.contains(&removed_id),
        "both initial invitees queued for added_to_container: {outbox:?}"
    );

    // Invitee moves board to a custom category; late guarded filing preserves custom placement.
    let custom: Value = invitee
        .post(
            &format!("{ROOT_WS}/categories"),
            &json!({"name": "My Folder", "workspaceId": ws_id, "userId": invitee_id}),
        )
        .await
        .created_json();
    let custom_id = custom["id"].as_str().expect("custom cat id");
    invitee
        .put(
            &format!("{ROOT_WS}/categories/{custom_id}/containers/{board_id}"),
            &json!({}),
        )
        .await
        .check_no_content();
    let store = th.app.store();
    let overwritten = store
        .file_container_in_default_category_if_member(
            &invitee_id,
            ws_id,
            board_id,
            &system_category_id(cats),
        )
        .await
        .expect("guarded filing");
    assert!(!overwritten, "custom placement preserved on late filing");

    // Removing `removed` clears their filing and a late guarded filing inserts zero rows.
    admin
        .delete(&format!(
            "{ROOT_WS}/containers/{board_id}/members/{removed_id}"
        ))
        .await
        .check_no_content();
    let removed_entry: Value = removed.get(&format!("{ROOT_WS}/entry")).await.ok_json();
    let removed_cats = &removed_entry["categories"];
    let stale = store
        .file_container_in_default_category_if_member(
            &removed_id,
            ws_id,
            board_id,
            &system_category_id(removed_cats),
        )
        .await
        .expect("guarded filing after removal");
    assert!(!stale, "removed member must not receive stale filing");
    th.teardown().await;
}
