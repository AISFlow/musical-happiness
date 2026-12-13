//! API integration tests for server-owned container permissions (`S5`–`S10`):
//! - `S5` / `S6` / `S10`: `permissions`, `joinPermissions`, and `joinRole` on every
//!   container read (`getContainer` for board/wiki/journal/course/trip/diary,
//!   `getMyContainerPermissions`, `getBoardSnapshot`, and `getTrip`), plus `ETag` change on join.
//! - `S7`: `ContainerMember.effectiveRole` across direct, team-inherited, synthetic, and
//!   guest-redacted responses.
//! - `S8`: per-comment `canEdit` and `canDelete` on block comments (card, page, unit,
//!   trip note) and inline comments, verified against actual `PATCH`/`DELETE` handlers.
//! - `S9`: `WorkspaceMember.assignableRoles` across roles, self-demotion, and personal space.

use fvoci_model::Container;
use serde_json::{Value, json};

use crate::board_snapshot::make_guest;
use crate::common::{Client, ROOT_WS, Setup, TEST_WS};
use crate::diaries::a_diary;
use crate::own_space::own_workspace;

fn doc(text: &str) -> Value {
    json!({"type": "doc", "content": [
        {"type": "paragraph", "content": [{"type": "text", "text": text}]}
    ]})
}

async fn put_member(client: &Client, ws: &str, container_id: &str, user_id: &str, role: &str) {
    client
        .post(
            &format!("{ws}/containers/{container_id}/members"),
            &json!({"userId": user_id, "role": role}),
        )
        .await
        .check_ok();
}

async fn post_container(client: &Client, ws: &str, kind: &str, body: Value) -> Container {
    client
        .post(&format!("{ws}/{kind}"), &body)
        .await
        .created_json()
}

fn find_by_key(list: &Value, key: &str, want: &str) -> Value {
    list.as_array()
        .expect("json array")
        .iter()
        .find(|item| item[key] == json!(want))
        .cloned()
        .unwrap_or_else(|| panic!("entry {key}={want} missing"))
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

    let own_ws = own_workspace(admin).await.id;
    let diary_path = a_diary(admin, &format!("/w/{own_ws}")).await;
    let diary_id = crate::diaries::last_of(&diary_path);
    let diary_read: Value = admin
        .get(&format!("/w/{own_ws}/containers/{diary_id}"))
        .await
        .ok_json();
    assert_eq!(diary_read["permissions"]["canEdit"], json!(true));
    assert_eq!(diary_read["permissions"]["canDelete"], json!(true));
    assert!(diary_read.get("joinPermissions").is_none());

    th.teardown().await;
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

    let updated: Value = admin
        .put(
            &format!("{ROOT_WS}/containers/{}/members/{boosted_id}", board.id),
            &json!({"role": "commenter"}),
        )
        .await
        .ok_json();
    assert_eq!(updated["effectiveRole"], json!("commenter"));

    let open = post_container(
        admin,
        ROOT_WS,
        "boards",
        json!({"visibility": "open", "minimumRole": "commenter", "title": "Join Check"}),
    )
    .await;
    let joined: Value = boosted
        .post_empty(&format!("{ROOT_WS}/containers/{}/join", open.id))
        .await
        .ok_json();
    assert_eq!(joined["role"], json!("commenter"));
    assert_eq!(joined["effectiveRole"], json!("commenter"));

    th.teardown().await;
}

#[derive(Clone, Copy)]
enum CommentRights {
    None,
    EditAndDelete,
}

fn assert_comment_flags(list: &Value, id: &str, rights: CommentRights) {
    let (can_edit, can_delete) = match rights {
        CommentRights::None => (false, false),
        CommentRights::EditAndDelete => (true, true),
    };
    let item = find_by_key(list, "id", id);
    assert_eq!(item["canEdit"], json!(can_edit), "comment {id} canEdit");
    assert_eq!(
        item["canDelete"],
        json!(can_delete),
        "comment {id} canDelete"
    );
}

async fn assert_wiki_page_comment_flags(admin: &Client, commenter: &Client, commenter_id: &str) {
    let wiki = post_container(
        admin,
        TEST_WS,
        "wikis",
        json!({"visibility": "private", "title": "Comment Wiki"}),
    )
    .await;
    put_member(admin, TEST_WS, &wiki.id, commenter_id, "commenter").await;
    let page: Value = admin
        .post(
            &format!("{TEST_WS}/wikis/{}/pages", wiki.id),
            &json!({"title": "Spec"}),
        )
        .await
        .created_json();
    let page_path = format!(
        "{TEST_WS}/wikis/{}/pages/{}/comments",
        wiki.id,
        page["id"].as_str().expect("id")
    );
    let page_c: Value = commenter
        .post(&page_path, &json!({"body": doc("page note")}))
        .await
        .created_json();
    let page_list: Value = admin.get(&page_path).await.ok_json();
    assert_comment_flags(
        &page_list,
        page_c["id"].as_str().expect("id"),
        CommentRights::EditAndDelete,
    );
}

/// S8: Block comment lists on cards and wiki pages return `canEdit` and `canDelete`
/// matching the exact write/delete handlers.
#[tokio::test]
async fn card_and_page_comments_can_edit_and_can_delete_match_handlers() {
    let th = Setup::native().start().await.init_basic().await;
    let (admin, commenter) = (&th.client, &th.client2);
    let commenter_id = commenter.me().await.id;
    let editor = th.add_user("editor-user").await;
    let viewer = th.add_user("viewer-user").await;

    let board = post_container(
        admin,
        TEST_WS,
        "boards",
        json!({"visibility": "private", "title": "Comment Board"}),
    )
    .await;
    put_member(admin, TEST_WS, &board.id, &commenter_id, "commenter").await;
    put_member(admin, TEST_WS, &board.id, &editor.me().await.id, "editor").await;
    put_member(admin, TEST_WS, &board.id, &viewer.me().await.id, "viewer").await;

    let card: Value = admin
        .post(
            &format!("{TEST_WS}/boards/{}/cards", board.id),
            &json!({"title": "Card 1"}),
        )
        .await
        .created_json();
    let path = format!(
        "{TEST_WS}/boards/{}/cards/{}/comments",
        board.id,
        card["id"].as_str().expect("id")
    );
    let admin_c: Value = admin
        .post(&path, &json!({"body": doc("admin says")}))
        .await
        .created_json();
    let com_c: Value = commenter
        .post(&path, &json!({"body": doc("commenter says")}))
        .await
        .created_json();
    let (admin_c_id, com_c_id) = (
        admin_c["id"].as_str().expect("id"),
        com_c["id"].as_str().expect("id"),
    );

    let v_list: Value = viewer.get(&path).await.ok_json();
    assert_comment_flags(&v_list, admin_c_id, CommentRights::None);
    assert_comment_flags(&v_list, com_c_id, CommentRights::None);

    let c_list: Value = commenter.get(&path).await.ok_json();
    assert_comment_flags(&c_list, com_c_id, CommentRights::EditAndDelete);
    assert_comment_flags(&c_list, admin_c_id, CommentRights::None);
    commenter
        .patch(
            &format!("{path}/{admin_c_id}"),
            &json!({"body": doc("hijack"), "readAt": admin_c["updatedAt"]}),
        )
        .await
        .check_forbidden();
    commenter
        .delete(&format!("{path}/{admin_c_id}"))
        .await
        .check_forbidden();

    let e_list: Value = editor.get(&path).await.ok_json();
    assert_comment_flags(&e_list, com_c_id, CommentRights::None);

    let a_list: Value = admin.get(&path).await.ok_json();
    assert_comment_flags(&a_list, com_c_id, CommentRights::EditAndDelete);
    admin
        .patch(
            &format!("{path}/{com_c_id}"),
            &json!({"body": doc("moderated"), "readAt": com_c["updatedAt"]}),
        )
        .await
        .check_ok();

    admin
        .put(
            &format!("{TEST_WS}/containers/{}/members/{commenter_id}", board.id),
            &json!({"role": "viewer"}),
        )
        .await
        .check_ok();
    let demoted: Value = commenter.get(&path).await.ok_json();
    assert_comment_flags(&demoted, com_c_id, CommentRights::None);
    admin
        .delete(&format!("{path}/{com_c_id}"))
        .await
        .check_no_content();

    assert_wiki_page_comment_flags(admin, commenter, &commenter_id).await;
    th.teardown().await;
}

/// S8: Course unit and trip note comment lists carry caller-scoped `canEdit` and `canDelete`.
#[tokio::test]
async fn course_unit_and_trip_note_comments_carry_can_edit_and_can_delete() {
    let th = Setup::native().start().await.init_basic().await;
    let admin = &th.client;
    let commenter = &th.client2;
    let commenter_id = commenter.me().await.id;
    let by_id = |items: &Value, id: &str| -> Value {
        items
            .as_array()
            .expect("comments array")
            .iter()
            .find(|c| c["id"] == json!(id))
            .cloned()
            .unwrap_or_else(|| panic!("comment {id} missing"))
    };

    let course: Container = admin
        .post(
            &format!("{TEST_WS}/courses"),
            &json!({"visibility": "private", "title": "Comment Course"}),
        )
        .await
        .created_json();
    put_member(admin, TEST_WS, &course.id, &commenter_id, "commenter").await;
    let chapter: Value = admin
        .post(
            &format!("{TEST_WS}/courses/{}/units", course.id),
            &json!({"kind": "chapter", "title": "Ch1"}),
        )
        .await
        .created_json();
    let unit: Value = admin
        .post(
            &format!("{TEST_WS}/courses/{}/units", course.id),
            &json!({"parentId": chapter["id"], "title": "U1"}),
        )
        .await
        .created_json();
    let unit_path = format!(
        "{TEST_WS}/courses/{}/units/{}/comments",
        course.id,
        unit["id"].as_str().expect("unit id")
    );
    let unit_c: Value = admin
        .post(&unit_path, &json!({"body": doc("unit comment")}))
        .await
        .created_json();
    let unit_c_list: Value = commenter.get(&unit_path).await.ok_json();
    assert_eq!(
        by_id(&unit_c_list, unit_c["id"].as_str().expect("uc id"))["canEdit"],
        json!(false)
    );
    assert_eq!(
        by_id(&unit_c_list, unit_c["id"].as_str().expect("uc id"))["canDelete"],
        json!(false)
    );

    let trip: Container = admin
        .post(
            &format!("{TEST_WS}/trips"),
            &json!({"visibility": "private", "title": "Comment Trip"}),
        )
        .await
        .created_json();
    put_member(admin, TEST_WS, &trip.id, &commenter_id, "commenter").await;
    let note: Value = admin
        .post(
            &format!("{TEST_WS}/trips/{}/notes", trip.id),
            &json!({"sectionKind": "overview", "title": "Overview"}),
        )
        .await
        .created_json();
    let trip_c_path = format!(
        "{TEST_WS}/trips/{}/notes/{}/comments",
        trip.id,
        note["id"].as_str().expect("note id")
    );
    let trip_c: Value = commenter
        .post(&trip_c_path, &json!({"body": doc("trip comment")}))
        .await
        .created_json();
    let trip_c_id = trip_c["id"].as_str().expect("tc id");
    let trip_c_list: Value = commenter.get(&trip_c_path).await.ok_json();
    assert_eq!(by_id(&trip_c_list, trip_c_id)["canEdit"], json!(true));
    assert_eq!(by_id(&trip_c_list, trip_c_id)["canDelete"], json!(true));

    th.teardown().await;
}

/// S8: Inline comment threads and messages stamp `canEdit` (author-only) and `canDelete`
/// (author or container admin) matching `PATCH` (403 for admin on other's message) and
/// `DELETE` (204 for admin on other's message).
#[tokio::test]
async fn inline_comment_can_edit_and_can_delete_match_handlers() {
    let th = Setup::native().start().await.init_basic().await;
    let admin = &th.client;
    let commenter = &th.client2;
    let commenter_id = commenter.me().await.id;
    let viewer = th.add_user("inline-viewer").await;
    let viewer_id = viewer.me().await.id;

    let wiki: Container = admin
        .post(
            &format!("{TEST_WS}/wikis"),
            &json!({"visibility": "private", "title": "Inline Wiki"}),
        )
        .await
        .created_json();
    put_member(admin, TEST_WS, &wiki.id, &commenter_id, "commenter").await;
    put_member(admin, TEST_WS, &wiki.id, &viewer_id, "viewer").await;

    let page: Value = admin
        .post(
            &format!("{TEST_WS}/wikis/{}/pages", wiki.id),
            &json!({"title": "Spec Page"}),
        )
        .await
        .created_json();
    let page_id = page["id"].as_str().expect("page id");

    // Commenter creates M1, admin replies M2.
    let inline_base = format!("{TEST_WS}/blocks/{page_id}/inline-threads");
    let thread: Value = commenter
        .post(
            &inline_base,
            &json!({"anchorQuote": "key line", "body": "commenter inline"}),
        )
        .await
        .created_json();
    let thread_id = thread["id"].as_str().expect("thread id");
    let m1_id = thread["messages"][0]["id"].as_str().expect("m1 id");
    assert_eq!(thread["messages"][0]["canEdit"], json!(true));
    assert_eq!(thread["messages"][0]["canDelete"], json!(true));

    let m2: Value = admin
        .post(
            &format!("{inline_base}/{thread_id}/messages"),
            &json!({"body": "admin reply"}),
        )
        .await
        .created_json();
    let m2_id = m2["id"].as_str().expect("m2 id");
    assert_eq!(m2["canEdit"], json!(true));
    assert_eq!(m2["canDelete"], json!(true));

    let msg_by_id = |threads: &Value, mid: &str| -> Value {
        threads[0]["messages"]
            .as_array()
            .expect("messages")
            .iter()
            .find(|m| m["id"] == json!(mid))
            .cloned()
            .unwrap_or_else(|| panic!("message {mid} missing"))
    };

    // Admin on someone else's inline message M1: canEdit=false (author-only), canDelete=true!
    let admin_threads: Value = admin.get(&inline_base).await.ok_json();
    assert_eq!(msg_by_id(&admin_threads, m1_id)["canEdit"], json!(false));
    assert_eq!(msg_by_id(&admin_threads, m1_id)["canDelete"], json!(true));
    assert_eq!(msg_by_id(&admin_threads, m2_id)["canEdit"], json!(true));
    assert_eq!(msg_by_id(&admin_threads, m2_id)["canDelete"], json!(true));

    // Commenter: M1 true/true, M2 false/false. Viewer: false/false on both.
    let com_threads: Value = commenter.get(&inline_base).await.ok_json();
    assert_eq!(msg_by_id(&com_threads, m1_id)["canEdit"], json!(true));
    assert_eq!(msg_by_id(&com_threads, m1_id)["canDelete"], json!(true));
    assert_eq!(msg_by_id(&com_threads, m2_id)["canEdit"], json!(false));
    assert_eq!(msg_by_id(&com_threads, m2_id)["canDelete"], json!(false));

    let view_threads: Value = viewer.get(&inline_base).await.ok_json();
    assert_eq!(msg_by_id(&view_threads, m1_id)["canEdit"], json!(false));
    assert_eq!(msg_by_id(&view_threads, m1_id)["canDelete"], json!(false));

    // Verify exact handler parity for admin on M1: PATCH -> 403, DELETE -> 204!
    admin
        .patch(
            &format!("{inline_base}/{thread_id}/messages/{m1_id}"),
            &json!({"body": "admin edit denied"}),
        )
        .await
        .check_forbidden();
    admin
        .delete(&format!("{inline_base}/{thread_id}/messages/{m1_id}"))
        .await
        .check_no_content();

    th.teardown().await;
}

/// S9: `WorkspaceMember.assignableRoles` reflects `may_become` for workspace admins,
/// clears upon self-demotion, and is always empty in personal spaces.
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
            .unwrap_or_else(|| panic!("workspace member {uid} missing"))
    };

    assert_eq!(
        find(&members, &admin_id)["assignableRoles"],
        json!(["admin", "member"])
    );
    assert_eq!(
        find(&members, &member_id)["assignableRoles"],
        json!(["admin", "member", "guest"])
    );
    assert_eq!(
        find(&members, &guest_id)["assignableRoles"],
        json!(["guest"])
    );

    // Promote member -> admin: response has assignableRoles for an admin target.
    let promoted: Value = admin
        .put(
            &format!("{ROOT_WS}/members/{member_id}"),
            &json!({"role": "admin"}),
        )
        .await
        .ok_json();
    assert_eq!(promoted["role"], json!("admin"));
    assert_eq!(promoted["assignableRoles"], json!(["admin", "member"]));

    // Admin demotes self -> member: caller is no longer an admin, so assignableRoles is [].
    let demoted_self: Value = admin
        .put(
            &format!("{ROOT_WS}/members/{admin_id}"),
            &json!({"role": "member"}),
        )
        .await
        .ok_json();
    assert_eq!(demoted_self["role"], json!("member"));
    assert_eq!(demoted_self["assignableRoles"], json!([]));

    // Personal space: owner cannot manage roles, so assignableRoles is [].
    let own_ws = own_workspace(admin).await.id;
    let own_members: Value = admin.get(&format!("/w/{own_ws}/members")).await.ok_json();
    assert_eq!(find(&own_members, &admin_id)["assignableRoles"], json!([]));

    th.teardown().await;
}
