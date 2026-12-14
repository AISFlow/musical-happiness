//! API integration tests for server-owned container permissions (`S5`–`S10`):
//! - `S5` / `S6` / `S10`: `permissions`, `joinPermissions`, and `joinRole` on every
//!   container read (`getContainer` for board/wiki/journal/course/trip/diary,
//!   `getMyContainerPermissions`, `getBoardSnapshot`, and `getTrip`), plus `ETag` change on join.
//! - `S7`: `ContainerMember.effectiveRole` across direct, team-inherited, synthetic, and
//!   guest-redacted responses.
//! - `S8`: per-comment `canEdit` and `canDelete` on block comments (card, page, unit,
//!   trip note) and inline comments, verified against actual `PATCH`/`DELETE` handlers.
//! - `S9`: `WorkspaceMember.assignableRoles` across roles, self-demotion, and personal space.

mod comments;

use fvoci_model::Container;
use serde_json::{Value, json};

use crate::board_broadcasts::WorkspaceSocket;
use crate::board_snapshot::make_guest;
use crate::common::{Client, ROOT_WORKSPACE_ID, ROOT_WS, Setup};
use crate::diaries::a_diary;
use crate::own_space::own_workspace;

pub(super) fn doc(text: &str) -> Value {
    json!({"type": "doc", "content": [
        {"type": "paragraph", "content": [{"type": "text", "text": text}]}
    ]})
}

pub(super) async fn put_member(
    client: &Client,
    ws: &str,
    container_id: &str,
    user_id: &str,
    role: &str,
) {
    client
        .post(
            &format!("{ws}/containers/{container_id}/members"),
            &json!({"userId": user_id, "role": role}),
        )
        .await
        .check_ok();
}

pub(super) async fn post_container(
    client: &Client,
    ws: &str,
    kind: &str,
    body: Value,
) -> Container {
    client
        .post(&format!("{ws}/{kind}"), &body)
        .await
        .created_json()
}

pub(super) fn find_by_key(list: &Value, key: &str, want: &str) -> Value {
    list.as_array()
        .expect("json array")
        .iter()
        .find(|item| item[key] == json!(want))
        .cloned()
        .expect("expected entry missing")
}

async fn assert_joined_board_clears_offer_and_rotates_etag(
    member: &Client,
    board_id: &str,
    etag_before: &str,
) {
    member
        .post_empty(&format!("{ROOT_WS}/containers/{board_id}/join"))
        .await
        .check_ok();
    let snap_after_resp = member
        .get(&format!("{ROOT_WS}/boards/{board_id}/snapshot"))
        .await;
    snap_after_resp.check_ok();
    assert_ne!(
        snap_after_resp.header("etag"),
        etag_before,
        "joining rotates snapshot ETag"
    );
    let snap_after: Value = snap_after_resp.value();
    assert_eq!(
        snap_after["permissions"]["canEdit"],
        json!(true),
        "joined snapshot canEdit"
    );
    assert!(
        snap_after.get("joinPermissions").is_none(),
        "joined snapshot omits joinPermissions"
    );
    assert!(
        snap_after.get("joinRole").is_none(),
        "joined snapshot omits joinRole"
    );
    let read_after: Value = member
        .get(&format!("{ROOT_WS}/containers/{board_id}"))
        .await
        .ok_json();
    assert_eq!(
        read_after["permissions"]["canEdit"],
        json!(true),
        "joined getContainer canEdit"
    );
    assert!(
        read_after.get("joinPermissions").is_none(),
        "joined getContainer omits joinPermissions"
    );
}

async fn assert_open_board_join_and_etag(member: &Client, board_id: &str) {
    let board_read: Value = member
        .get(&format!("{ROOT_WS}/containers/{board_id}"))
        .await
        .ok_json();
    let my_perms: Value = member
        .get(&format!("{ROOT_WS}/containers/{board_id}/my-permissions"))
        .await
        .ok_json();
    let snap_resp = member
        .get(&format!("{ROOT_WS}/boards/{board_id}/snapshot"))
        .await;
    snap_resp.check_ok();
    let etag_before = snap_resp.header("etag");
    assert!(!etag_before.is_empty(), "snapshot etag before join");
    let board_snap: Value = snap_resp.value();

    assert_eq!(
        board_read["permissions"]["canEdit"],
        json!(false),
        "unjoined cannot edit"
    );
    assert_eq!(
        board_read["permissions"]["canComment"],
        json!(false),
        "unjoined cannot comment"
    );
    assert_eq!(
        board_read["joinRole"],
        json!("editor"),
        "join role is editor"
    );
    assert_eq!(
        board_read["joinPermissions"]["canEdit"],
        json!(true),
        "joining grants edit"
    );
    assert_eq!(
        board_read["joinPermissions"]["canComment"],
        json!(true),
        "joining grants comment"
    );
    assert_eq!(
        board_read["joinPermissions"]["canManageProperties"],
        json!(true),
        "joining grants manage properties"
    );
    assert_eq!(
        board_read["joinPermissions"]["canManageRoles"],
        json!(false),
        "joining does not grant manage roles"
    );
    assert_eq!(
        my_perms["joinRole"],
        json!("editor"),
        "my-permissions joinRole"
    );
    assert_eq!(
        my_perms["joinPermissions"], board_read["joinPermissions"],
        "my-permissions joinPermissions matches getContainer"
    );
    assert_eq!(
        board_snap["permissions"], board_read["permissions"],
        "snapshot permissions matches getContainer"
    );
    assert_eq!(board_snap["joinRole"], json!("editor"), "snapshot joinRole");
    assert_eq!(
        board_snap["joinPermissions"], board_read["joinPermissions"],
        "snapshot joinPermissions matches getContainer"
    );
    assert!(
        board_snap["board"].get("permissions").is_none(),
        "nested BoardSnapshot.board stays pure Container"
    );
    assert_joined_board_clears_offer_and_rotates_etag(member, board_id, &etag_before).await;
}

/// S5, S6, S10: every container read (board, wiki, journal, course, trip) returns
/// caller-scoped `permissions` and, when open and unjoined for a workspace worker,
/// `joinPermissions` + `joinRole`.
#[tokio::test]
async fn container_reads_carry_permissions_and_join_offer_across_kinds() {
    let th = Setup::native().start().await.init_basic().await;
    let (admin, member) = (&th.client, &th.client2);

    let board = post_container(
        admin,
        ROOT_WS,
        "boards",
        json!({"visibility": "open", "minimumRole": "editor", "title": "Open Board"}),
    )
    .await;
    let wiki = post_container(
        admin,
        ROOT_WS,
        "wikis",
        json!({"visibility": "open", "minimumRole": "commenter", "title": "Open Wiki"}),
    )
    .await;
    let journal = post_container(
        admin,
        ROOT_WS,
        "journals",
        json!({"visibility": "open", "minimumRole": "viewer", "title": "Open Journal"}),
    )
    .await;
    let course = post_container(
        admin,
        ROOT_WS,
        "courses",
        json!({"visibility": "open", "minimumRole": "viewer", "title": "Open Course"}),
    )
    .await;
    let trip = post_container(
        admin,
        ROOT_WS,
        "trips",
        json!({"visibility": "open", "minimumRole": "editor", "title": "Open Trip"}),
    )
    .await;

    for id in [&board.id, &wiki.id, &journal.id, &course.id, &trip.id] {
        let read: Value = admin
            .get(&format!("{ROOT_WS}/containers/{id}"))
            .await
            .ok_json();
        assert_eq!(read["permissions"]["canEdit"], json!(true), "{id}");
        assert_eq!(read["permissions"]["canManageRoles"], json!(true), "{id}");
        assert!(read.get("joinPermissions").is_none(), "{id}");
        assert!(read.get("joinRole").is_none(), "{id}");
    }

    assert_open_board_join_and_etag(member, &board.id).await;

    let wiki_read: Value = member
        .get(&format!("{ROOT_WS}/containers/{}", wiki.id))
        .await
        .ok_json();
    assert_eq!(wiki_read["permissions"]["canComment"], json!(false));
    assert_eq!(wiki_read["joinRole"], json!("commenter"));
    assert_eq!(wiki_read["joinPermissions"]["canEdit"], json!(false));
    assert_eq!(wiki_read["joinPermissions"]["canComment"], json!(true));

    for (label, id) in [("journal", &journal.id), ("course", &course.id)] {
        let read: Value = member
            .get(&format!("{ROOT_WS}/containers/{id}"))
            .await
            .ok_json();
        assert_eq!(read["permissions"]["canEdit"], json!(false), "{label}");
        assert_eq!(read["joinRole"], json!("viewer"), "{label}");
        assert_eq!(read["joinPermissions"]["canEdit"], json!(false), "{label}");
        assert_eq!(
            read["joinPermissions"]["canComment"],
            json!(false),
            "{label}"
        );
    }

    let trip_read: Value = member
        .get(&format!("{ROOT_WS}/containers/{}", trip.id))
        .await
        .ok_json();
    let trip_snap: Value = member
        .get(&format!("{ROOT_WS}/trips/{}", trip.id))
        .await
        .ok_json();
    assert_eq!(trip_read["joinRole"], json!("editor"));
    assert_eq!(trip_read["joinPermissions"]["canEdit"], json!(true));
    assert_eq!(trip_snap["permissions"], trip_read["permissions"]);
    assert_eq!(trip_snap["joinRole"], json!("editor"));
    assert_eq!(trip_snap["joinPermissions"], trip_read["joinPermissions"]);

    th.teardown().await;
}

async fn attach_team_role(
    admin: &Client,
    name: &str,
    members: &[&str],
    container_id: &str,
    role: &str,
) {
    let team: Value = admin
        .post(&format!("{ROOT_WS}/teams"), &json!({"name": name}))
        .await
        .ok_json();
    let team_id = team["id"].as_str().expect("team id");
    for uid in members {
        admin
            .put(
                &format!("{ROOT_WS}/teams/{team_id}/members/{uid}"),
                &json!({}),
            )
            .await
            .check_no_content();
    }
    admin
        .put(
            &format!("{ROOT_WS}/containers/{container_id}/teams/{team_id}"),
            &json!({"role": role}),
        )
        .await
        .check_no_content();
}

/// S5, S6, S10: workspace admins retain manager flags in `joinPermissions` on open
/// containers they have not joined, while private containers, guests, team members, and
/// personal-space diaries carry `permissions` with no `joinPermissions` / `joinRole`.
#[tokio::test]
async fn join_offer_handles_workspace_admins_guests_team_members_and_diaries() {
    let th = Setup::native().start().await.init_basic().await;
    let (admin, member) = (&th.client, &th.client2);
    let guest_client = th.add_user("guest-reader").await;
    let guest_id = guest_client.me().await.id;
    make_guest(&th, &guest_id).await;

    let wiki = post_container(
        admin,
        ROOT_WS,
        "wikis",
        json!({"visibility": "open", "minimumRole": "commenter", "title": "Open Wiki"}),
    )
    .await;
    let journal = post_container(
        admin,
        ROOT_WS,
        "journals",
        json!({"visibility": "open", "minimumRole": "viewer", "title": "Open Journal"}),
    )
    .await;
    let private_wiki = post_container(
        member,
        ROOT_WS,
        "wikis",
        json!({"visibility": "private", "title": "Member Private Wiki"}),
    )
    .await;
    let member_open_board = post_container(
        member,
        ROOT_WS,
        "boards",
        json!({"visibility": "open", "minimumRole": "editor", "title": "Member Open Board"}),
    )
    .await;

    let admin_open: Value = admin
        .get(&format!("{ROOT_WS}/containers/{}", member_open_board.id))
        .await
        .ok_json();
    assert_eq!(admin_open["permissions"]["canManageRoles"], json!(true));
    assert_eq!(admin_open["permissions"]["canDelete"], json!(true));
    assert_eq!(admin_open["permissions"]["canEdit"], json!(false));
    assert_eq!(admin_open["joinRole"], json!("editor"));
    assert_eq!(admin_open["joinPermissions"]["canEdit"], json!(true));
    assert_eq!(admin_open["joinPermissions"]["canManageRoles"], json!(true));
    assert_eq!(admin_open["joinPermissions"]["canDelete"], json!(true));

    let admin_private: Value = admin
        .get(&format!("{ROOT_WS}/containers/{}", private_wiki.id))
        .await
        .ok_json();
    assert_eq!(admin_private["permissions"]["canManageRoles"], json!(true));
    assert_eq!(admin_private["permissions"]["canEdit"], json!(false));
    assert!(admin_private.get("joinPermissions").is_none());

    put_member(admin, ROOT_WS, &wiki.id, &guest_id, "viewer").await;
    let guest_wiki: Value = guest_client
        .get(&format!("{ROOT_WS}/containers/{}", wiki.id))
        .await
        .ok_json();
    assert_eq!(guest_wiki["permissions"]["canEdit"], json!(false));
    assert!(guest_wiki.get("joinPermissions").is_none());

    let member_id = member.me().await.id;
    attach_team_role(admin, "Readers", &[&member_id], &journal.id, "viewer").await;
    let team_journal: Value = member
        .get(&format!("{ROOT_WS}/containers/{}", journal.id))
        .await
        .ok_json();
    assert!(team_journal.get("joinPermissions").is_none());

    assert_diary_permissions_block_sharing_and_role_management(admin).await;

    th.teardown().await;
}

async fn assert_diary_permissions_block_sharing_and_role_management(admin: &Client) {
    let own_ws = own_workspace(admin).await.id;
    let diary_path = a_diary(admin, &format!("/w/{own_ws}")).await;
    let diary_id = crate::diaries::last_of(&diary_path);
    let diary_read: Value = admin
        .get(&format!("/w/{own_ws}/containers/{diary_id}"))
        .await
        .ok_json();
    let diary_my_perms: Value = admin
        .get(&format!("/w/{own_ws}/containers/{diary_id}/my-permissions"))
        .await
        .ok_json();
    assert_eq!(
        diary_read["permissions"]["canEdit"],
        json!(true),
        "diary owner canEdit on getContainer"
    );
    assert_eq!(
        diary_read["permissions"]["canDelete"],
        json!(true),
        "diary owner canDelete on getContainer"
    );
    assert_eq!(
        diary_read["permissions"]["canShare"],
        json!(false),
        "getContainer must report canShare=false for diaries"
    );
    assert_eq!(
        diary_read["permissions"]["canManageRoles"],
        json!(false),
        "getContainer must report canManageRoles=false for diaries"
    );
    assert_eq!(
        diary_read["permissions"]["canManageVisibility"],
        json!(false),
        "getContainer must report canManageVisibility=false for diaries"
    );
    assert!(
        diary_read.get("joinPermissions").is_none(),
        "diary getContainer omits joinPermissions"
    );
    assert_eq!(
        diary_my_perms["canEdit"],
        json!(true),
        "diary owner canEdit on getMyContainerPermissions"
    );
    assert_eq!(
        diary_my_perms["canDelete"],
        json!(true),
        "diary owner canDelete on getMyContainerPermissions"
    );
    assert_eq!(
        diary_my_perms["canShare"],
        json!(false),
        "getMyContainerPermissions must report canShare=false for diaries"
    );
    assert_eq!(
        diary_my_perms["canManageRoles"],
        json!(false),
        "getMyContainerPermissions must report canManageRoles=false for diaries"
    );
    assert_eq!(
        diary_my_perms["canManageVisibility"],
        json!(false),
        "getMyContainerPermissions must report canManageVisibility=false for diaries"
    );
    assert!(
        diary_my_perms.get("joinPermissions").is_none(),
        "diary getMyContainerPermissions omits joinPermissions"
    );
}

/// S7: `ContainerMember.effectiveRole` resolves direct role vs team inheritance on
/// `getMembers`, `getBoardSnapshot`, `addMember`, `updateMember`, and `joinContainer`,
/// and keeps guest redaction consistent.
#[tokio::test]
async fn container_member_effective_role_resolves_direct_and_team_inheritance() {
    let th = Setup::native().start().await.init_basic().await;
    let admin = &th.client;
    let admin_id = admin.me().await.id;
    let boosted = th.add_user("boosted").await;
    let boosted_id = boosted.me().await.id;
    let team_only_id = th.add_user("team-only").await.me().await.id;
    let guest_id = th.client2.me().await.id;
    make_guest(&th, &guest_id).await;

    let board = post_container(
        admin,
        ROOT_WS,
        "boards",
        json!({"visibility": "private", "title": "Effective Roles"}),
    )
    .await;
    let added: Value = admin
        .post(
            &format!("{ROOT_WS}/containers/{}/members", board.id),
            &json!({"userId": boosted_id, "role": "viewer"}),
        )
        .await
        .ok_json();
    assert_eq!(added["role"], json!("viewer"));
    assert_eq!(added["effectiveRole"], json!("viewer"));
    put_member(admin, ROOT_WS, &board.id, &guest_id, "viewer").await;

    attach_team_role(
        admin,
        "Editors",
        &[&admin_id, &boosted_id],
        &board.id,
        "editor",
    )
    .await;
    attach_team_role(
        admin,
        "Commenters",
        &[&team_only_id],
        &board.id,
        "commenter",
    )
    .await;

    let members: Value = admin
        .get(&format!("{ROOT_WS}/containers/{}/members", board.id))
        .await
        .ok_json();
    let snap: Value = admin
        .get(&format!("{ROOT_WS}/boards/{}/snapshot", board.id))
        .await
        .ok_json();
    for source in [&members, &snap["members"]] {
        let m_admin = find_by_key(source, "userId", &admin_id);
        assert_eq!(m_admin["role"], json!("admin"));
        assert_eq!(m_admin["inheritedRole"], json!("editor"));
        assert_eq!(m_admin["effectiveRole"], json!("admin"));

        let m_boosted = find_by_key(source, "userId", &boosted_id);
        assert_eq!(m_boosted["role"], json!("viewer"));
        assert_eq!(m_boosted["inheritedRole"], json!("editor"));
        assert_eq!(m_boosted["effectiveRole"], json!("editor"));

        let m_team = find_by_key(source, "userId", &team_only_id);
        assert_eq!(m_team["synthetic"], json!(true));
        assert_eq!(m_team["effectiveRole"], json!("commenter"));
    }

    let guest_members: Value = th
        .client2
        .get(&format!("{ROOT_WS}/containers/{}/members", board.id))
        .await
        .ok_json();
    let g_boosted = find_by_key(&guest_members, "userId", &boosted_id);
    assert_eq!(g_boosted["role"], json!("editor"));
    assert_eq!(g_boosted["effectiveRole"], json!("editor"));
    assert!(g_boosted.get("inheritedRole").is_none());
    assert!(g_boosted.get("synthetic").is_none());

    assert_member_write_and_ws_parity(
        &th,
        &board.id,
        &admin_id,
        (&boosted, &boosted_id),
        &team_only_id,
        &guest_id,
    )
    .await;
    th.teardown().await;
}

async fn assert_member_write_and_ws_parity(
    th: &crate::common::TestServer,
    board_id: &str,
    admin_id: &str,
    (boosted, boosted_id): (&Client, &str),
    team_only_id: &str,
    guest_id: &str,
) {
    let admin = &th.client;
    let mut admin_ws = WorkspaceSocket::subscribe(th, admin, ROOT_WORKSPACE_ID, admin_id).await;
    let mut guest_ws =
        WorkspaceSocket::subscribe(th, &th.client2, ROOT_WORKSPACE_ID, guest_id).await;

    let updated: Value = admin
        .put(
            &format!("{ROOT_WS}/containers/{board_id}/members/{boosted_id}"),
            &json!({"role": "commenter"}),
        )
        .await
        .ok_json();
    assert_eq!(updated["role"], json!("commenter"), "updated direct role");
    assert_eq!(
        updated["inheritedRole"],
        json!("editor"),
        "updated inheritedRole"
    );
    assert_eq!(
        updated["effectiveRole"],
        json!("editor"),
        "updated effectiveRole"
    );

    let after_update: Value = admin
        .get(&format!("{ROOT_WS}/containers/{board_id}/members"))
        .await
        .ok_json();
    assert_eq!(
        find_by_key(&after_update, "userId", boosted_id),
        updated,
        "updateMember response must match getMembers"
    );
    let admin_ev = admin_ws
        .expect("containerMemberChanged", "/member/userId", boosted_id)
        .await;
    assert_eq!(
        admin_ev["member"], updated,
        "worker WS containerMemberChanged must match updateMember and getMembers"
    );
    let guest_ev = guest_ws
        .expect("containerMemberChanged", "/member/userId", boosted_id)
        .await;
    assert_eq!(
        guest_ev["member"]["role"],
        json!("editor"),
        "guest WS redacted role"
    );
    assert_eq!(
        guest_ev["member"]["effectiveRole"],
        json!("editor"),
        "guest WS effectiveRole"
    );
    assert!(
        guest_ev["member"].get("inheritedRole").is_none(),
        "guest WS event must not leak inheritedRole"
    );
    assert!(
        guest_ev["member"].get("synthetic").is_none(),
        "guest WS event must not leak synthetic flag"
    );

    let added_team_user: Value = admin
        .post(
            &format!("{ROOT_WS}/containers/{board_id}/members"),
            &json!({"userId": team_only_id, "role": "viewer"}),
        )
        .await
        .ok_json();
    assert_eq!(
        added_team_user["role"],
        json!("viewer"),
        "addMember direct role"
    );
    assert_eq!(
        added_team_user["inheritedRole"],
        json!("commenter"),
        "addMember inheritedRole"
    );
    assert_eq!(
        added_team_user["effectiveRole"],
        json!("commenter"),
        "addMember effectiveRole"
    );
    let after_add: Value = admin
        .get(&format!("{ROOT_WS}/containers/{board_id}/members"))
        .await
        .ok_json();
    assert_eq!(
        find_by_key(&after_add, "userId", team_only_id),
        added_team_user,
        "addMember response must match getMembers"
    );
    let add_ev = admin_ws
        .expect("containerMemberChanged", "/member/userId", team_only_id)
        .await;
    assert_eq!(
        add_ev["member"], added_team_user,
        "WS addMember event must match response"
    );

    assert_join_member_and_ws_parity(admin, (boosted, boosted_id), &mut admin_ws).await;
}

async fn assert_join_member_and_ws_parity(
    admin: &Client,
    (boosted, boosted_id): (&Client, &str),
    admin_ws: &mut WorkspaceSocket,
) {
    let open = post_container(
        admin,
        ROOT_WS,
        "boards",
        json!({"visibility": "open", "minimumRole": "commenter", "title": "Join Check"}),
    )
    .await;
    attach_team_role(admin, "OpenEditors", &[boosted_id], &open.id, "editor").await;
    admin_ws.drain().await;
    let joined: Value = boosted
        .post_empty(&format!("{ROOT_WS}/containers/{}/join", open.id))
        .await
        .ok_json();
    assert_eq!(
        joined["role"],
        json!("commenter"),
        "joinContainer direct role"
    );
    assert_eq!(
        joined["inheritedRole"],
        json!("editor"),
        "joinContainer inheritedRole"
    );
    assert_eq!(
        joined["effectiveRole"],
        json!("editor"),
        "joinContainer effectiveRole"
    );
    let open_members: Value = admin
        .get(&format!("{ROOT_WS}/containers/{}/members", open.id))
        .await
        .ok_json();
    assert_eq!(
        find_by_key(&open_members, "userId", boosted_id),
        joined,
        "joinContainer response must match getMembers"
    );
    let join_ev = admin_ws
        .expect("containerMemberChanged", "/member/userId", boosted_id)
        .await;
    assert_eq!(
        join_ev["member"], joined,
        "WS joinContainer event must match response"
    );
}

/// S9: `WorkspaceMember.assignableRoles` reflects `may_become` and sole-admin protection
/// (`409 last_admin`) for workspace admins, clears on self-demotion, and is empty in
/// personal spaces.
#[tokio::test]
async fn workspace_members_carry_server_assignable_roles() {
    let th = Setup::native().start().await.init_basic().await;
    let admin = &th.client;
    let admin_id = admin.me().await.id;
    let member_id = th.client2.me().await.id;
    let guest_client = th.add_user("ws-guest").await;
    let guest_id = guest_client.me().await.id;
    make_guest(&th, &guest_id).await;

    let members: Value = admin.get(&format!("{ROOT_WS}/members")).await.ok_json();
    let find = |list: &Value, uid: &str| -> Value {
        list.as_array()
            .expect("workspace members array")
            .iter()
            .find(|m| m["userId"] == json!(uid))
            .cloned()
            .expect("workspace member missing")
    };

    // Sole workspace admin cannot be demoted (409 last_admin), so `member` is omitted on
    // both `getWorkspaceMembers` and unchanged-role `setWorkspaceRole`.
    assert_eq!(
        find(&members, &admin_id)["assignableRoles"],
        json!(["admin"]),
        "sole admin cannot be demoted"
    );
    let sole_unchanged: Value = admin
        .put(
            &format!("{ROOT_WS}/members/{admin_id}"),
            &json!({"role": "admin"}),
        )
        .await
        .ok_json();
    assert_eq!(sole_unchanged["role"], json!("admin"));
    assert_eq!(
        sole_unchanged["assignableRoles"],
        json!(["admin"]),
        "unchanged sole-admin PUT keeps sole-admin protection"
    );
    assert_eq!(
        find(&members, &member_id)["assignableRoles"],
        json!(["admin", "member", "guest"])
    );
    assert_eq!(
        find(&members, &guest_id)["assignableRoles"],
        json!(["guest"])
    );

    // Promote member -> admin: now two admins exist, so both can be demoted to member.
    let promoted: Value = admin
        .put(
            &format!("{ROOT_WS}/members/{member_id}"),
            &json!({"role": "admin"}),
        )
        .await
        .ok_json();
    assert_eq!(promoted["role"], json!("admin"));
    assert_eq!(promoted["assignableRoles"], json!(["admin", "member"]));
    let admin_unchanged: Value = admin
        .put(
            &format!("{ROOT_WS}/members/{admin_id}"),
            &json!({"role": "admin"}),
        )
        .await
        .ok_json();
    assert_eq!(admin_unchanged["role"], json!("admin"));
    assert_eq!(
        admin_unchanged["assignableRoles"],
        json!(["admin", "member"]),
        "unchanged admin PUT reports demotable once another admin exists"
    );
    let two_admins: Value = admin.get(&format!("{ROOT_WS}/members")).await.ok_json();
    assert_eq!(
        find(&two_admins, &admin_id)["assignableRoles"],
        json!(["admin", "member"])
    );
    assert_eq!(
        find(&two_admins, &member_id)["assignableRoles"],
        json!(["admin", "member"])
    );

    // Admin demotes self -> member: caller is no longer an admin, so assignableRoles is [];
    // remaining sole admin (`client2`) now has `["admin"]` only.
    let demoted_self: Value = admin
        .put(
            &format!("{ROOT_WS}/members/{admin_id}"),
            &json!({"role": "member"}),
        )
        .await
        .ok_json();
    assert_eq!(demoted_self["role"], json!("member"));
    assert_eq!(demoted_self["assignableRoles"], json!([]));
    let sole_again: Value = th
        .client2
        .get(&format!("{ROOT_WS}/members"))
        .await
        .ok_json();
    assert_eq!(
        find(&sole_again, &member_id)["assignableRoles"],
        json!(["admin"]),
        "remaining sole admin cannot be demoted"
    );

    // Personal space: owner cannot manage roles, so assignableRoles is [].
    let own_ws = own_workspace(admin).await.id;
    let own_members: Value = admin.get(&format!("/w/{own_ws}/members")).await.ok_json();
    assert_eq!(find(&own_members, &admin_id)["assignableRoles"], json!([]));

    th.teardown().await;
}

/// Deliverable 7 (`#398`): joining an open container upgrades direct or team-inherited viewers
/// below `minimumRole`, and `canShare` folds both organization `publicLinks` and server
/// `allow_public_links` across `getContainer`, `getMyContainerPermissions`, `getBoardSnapshot`,
/// and `getTrip`.
#[tokio::test]
async fn join_offer_upgrades_lower_roles_and_can_share_respects_public_links_switches() {
    let th = Setup::local_mode().start().await.init_basic().await;
    let (admin, direct_viewer) = (&th.client, &th.client2);
    let direct_id = direct_viewer.me().await.id;
    let team_viewer = th.add_user("team-viewer-upgrade").await;
    let team_viewer_id = team_viewer.me().await.id;

    let board = post_container(
        admin,
        ROOT_WS,
        "boards",
        json!({"visibility": "open", "minimumRole": "editor", "title": "Upgrade Board"}),
    )
    .await;
    let trip = post_container(
        admin,
        ROOT_WS,
        "trips",
        json!({"visibility": "open", "minimumRole": "editor", "title": "Upgrade Trip"}),
    )
    .await;
    put_member(admin, ROOT_WS, &board.id, &direct_id, "viewer").await;
    attach_team_role(
        admin,
        "Open Viewers",
        &[&team_viewer_id],
        &board.id,
        "viewer",
    )
    .await;

    for (label, client) in [
        ("direct viewer", direct_viewer),
        ("team viewer", &team_viewer),
    ] {
        let read: Value = client
            .get(&format!("{ROOT_WS}/containers/{}", board.id))
            .await
            .ok_json();
        let snap: Value = client
            .get(&format!("{ROOT_WS}/boards/{}/snapshot", board.id))
            .await
            .ok_json();
        assert_eq!(read["permissions"]["canEdit"], json!(false), "{label}");
        assert_eq!(read["joinRole"], json!("editor"), "{label}");
        assert_eq!(read["joinPermissions"]["canEdit"], json!(true), "{label}");
        assert_eq!(snap["joinRole"], json!("editor"), "{label} snapshot");
        assert_eq!(snap["joinPermissions"]["canEdit"], json!(true), "{label}");
        client
            .post_empty(&format!("{ROOT_WS}/containers/{}/join", board.id))
            .await
            .check_ok();
        let after: Value = client
            .get(&format!("{ROOT_WS}/containers/{}", board.id))
            .await
            .ok_json();
        assert_eq!(
            after["permissions"]["canEdit"],
            json!(true),
            "{label} joined"
        );
        assert!(after.get("joinRole").is_none(), "{label} joinRole cleared");
    }

    // Disabling organization `publicLinks` clears `canShare` on every permission read.
    assert_can_share_flags(admin, &board.id, &trip.id, json!(true), "default").await;
    let org = crate::org_admin::org_of(&th).await;
    admin
        .patch(&format!("/org/{org}"), &json!({"publicLinks": false}))
        .await
        .check_ok();
    assert_can_share_flags(admin, &board.id, &trip.id, json!(false), "org off").await;
    th.teardown().await;
}

/// Server `allow_public_links = false` clears `canShare` even when the organization
/// enables public links.
#[tokio::test]
async fn server_public_links_disabled_clears_can_share_across_container_reads() {
    let server_off = Setup::native()
        .configure(|cfg| cfg.allow_public_links = false)
        .start()
        .await
        .init_basic()
        .await;
    let board_off = post_container(
        &server_off.client,
        ROOT_WS,
        "boards",
        json!({"visibility": "private", "title": "Server Off Board"}),
    )
    .await;
    let trip_off = post_container(
        &server_off.client,
        ROOT_WS,
        "trips",
        json!({"visibility": "private", "title": "Server Off Trip"}),
    )
    .await;
    assert_can_share_flags(
        &server_off.client,
        &board_off.id,
        &trip_off.id,
        json!(false),
        "server allow_public_links=false",
    )
    .await;
    server_off.teardown().await;
}

async fn assert_can_share_flags(
    client: &Client,
    board_id: &str,
    trip_id: &str,
    want: Value,
    label: &str,
) {
    let read: Value = client
        .get(&format!("{ROOT_WS}/containers/{board_id}"))
        .await
        .ok_json();
    let my: Value = client
        .get(&format!("{ROOT_WS}/containers/{board_id}/my-permissions"))
        .await
        .ok_json();
    let snap: Value = client
        .get(&format!("{ROOT_WS}/boards/{board_id}/snapshot"))
        .await
        .ok_json();
    let trip_snap: Value = client
        .get(&format!("{ROOT_WS}/trips/{trip_id}"))
        .await
        .ok_json();
    assert_eq!(read["permissions"]["canShare"], want, "{label} read");
    assert_eq!(my["canShare"], want, "{label} my-permissions");
    assert_eq!(snap["permissions"]["canShare"], want, "{label} snap");
    assert_eq!(trip_snap["permissions"]["canShare"], want, "{label} trip");
}
