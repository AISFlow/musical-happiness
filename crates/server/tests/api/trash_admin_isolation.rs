//! Explicit isolation proof for `9g` (coordinator decision 2026-12-12):
//! A workspace/organization administrator querying workspace or personal trash can NEVER
//! list, restore, or purge another member's personal WebDAV drive (neither in the shared
//! organization nor in the member's personal space) or personal-space containers.

use std::io;
use std::path::Path;

use fvoci_model::{Container, OrgKind, UserWorkspace};
use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::common::{ROOT_WORKSPACE_ID, ROOT_WS, Setup, TestServer};
use crate::dav_client::{dav_send, issue_dav_token};
use crate::own_space::own_workspace;

fn stored_blob_count(ts: &TestServer) -> usize {
    let dir = Path::new(&ts.config.file_storage_path).join("blobs");
    let entries = match std::fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return 0,
        Err(err) => panic!("failed to read blob directory {}: {err}", dir.display()),
    };
    let mut count = 0;
    for entry in entries {
        let entry = entry.unwrap_or_else(|err| {
            panic!("failed to read entry in {}: {err}", dir.display());
        });
        let path = entry.path();
        let file_type = entry.file_type().unwrap_or_else(|err| {
            panic!("failed to inspect file type of {}: {err}", path.display());
        });
        if file_type.is_file() {
            count += 1;
        }
    }
    count
}

async fn put_and_trash_dav(ts: &TestServer, base: &str, name: &str, token: &str, body: &[u8]) {
    let path = format!("{base}/{name}");
    let put = dav_send(
        &ts.base_url,
        "PUT",
        &path,
        Some(token),
        &[("content-type", "text/plain")],
        body.to_vec(),
    )
    .await;
    assert_eq!(put.status, StatusCode::CREATED, "PUT {path}");
    let del = dav_send(&ts.base_url, "DELETE", &path, Some(token), &[], vec![]).await;
    assert_eq!(del.status, StatusCode::NO_CONTENT, "DELETE {path}");
}

struct SeededTrash {
    user_id: String,
    own_ws: String,
    shared_personal_tok: String,
    own_personal_tok: String,
    shared_file_id: String,
    own_file_id: String,
    personal_board_id: String,
}

async fn fetch_trashed_file_id(
    client: &crate::common::Client,
    ws_path: &str,
    name: &str,
) -> String {
    let trash: Value = client
        .get(&format!("{ws_path}/trash/files?scope=personal"))
        .await
        .ok_json();
    trash
        .as_array()
        .expect("personal trash list")
        .iter()
        .find(|item| item["name"] == json!(name))
        .unwrap_or_else(|| panic!("expected {name} in personal trash"))["id"]
        .as_str()
        .expect("id")
        .to_owned()
}

async fn seed_admin_dav_trash(ts: &TestServer, shared_org_id: &str) {
    let admin_ws_tok = issue_dav_token(
        &ts.client,
        json!({"name": "Admin Workspace", "workspaceId": ROOT_WORKSPACE_ID}),
    )
    .await;
    put_and_trash_dav(
        ts,
        &format!("/dav/w/{ROOT_WORKSPACE_ID}"),
        "workspace-shared.txt",
        &admin_ws_tok.token,
        b"workspace-file-payload",
    )
    .await;
    let admin_personal_tok = issue_dav_token(
        &ts.client,
        json!({"name": "Admin Shared Personal", "orgId": shared_org_id}),
    )
    .await;
    put_and_trash_dav(
        ts,
        "/dav/personal",
        "admin-personal.txt",
        &admin_personal_tok.token,
        b"admin-personal-payload",
    )
    .await;
    let admin_board: Container = ts
        .client
        .post(
            &format!("{ROOT_WS}/boards"),
            &json!({"visibility": "private", "title": "Admin Shared Board"}),
        )
        .await
        .created_json();
    ts.client
        .delete(&format!("{ROOT_WS}/containers/{}", admin_board.id))
        .await
        .check_no_content();
}

async fn seed_member_and_admin_trash(ts: &TestServer) -> SeededTrash {
    let member = &ts.client2;
    let user_id = member.me().await.id;
    let member_workspaces: Vec<UserWorkspace> = member.get("/users/me/workspaces").await.ok_json();
    let shared_org_id = member_workspaces
        .iter()
        .find(|w| w.id == ROOT_WORKSPACE_ID)
        .expect("shared root workspace")
        .org_id
        .clone();
    let own_ws = own_workspace(member).await.id;
    assert_eq!(
        member_workspaces
            .iter()
            .find(|w| w.id == own_ws)
            .expect("member personal workspace")
            .kind,
        OrgKind::Personal,
        "member personal workspace belongs to a personal org"
    );

    let shared_tok = issue_dav_token(
        member,
        json!({"name": "Member Shared Personal", "orgId": shared_org_id}),
    )
    .await;
    put_and_trash_dav(
        ts,
        "/dav/personal",
        "member-shared-personal-secret.txt",
        &shared_tok.token,
        b"member-shared-org-personal-payload",
    )
    .await;

    let own_tok = issue_dav_token(member, json!({"name": "Member Own Space"})).await;
    put_and_trash_dav(
        ts,
        "/dav/personal",
        "member-own-space-secret.txt",
        &own_tok.token,
        b"member-own-space-personal-payload",
    )
    .await;

    let member_board: Container = member
        .post(
            &format!("/w/{own_ws}/boards"),
            &json!({"visibility": "private", "title": "Member Personal Board"}),
        )
        .await
        .created_json();
    member
        .delete(&format!("/w/{own_ws}/containers/{}", member_board.id))
        .await
        .check_no_content();

    seed_admin_dav_trash(ts, &shared_org_id).await;
    assert_eq!(stored_blob_count(ts), 4, "four distinct blobs on disk");

    SeededTrash {
        user_id,
        shared_file_id: fetch_trashed_file_id(member, ROOT_WS, "member-shared-personal-secret.txt")
            .await,
        own_file_id: fetch_trashed_file_id(
            member,
            &format!("/w/{own_ws}"),
            "member-own-space-secret.txt",
        )
        .await,
        own_ws,
        shared_personal_tok: shared_tok.token,
        own_personal_tok: own_tok.token,
        personal_board_id: member_board.id,
    }
}

async fn assert_admin_cannot_see_or_touch_member_trash(ts: &TestServer, seeded: &SeededTrash) {
    let admin = &ts.client;
    for query in ["", "?scope=workspace", "?scope=personal"] {
        let items: Value = admin
            .get(&format!("{ROOT_WS}/trash/files{query}"))
            .await
            .ok_json();
        let names: Vec<&str> = items
            .as_array()
            .expect("trash files array")
            .iter()
            .filter_map(|item| item["name"].as_str())
            .collect();
        assert!(
            !names.contains(&"member-shared-personal-secret.txt"),
            "{query}: {names:?}"
        );
        assert!(
            !names.contains(&"member-own-space-secret.txt"),
            "{query}: {names:?}"
        );
    }
    for (label, bad_query) in [
        (
            "unknown userId param",
            format!("?userId={}", seeded.user_id),
        ),
        ("unknown member scope", "?scope=member".to_owned()),
        (
            "personal scope with userId param",
            format!("?scope=personal&userId={}", seeded.user_id),
        ),
    ] {
        let resp = admin
            .get(&format!("{ROOT_WS}/trash/files{bad_query}"))
            .await;
        assert_eq!(resp.status, StatusCode::BAD_REQUEST, "{label}");
    }
    for file_id in [&seeded.shared_file_id, &seeded.own_file_id] {
        for scope in ["workspace", "personal"] {
            admin
                .post(
                    &format!("{ROOT_WS}/trash/files/{file_id}/restore?scope={scope}"),
                    &json!({}),
                )
                .await
                .check_not_found();
            admin
                .delete(&format!("{ROOT_WS}/trash/files/{file_id}?scope={scope}"))
                .await
                .check_not_found();
        }
    }
    let admin_containers: Value = admin
        .get(&format!("{ROOT_WS}/trash/containers"))
        .await
        .ok_json();
    assert!(
        !admin_containers
            .as_array()
            .expect("trashed containers")
            .iter()
            .any(|item| item["id"] == json!(seeded.personal_board_id)),
        "member personal-space container must never appear in workspace trash"
    );
    admin
        .post_empty(&format!(
            "{ROOT_WS}/containers/{}/restore",
            seeded.personal_board_id
        ))
        .await
        .check_not_found();
    admin
        .delete(&format!(
            "{ROOT_WS}/trash/containers/{}",
            seeded.personal_board_id
        ))
        .await
        .check_not_found();
    // Direct requests aimed at the member's own-space workspace are also refused (404).
    for own_route in [
        format!("/w/{}/trash/files", seeded.own_ws),
        format!("/w/{}/trash/containers", seeded.own_ws),
    ] {
        admin.get(&own_route).await.check_not_found();
    }
}

#[tokio::test]
async fn admin_cannot_list_restore_or_purge_another_members_personal_drive_or_personal_space_trash()
{
    let ts = Setup::native().start().await.init_basic().await;
    let seeded = seed_member_and_admin_trash(&ts).await;
    assert_admin_cannot_see_or_touch_member_trash(&ts, &seeded).await;

    let emptied: Value = ts
        .client
        .delete(&format!("{ROOT_WS}/trash"))
        .await
        .ok_json();
    assert_eq!(emptied["purgedContainers"], json!(1), "{emptied}");
    assert_eq!(emptied["purgedFiles"], json!(2), "{emptied}");
    assert_eq!(stored_blob_count(&ts), 2);

    ts.client2
        .post(
            &format!(
                "{ROOT_WS}/trash/files/{}/restore?scope=personal",
                seeded.shared_file_id
            ),
            &json!({}),
        )
        .await
        .check_no_content();
    let get_shared = dav_send(
        &ts.base_url,
        "GET",
        "/dav/personal/member-shared-personal-secret.txt",
        Some(&seeded.shared_personal_tok),
        &[],
        vec![],
    )
    .await;
    assert_eq!(get_shared.status, StatusCode::OK);
    assert_eq!(get_shared.body, b"member-shared-org-personal-payload");

    ts.client2
        .post(
            &format!(
                "/w/{}/trash/files/{}/restore?scope=personal",
                seeded.own_ws, seeded.own_file_id
            ),
            &json!({}),
        )
        .await
        .check_no_content();
    let get_own = dav_send(
        &ts.base_url,
        "GET",
        "/dav/personal/member-own-space-secret.txt",
        Some(&seeded.own_personal_tok),
        &[],
        vec![],
    )
    .await;
    assert_eq!(get_own.status, StatusCode::OK);
    assert_eq!(get_own.body, b"member-own-space-personal-payload");

    let member_trashed_containers: Value = ts
        .client2
        .get(&format!("/w/{}/trash/containers", seeded.own_ws))
        .await
        .ok_json();
    assert!(
        member_trashed_containers
            .as_array()
            .expect("member trashed containers")
            .iter()
            .any(|item| item["id"] == json!(seeded.personal_board_id)),
        "member personal-space board must survive admin emptyWorkspaceTrash: {member_trashed_containers}"
    );
    let restored_board: Container = ts
        .client2
        .post_empty(&format!(
            "/w/{}/containers/{}/restore",
            seeded.own_ws, seeded.personal_board_id
        ))
        .await
        .ok_json();
    assert_eq!(restored_board.id, seeded.personal_board_id);
    assert_eq!(restored_board.title, "Member Personal Board");
    let read_board: Value = ts
        .client2
        .get(&format!(
            "/w/{}/containers/{}",
            seeded.own_ws, seeded.personal_board_id
        ))
        .await
        .ok_json();
    assert_eq!(read_board["title"], json!("Member Personal Board"));

    ts.teardown().await;
}
