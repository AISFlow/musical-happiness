//! Store-level isolation proof for `9g` (coordinator decision 2026-12-12):
//! `DavTrashTarget::Workspace { workspace_id, also_personal_of: Some(admin) }` and
//! `DavTrashTarget::Personal(admin)` can NEVER list, restore, or purge another member's
//! personal WebDAV drive — neither in the shared organization nor in the member's own
//! personal-space organization.

use fvoci_model::{BlobKey, ContainerKinds, Sha256Digest, new_id};
use fvoci_store::Store;
use fvoci_store::dav::{CommitDavUploaded, DavRestoreOutcome, DavTrashTarget};

use crate::common;
use crate::dav::FREE;

async fn upload_dav(
    store: &Store,
    parent_id: &str,
    user_id: &str,
    name: &str,
    byte: u8,
    size: i64,
) -> (String, String) {
    let sha = Sha256Digest::from([byte; 32]);
    let expires = store.now_millis() + 60_000;
    let blob_id = new_id();
    store
        .mark_writing(&BlobKey::for_id(&blob_id), expires)
        .await
        .expect("mark writing");
    let res = store
        .reserve_storage(size, 10_000_000, expires)
        .await
        .expect("reserve storage");
    let committed = store
        .commit_dav_uploaded_blob(CommitDavUploaded {
            parent_id,
            name,
            content_type: "text/plain",
            actor_id: user_id,
            mtime: None,
            new_blob_id: &blob_id,
            sha256: sha,
            size,
            reservation_id: &res.id,
            cap: 10_000_000,
            complete_upload: None,
            guard: FREE,
        })
        .await
        .expect("commit dav upload");
    (committed.node.id, committed.node.blob_id.expect("blob id"))
}

async fn assert_admin_targets_never_reach(
    test: &common::TestStore,
    admin: &str,
    member_file_ids: &[&str],
) {
    let admin_targets = [
        (
            "workspace",
            DavTrashTarget::Workspace {
                workspace_id: &test.workspace_id,
                also_personal_of: Some(admin),
            },
        ),
        ("personal", DavTrashTarget::Personal(admin)),
    ];
    for (scope_label, target) in admin_targets {
        let listed = test
            .list_deleted_dav_nodes(target, None)
            .await
            .expect("list admin trash");
        assert!(
            !listed
                .iter()
                .any(|item| member_file_ids.contains(&item.id.as_str())),
            "admin {scope_label} target leaked member personal file"
        );
        for (idx, &file_id) in member_file_ids.iter().enumerate() {
            assert_eq!(
                test.restore_deleted_dav_node(target, file_id)
                    .await
                    .expect("restore check"),
                DavRestoreOutcome::NotFound,
                "admin {scope_label} target must not restore member personal file #{idx}"
            );
            assert!(
                test.purge_deleted_dav_node(target, file_id)
                    .await
                    .expect("purge check")
                    .is_none(),
                "admin {scope_label} target must not purge member personal file #{idx}"
            );
        }
    }
}

#[tokio::test]
async fn admin_workspace_and_personal_dav_trash_targets_never_reach_other_members_personal_drive() {
    let test = common::setup().await;
    let admin = common::user(&test, "dav_iso_admin").await;
    let member = common::user(&test, "dav_iso_member").await;

    let member_shared_root = test
        .ensure_personal_root(&member)
        .await
        .expect("member shared personal root");
    let (member_shared_file, member_shared_blob) = upload_dav(
        &test,
        &member_shared_root.id,
        &member,
        "member-shared-secret.txt",
        0x11,
        1024,
    )
    .await;
    test.delete_dav_node(&member_shared_file, &member, &FREE)
        .await
        .expect("trash member shared personal file");

    let (own_store, _own_ws) = common::in_own_space(&test, &member).await;
    let member_own_root = own_store
        .ensure_personal_root(&member)
        .await
        .expect("member own-space personal root");
    let (member_own_file, member_own_blob) = upload_dav(
        &own_store,
        &member_own_root.id,
        &member,
        "member-own-space-secret.txt",
        0x22,
        2048,
    )
    .await;
    own_store
        .delete_dav_node(&member_own_file, &member, &FREE)
        .await
        .expect("trash member own-space personal file");

    let ws_root = test
        .ensure_workspace_root(&test.workspace_id, &admin)
        .await
        .expect("ws root");
    let (ws_file, ws_blob) =
        upload_dav(&test, &ws_root.id, &admin, "workspace-file.txt", 0x33, 512).await;
    test.delete_dav_node(&ws_file, &admin, &FREE)
        .await
        .expect("trash workspace file");

    assert_admin_targets_never_reach(&test, &admin, &[&member_shared_file, &member_own_file]).await;

    let emptied = test
        .empty_workspace_trash(
            &test.workspace_id,
            None,
            ContainerKinds::EVERY,
            Some(DavTrashTarget::Workspace {
                workspace_id: &test.workspace_id,
                also_personal_of: Some(&admin),
            }),
        )
        .await
        .expect("empty workspace trash");
    assert_eq!(emptied.purged_files, 1, "only workspace-file.txt purged");
    assert_eq!(emptied.zeroed_blob_paths, vec![BlobKey::for_id(&ws_blob)]);
    assert_eq!(
        test.blob_ref_count(&member_shared_blob).await.expect("rc"),
        Some(1)
    );
    assert_eq!(
        own_store
            .blob_ref_count(&member_own_blob)
            .await
            .expect("own rc"),
        Some(1)
    );
    assert_eq!(
        test.org_storage_counters().await.expect("cnt").used_bytes,
        1024
    );
    assert!(matches!(
        test.restore_deleted_dav_node(DavTrashTarget::Personal(&member), &member_shared_file)
            .await
            .expect("member restore shared"),
        DavRestoreOutcome::Restored(_)
    ));
    assert!(matches!(
        own_store
            .restore_deleted_dav_node(DavTrashTarget::Personal(&member), &member_own_file)
            .await
            .expect("member restore own"),
        DavRestoreOutcome::Restored(_)
    ));

    test.teardown().await;
}
