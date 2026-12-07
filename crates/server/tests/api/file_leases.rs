//! Who has a file open in the editor: one lease of a file at a time, held by an editor
//! of its board and told to its readers, with the holder named only to whom presence
//! names them; a lease keeps nobody from writing a version. Its term is counted in the
//! server's unit tests (`app::file_leases`).

use fvoci_model::{ContainerMember, ContainerVisibility};
use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::common::{Client, PASSWORD, Setup, TEST_WORKSPACE_ID, TEST_WS};
use crate::files::{upload, uploaded_id};

fn lease_path(board_id: &str, file_id: &str) -> String {
    format!("{TEST_WS}/containers/{board_id}/files/{file_id}/lease")
}

async fn hold(client: &Client, board_id: &str, file_id: &str, lease_id: &str) -> Value {
    client
        .put(
            &lease_path(board_id, file_id),
            &json!({"leaseId": lease_id}),
        )
        .await
        .ok_json()
}

async fn refused(client: &Client, board_id: &str, file_id: &str, lease_id: &str) {
    let answer = client
        .put(
            &lease_path(board_id, file_id),
            &json!({"leaseId": lease_id}),
        )
        .await;
    assert_eq!(answer.status, StatusCode::CONFLICT, "{answer:?}");
    let problem: Value = answer.json();
    assert_eq!(
        problem["reason"], "file_being_edited",
        "a lease refused for being held says so"
    );
}

async fn told(client: &Client, board_id: &str, file_id: &str) -> (bool, String) {
    let lease: Value = client.get(&lease_path(board_id, file_id)).await.ok_json();
    (
        lease["editing"].as_bool().expect("a flag"),
        lease["editorId"].as_str().expect("a string").to_owned(),
    )
}

async fn release(client: &Client, board_id: &str, file_id: &str, lease_id: &str) {
    client
        .delete(&format!("{}/{lease_id}", lease_path(board_id, file_id)))
        .await
        .check_no_content();
}

fn lease_id(held: &Value) -> String {
    held["leaseId"].as_str().expect("a lease").to_owned()
}

/// One editor holds a file's lease at a time, the same person's other window included;
/// the others are told who; holding on keeps it, letting it go frees the file for the
/// next; and a lease keeps nobody from writing a version.
#[tokio::test]
async fn one_editor_holds_a_file_s_lease_at_a_time() {
    let ts = Setup::native().start().await.init_basic().await;
    let board = ts
        .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Private)
        .await;
    let file_id = uploaded_id(&upload(&ts.client, &board.id, "a.hwpx", b"first").await);
    let other_file = uploaded_id(&upload(&ts.client, &board.id, "b.hwpx", b"other").await);
    let (owner, editor) = (ts.client.me().await.id, ts.client2.me().await.id);
    let member = ContainerMember {
        container_id: board.id.clone(),
        user_id: editor.clone(),
        role: fvoci_model::ContainerRole::Editor,
        synthetic: false,
        inherited_role: None,
    };
    ts.client.add_member(&member).await.check_ok();

    assert_eq!(
        told(&ts.client2, &board.id, &file_id).await,
        (false, String::new())
    );
    let held = hold(&ts.client, &board.id, &file_id, "").await;
    assert_eq!(held["seconds"], 90);
    let lease = lease_id(&held);

    refused(&ts.client2, &board.id, &file_id, "").await;
    refused(&ts.client, &board.id, &file_id, "").await;
    // Naming the holder's lease is no way in for another.
    refused(&ts.client2, &board.id, &file_id, &lease).await;
    assert_eq!(
        told(&ts.client2, &board.id, &file_id).await,
        (true, owner.clone())
    );
    assert_eq!(
        told(&ts.client, &board.id, &file_id).await,
        (true, owner.clone())
    );
    // Another file of the board is another lease.
    let theirs = lease_id(&hold(&ts.client2, &board.id, &other_file, "").await);

    let again = hold(&ts.client, &board.id, &file_id, &lease).await;
    assert_eq!(lease_id(&again), lease, "held on to, it is the same lease");

    // The editor writes a version while the lease is the owner's.
    let next = uploaded_id(&upload(&ts.client2, &board.id, "next.hwpx", b"second").await);
    ts.client2
        .post(
            &format!("{TEST_WS}/containers/{}/files/{file_id}/versions", board.id),
            &json!({"baseVersion": 1, "fileId": next}),
        )
        .await
        .check_created();

    // Letting another's lease go is answered and changes nothing.
    release(&ts.client2, &board.id, &file_id, &lease).await;
    assert_eq!(told(&ts.client2, &board.id, &file_id).await, (true, owner));
    release(&ts.client, &board.id, &file_id, &lease).await;
    assert_eq!(
        told(&ts.client2, &board.id, &file_id).await,
        (false, String::new())
    );
    let taken = lease_id(&hold(&ts.client2, &board.id, &file_id, "").await);
    assert_ne!(taken, lease);
    assert_eq!(told(&ts.client, &board.id, &file_id).await, (true, editor));
    // A lease let go of is no more its holder's to hold on to.
    refused(&ts.client, &board.id, &file_id, &lease).await;
    release(&ts.client2, &board.id, &file_id, &theirs).await;
    ts.teardown().await;
}

/// Readers of the board are told whether somebody edits a file and hold no lease; who
/// is not on the board, and who reads it by its link, are told nothing; a file the
/// board does not have is 404.
#[tokio::test]
async fn the_lease_is_held_by_editors_and_told_to_readers() {
    let ts = Setup::local_mode().start().await.init_basic().await;
    let board = ts
        .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Private)
        .await;
    let file_id = uploaded_id(&upload(&ts.client, &board.id, "a.hwpx", b"first").await);
    let path = lease_path(&board.id, &file_id);
    let lease = lease_id(&hold(&ts.client, &board.id, &file_id, "").await);

    // Not on the board.
    let answer = ts.client2.get(&path).await;
    assert!(
        matches!(answer.status, StatusCode::FORBIDDEN | StatusCode::NOT_FOUND),
        "{}",
        answer.status
    );
    assert_ne!(
        ts.client2.put(&path, &json!({"leaseId": ""})).await.status,
        StatusCode::OK
    );

    let viewer = ContainerMember {
        container_id: board.id.clone(),
        user_id: ts.client2.me().await.id,
        role: fvoci_model::ContainerRole::Viewer,
        synthetic: false,
        inherited_role: None,
    };
    ts.client.add_member(&viewer).await.check_ok();
    assert!(told(&ts.client2, &board.id, &file_id).await.0);
    ts.client2
        .put(&path, &json!({"leaseId": ""}))
        .await
        .check_forbidden();
    ts.client2
        .delete(&format!("{path}/{lease}"))
        .await
        .check_forbidden();

    // By the link: nothing of the lease.
    let token = ts.share(&board.id).await;
    let anonymous = ts.anonymous();
    anonymous
        .get(&format!(
            "/shared/{}/files/{file_id}/lease?readToken={token}",
            board.id
        ))
        .await
        .check_not_found();
    anonymous
        .get(&format!("{path}?readToken={token}"))
        .await
        .check_unauthorized();

    // A file of no such name, and one of another board.
    let elsewhere = ts
        .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Private)
        .await;
    let theirs = uploaded_id(&upload(&ts.client, &elsewhere.id, "b.hwpx", b"b").await);
    for (board_id, file) in [(&board.id, "none.hwpx"), (&board.id, theirs.as_str())] {
        ts.client
            .get(&lease_path(board_id, file))
            .await
            .check_not_found();
        ts.client
            .put(&lease_path(board_id, file), &json!({"leaseId": ""}))
            .await
            .check_not_found();
    }
    assert!(told(&ts.client, &board.id, &file_id).await.0, "still held");
    ts.teardown().await;
}

/// The holder is named as presence names people: a guest of the workspace sees who
/// shares a board role with them, a role through a team included, and so is told who
/// edits a file of a board they read. (Whoever holds a lease edits the board, and so
/// shares it with every reader of it that is no anonymous one: the empty `editorId` of
/// a holder the reader does not see stays the server's guard, not a case a test can
/// make.)
#[tokio::test]
async fn a_guest_on_the_board_is_told_who_edits_as_presence_names_them() {
    use crate::rooms::give_in;
    use crate::rooms_changes::workspace_admin;

    let ts = Setup::native().start().await.init_basic().await;
    workspace_admin(&ts).await;
    let board = ts
        .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Private)
        .await;
    let file_id = uploaded_id(&upload(&ts.client, &board.id, "a.hwpx", b"first").await);
    // The holder edits through a team: no role of their own on the board.
    let team: Value = ts
        .client
        .post(
            &format!("/w/{TEST_WORKSPACE_ID}/teams"),
            &json!({ "name": "Writers" }),
        )
        .await
        .ok_json();
    let team_id = team["id"].as_str().expect("a team has an id");
    let holder = ts.client2.me().await.id;
    ts.client
        .put(
            &format!("/w/{TEST_WORKSPACE_ID}/teams/{team_id}/members/{holder}"),
            &json!({}),
        )
        .await
        .check_no_content();
    ts.client
        .put(
            &format!(
                "/w/{TEST_WORKSPACE_ID}/containers/{}/teams/{team_id}",
                board.id
            ),
            &json!({ "role": "editor" }),
        )
        .await
        .check_no_content();
    let guest = ts
        .register_and_login("lease.guest", "lease.guest@sample.com", PASSWORD)
        .await;
    let guest_id = guest.me().await.id;
    give_in(&ts, TEST_WORKSPACE_ID, &board.id, &guest_id, "viewer").await;
    ts.client
        .put(
            &format!("{TEST_WS}/members/{guest_id}"),
            &json!({"role": "guest"}),
        )
        .await
        .check_ok();

    let lease = lease_id(&hold(&ts.client2, &board.id, &file_id, "").await);
    let seen = ts
        .app
        .users_in_workspace(
            &guest_id,
            TEST_WORKSPACE_ID,
            fvoci_model::WorkspaceRole::Guest,
            std::slice::from_ref(&holder),
        )
        .await
        .expect("the users are read");
    assert_eq!(seen.len(), 1, "presence names the holder to the guest");
    assert_eq!(
        told(&guest, &board.id, &file_id).await,
        (true, holder.clone())
    );
    // Whoever works in the workspace is told who.
    assert_eq!(told(&ts.client, &board.id, &file_id).await, (true, holder));
    release(&ts.client2, &board.id, &file_id, &lease).await;
    ts.teardown().await;
}

async fn assert_hwp_edit_refused(client: &Client, board_id: &str, file_id: &str, ext: &str) {
    use crate::plans::check_plan_limit;

    let refused_lease = client
        .put(&lease_path(board_id, file_id), &json!({"leaseId": ""}))
        .await;
    check_plan_limit(&refused_lease, "can_edit_hwp_studio");

    let next = uploaded_id(&upload(client, board_id, &format!("v2.{ext}"), b"v2").await);
    let refused_save = client
        .post(
            &format!("{TEST_WS}/containers/{board_id}/files/{file_id}/versions"),
            &json!({"baseVersion": 1, "fileId": next}),
        )
        .await;
    check_plan_limit(&refused_save, "can_edit_hwp_studio");

    let refused_restore = client
        .post(
            &format!("{TEST_WS}/containers/{board_id}/files/{file_id}/versions/1/restore"),
            &json!({"baseVersion": 1}),
        )
        .await;
    check_plan_limit(&refused_restore, "can_edit_hwp_studio");
}

/// Under `entitlements = on`, HWP/HWPX studio editing and version writes require
/// `can_edit_hwp_studio` (seeded false on FREE/EDU, true on TEAM/ENTERPRISE, overridable by
/// operator), while read/download and non-HWP files remain unrestricted.
#[tokio::test]
async fn hwp_studio_editing_is_gated_by_can_edit_hwp_studio_entitlement() {
    use crate::oidc::org_of;
    use crate::plans::{check_plan_limit, grant, on, operator};

    let ts = Setup::native()
        .configure(on)
        .start()
        .await
        .init_basic()
        .await;
    let org_id = org_of(&ts).await;
    let board = ts
        .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Private)
        .await;
    let hwpx = uploaded_id(&upload(&ts.client, &board.id, "회의록.hwpx", b"v1").await);
    let hwp = uploaded_id(&upload(&ts.client, &board.id, "안건.hwp", b"v1").await);
    let txt = uploaded_id(&upload(&ts.client, &board.id, "notes.txt", b"v1").await);

    // FREE tier: GET /lease reports canEditHwpStudio: false, read/download works, edits are 403.
    let lease_info: Value = ts.client.get(&lease_path(&board.id, &hwpx)).await.ok_json();
    assert_eq!(lease_info["canEditHwpStudio"], false);
    assert_eq!(lease_info["editing"], false);
    ts.client
        .get(&format!("{TEST_WS}/containers/{}/files/{hwpx}", board.id))
        .await
        .check_ok();
    assert_hwp_edit_refused(&ts.client, &board.id, &hwpx, "hwpx").await;
    assert_hwp_edit_refused(&ts.client, &board.id, &hwp, "hwp").await;

    // Non-HWP files remain editable on FREE.
    let txt_next = uploaded_id(&upload(&ts.client, &board.id, "next.txt", b"v2").await);
    ts.client
        .post(
            &format!("{TEST_WS}/containers/{}/files/{txt}/versions", board.id),
            &json!({"baseVersion": 1, "fileId": txt_next}),
        )
        .await
        .check_created();

    // Operator grants can_edit_hwp_studio override on FREE -> allowed immediately.
    let op = operator(&ts, &ts.client).await;
    let pilot = json!({"overrides": {"canEditHwpStudio": true}, "reason": "Enable HWP pilot"});
    grant(&op, &org_id, &pilot).await.check_ok();
    let lease_after: Value = op.get(&lease_path(&board.id, &hwpx)).await.ok_json();
    assert_eq!(lease_after["canEditHwpStudio"], true);
    let held_id = lease_id(&hold(&op, &board.id, &hwpx, "").await);
    let next_hwpx = uploaded_id(&upload(&op, &board.id, "v2.hwpx", b"v2").await);
    op.post(
        &format!("{TEST_WS}/containers/{}/files/{hwpx}/versions", board.id),
        &json!({"baseVersion": 1, "fileId": next_hwpx}),
    )
    .await
    .check_created();
    release(&op, &board.id, &hwpx, &held_id).await;

    // EDU tier stays read-only (`can_edit_hwp_studio = false`); TEAM grants true.
    let to_edu = json!({"tier": "edu", "overrides": {}, "reason": "Move to EDU"});
    grant(&op, &org_id, &to_edu).await.check_ok();
    let edu_lease: Value = op.get(&lease_path(&board.id, &hwpx)).await.ok_json();
    assert_eq!(edu_lease["canEditHwpStudio"], false);
    check_plan_limit(
        &op.put(&lease_path(&board.id, &hwpx), &json!({"leaseId": ""}))
            .await,
        "can_edit_hwp_studio",
    );

    let to_team = json!({"tier": "team", "overrides": {}, "reason": "Upgrade to TEAM"});
    grant(&op, &org_id, &to_team).await.check_ok();
    let team_lease: Value = op.get(&lease_path(&board.id, &hwpx)).await.ok_json();
    assert_eq!(team_lease["canEditHwpStudio"], true);
    let team_held = lease_id(&hold(&op, &board.id, &hwp, "").await);
    release(&op, &board.id, &hwp, &team_held).await;
    ts.teardown().await;
}

/// With `entitlements = off`, FREE orgs have unrestricted HWP/HWPX studio editing.
#[tokio::test]
async fn hwp_studio_editing_is_unrestricted_when_entitlements_are_off() {
    let ts = Setup::native().start().await.init_basic().await;
    let board = ts
        .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Private)
        .await;
    let hwpx = uploaded_id(&upload(&ts.client, &board.id, "자유.hwpx", b"v1").await);
    let lease: Value = ts.client.get(&lease_path(&board.id, &hwpx)).await.ok_json();
    assert_eq!(lease["canEditHwpStudio"], true);
    let held_id = lease_id(&hold(&ts.client, &board.id, &hwpx, "").await);
    release(&ts.client, &board.id, &hwpx, &held_id).await;
    ts.teardown().await;
}

/// Under `entitlements = on`, HWPX disguised as `.docx` and HWP disguised as `.bin` are
/// rejected by content sniffing with `403 plan_limit` on `FREE` across lease hold, version
/// save (both head and replacement upload), and version restore (both head and restored
/// version), while genuine `.docx` files stay editable.
#[tokio::test]
async fn renamed_hwp_and_hwpx_files_are_gated_by_content_bytes_on_free() {
    use fvoci_server::file_text::fixtures::{
        build_simple_docx, build_simple_hwp, build_simple_hwpx,
    };

    use crate::oidc::org_of;
    use crate::plans::{check_plan_limit, grant, on, operator};

    let ts = Setup::native()
        .configure(on)
        .start()
        .await
        .init_basic()
        .await;
    let org_id = org_of(&ts).await;
    let board = ts
        .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Private)
        .await;

    let zip_hwpx = build_simple_hwpx(&["회의록 본문"]);
    let ole_hwp = build_simple_hwp(&["안건 내용"]);
    let docx_v1 = build_simple_docx(&["Real Word v1"]);
    let docx_v2 = build_simple_docx(&["Real Word v2"]);

    let fake_docx = uploaded_id(&upload(&ts.client, &board.id, "disguised.docx", &zip_hwpx).await);
    let fake_bin = uploaded_id(&upload(&ts.client, &board.id, "legacy.bin", &ole_hwp).await);
    let real_docx = uploaded_id(&upload(&ts.client, &board.id, "real.docx", &docx_v1).await);

    // 1. Disguised .docx (HWPX bytes) and .bin (HWP bytes) are refused on FREE.
    assert_hwp_edit_refused(&ts.client, &board.id, &fake_docx, "docx").await;
    assert_hwp_edit_refused(&ts.client, &board.id, &fake_bin, "bin").await;

    // 2. Real .docx stays editable on FREE: lease hold, version save, and restore all succeed.
    let held = lease_id(&hold(&ts.client, &board.id, &real_docx, "").await);
    release(&ts.client, &board.id, &real_docx, &held).await;

    let real_next = uploaded_id(&upload(&ts.client, &board.id, "next.docx", &docx_v2).await);
    ts.client
        .post(
            &format!(
                "{TEST_WS}/containers/{}/files/{real_docx}/versions",
                board.id
            ),
            &json!({"baseVersion": 1, "fileId": real_next}),
        )
        .await
        .check_created();

    ts.client
        .post(
            &format!(
                "{TEST_WS}/containers/{}/files/{real_docx}/versions/1/restore",
                board.id
            ),
            &json!({"baseVersion": 2}),
        )
        .await
        .check_ok();

    // 3. Replacement upload check: saving HWPX bytes onto a real .docx head is refused on FREE.
    let smuggled = uploaded_id(&upload(&ts.client, &board.id, "smuggled.docx", &zip_hwpx).await);
    let refused_replacement = ts
        .client
        .post(
            &format!(
                "{TEST_WS}/containers/{}/files/{real_docx}/versions",
                board.id
            ),
            &json!({"baseVersion": 3, "fileId": smuggled}),
        )
        .await;
    check_plan_limit(&refused_replacement, "can_edit_hwp_studio");

    // 4. Restored version check: upgrade to TEAM, overwrite disguised.docx (v1 HWPX) with
    // real DOCX (v2), downgrade back to FREE -> restoring v1 HWPX must still be refused!
    let op = operator(&ts, &ts.client).await;
    let to_team = json!({"tier": "team", "overrides": {}, "reason": "Allow version setup"});
    grant(&op, &org_id, &to_team).await.check_ok();
    let clean_v2 = uploaded_id(&upload(&op, &board.id, "clean.docx", &docx_v2).await);
    op.post(
        &format!(
            "{TEST_WS}/containers/{}/files/{fake_docx}/versions",
            board.id
        ),
        &json!({"baseVersion": 1, "fileId": clean_v2}),
    )
    .await
    .check_created();

    let to_free = json!({"tier": "free", "overrides": {}, "reason": "Downgrade to FREE"});
    grant(&op, &org_id, &to_free).await.check_ok();
    let refused_old_hwp = op
        .post(
            &format!(
                "{TEST_WS}/containers/{}/files/{fake_docx}/versions/1/restore",
                board.id
            ),
            &json!({"baseVersion": 2}),
        )
        .await;
    check_plan_limit(&refused_old_hwp, "can_edit_hwp_studio");

    ts.teardown().await;
}
