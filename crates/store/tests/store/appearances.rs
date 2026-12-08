//! Integration tests for `page_appearances` RLS tenancy, gradient/icon CRUD, cover blob
//! `ref_count` & `org_storage.used_bytes` accounting across attach/replace/delete, trash
//! restore preservation, permanent trash purge, workspace purge, and account erasure.

use fvoci_model::appearance::{
    AppearanceTargetKind, CoverKind, CoverMime, CoverPreset, PutAppearanceRequest,
};
use fvoci_model::{
    BlobKey, Block, BlockType, Container, ContainerKind, ContainerVisibility, Sha256Digest,
    Workspace, new_id,
};
use fvoci_store::{Erasing, ErasureEnd, ErasureStart, Store};

use crate::common;

pub(crate) async fn seed_for_tenancy(store: &Store, workspace_id: &str, board_id: &str) {
    let outcome = store
        .put_appearance(
            workspace_id,
            AppearanceTargetKind::Container,
            board_id,
            &PutAppearanceRequest {
                icon: Some(Some("🗂️".to_owned())),
                cover_kind: Some(CoverKind::Gradient),
                cover_preset: Some(Some(CoverPreset::Ocean)),
                cover_position: Some(42),
            },
        )
        .await
        .expect("put_appearance succeeds")
        .expect("valid appearance request");
    assert_eq!(
        outcome.appearance.cover_preset,
        Some(CoverPreset::Ocean),
        "seeded appearance preset"
    );
}

async fn commit_cover_blob(store: &Store, seed: u8, size: i64) -> (String, String) {
    let blob_id = new_id();
    let path = BlobKey::for_id(&blob_id);
    let digest = Sha256Digest::from([seed; 32]);
    let res = store
        .reserve_storage(size, 10 * 1024 * 1024, i64::MAX)
        .await
        .expect("reserve storage");
    store
        .mark_writing(&path, i64::MAX)
        .await
        .expect("mark writing");
    let outcome = store
        .commit_uploaded_blob(&blob_id, digest, size, &res.id, 10 * 1024 * 1024, None)
        .await
        .expect("commit uploaded blob");
    let committed_id = outcome.blob_ref().blob_id.clone();
    let committed_path = BlobKey::for_id(&committed_id);
    (committed_id, committed_path)
}

async fn doomed_paths(store: &Store) -> Vec<String> {
    store
        .system()
        .loose_objects()
        .await
        .expect("loose_objects")
        .into_iter()
        .map(|obj| obj.path)
        .collect()
}

async fn used_bytes(store: &Store) -> i64 {
    store
        .org_storage_counters()
        .await
        .expect("org_storage_counters")
        .used_bytes
}

#[tokio::test]
async fn appearance_crud_gradient_and_blob_refcount_replacement() {
    let test = common::setup().await;
    let user_id = common::user(&test, "alice").await;
    let workspace_id = common::workspace_of(&test, &[&user_id]).await;
    let boards = common::create_test_boards(&test, &workspace_id, &user_id, 1).await;
    let board_id = &boards[0].id;

    let initial = test
        .get_appearance(&workspace_id, AppearanceTargetKind::Container, board_id)
        .await
        .expect("initial get");
    assert_eq!(initial.cover_kind, CoverKind::None);
    assert_eq!(initial.icon, None);
    assert_eq!(initial.cover_position, 50);

    let set_grad = test
        .put_appearance(
            &workspace_id,
            AppearanceTargetKind::Container,
            board_id,
            &PutAppearanceRequest {
                icon: Some(Some("📘".to_owned())),
                cover_kind: None,
                cover_preset: Some(Some(CoverPreset::Forest)),
                cover_position: Some(30),
            },
        )
        .await
        .expect("put gradient")
        .expect("valid gradient");
    assert_eq!(set_grad.appearance.icon.as_deref(), Some("📘"));
    assert_eq!(set_grad.appearance.cover_kind, CoverKind::Gradient);
    assert_eq!(set_grad.appearance.cover_preset, Some(CoverPreset::Forest));
    assert_eq!(set_grad.appearance.cover_position, 30);

    let (blob_a, path_a) = commit_cover_blob(&test, 0x11, 2048).await;
    let attached_a = test
        .attach_appearance_cover(
            &workspace_id,
            AppearanceTargetKind::Container,
            board_id,
            &blob_a,
            2048,
            CoverMime::Png,
        )
        .await
        .expect("attach blob A");
    assert_eq!(attached_a.doomed_paths, Vec::<String>::new());
    assert_eq!(attached_a.appearance.icon.as_deref(), Some("📘"));
    assert_eq!(attached_a.appearance.cover_kind, CoverKind::Blob);
    assert_eq!(attached_a.appearance.cover_mime, Some(CoverMime::Png));
    assert_eq!(attached_a.appearance.cover_position, 30);
    assert_eq!(test.blob_ref_count(&blob_a).await.expect("ref a"), Some(1));
    assert_eq!(used_bytes(&test).await, 2048);
    assert_eq!(
        test.recompute_all_org_storage()
            .await
            .expect("reconcile")
            .total_abs_drift_bytes,
        0
    );

    // Replacing cover blob A with blob B atomically decrements blob A to 0 and dooms it.
    let (blob_b, path_b) = commit_cover_blob(&test, 0x22, 4096).await;
    let attached_b = test
        .attach_appearance_cover(
            &workspace_id,
            AppearanceTargetKind::Container,
            board_id,
            &blob_b,
            4096,
            CoverMime::Webp,
        )
        .await
        .expect("attach blob B");
    assert_eq!(attached_b.doomed_paths, vec![path_a.clone()]);
    assert_eq!(test.blob_ref_count(&blob_a).await.expect("ref a"), None);
    assert_eq!(test.blob_ref_count(&blob_b).await.expect("ref b"), Some(1));
    assert_eq!(used_bytes(&test).await, 4096);
    assert!(doomed_paths(&test).await.contains(&path_a));

    // Switching from blob B to a gradient preset releases blob B and its quota bytes.
    let switched = test
        .put_appearance(
            &workspace_id,
            AppearanceTargetKind::Container,
            board_id,
            &PutAppearanceRequest {
                icon: None,
                cover_kind: Some(CoverKind::Gradient),
                cover_preset: Some(Some(CoverPreset::Sunset)),
                cover_position: Some(75),
            },
        )
        .await
        .expect("switch to gradient")
        .expect("valid switch");
    assert_eq!(switched.doomed_paths, vec![path_b.clone()]);
    assert_eq!(test.blob_ref_count(&blob_b).await.expect("ref b"), None);
    assert_eq!(used_bytes(&test).await, 0);
    assert!(doomed_paths(&test).await.contains(&path_b));

    test.teardown().await;
}

#[tokio::test]
async fn trash_restore_preserves_appearance_and_purge_releases_cover_blobs() {
    let test = common::setup().await;
    let user_id = common::user(&test, "bob").await;
    let workspace_id = common::workspace_of(&test, &[&user_id]).await;
    let mut wiki = Container {
        id: new_id(),
        workspace_id: workspace_id.clone(),
        visibility: ContainerVisibility::Open,
        kind: ContainerKind::Wiki,
        title: "Docs".to_owned(),
        ..Container::default()
    };
    test.insert_container_with_admin(&mut wiki, &user_id)
        .await
        .expect("insert wiki");
    let mut page = Block {
        id: new_id(),
        container_id: wiki.id.clone(),
        block_type: BlockType::Page,
        title: "Architecture".to_owned(),
        ..Block::default()
    };
    common::insert_blocks(&test, std::slice::from_mut(&mut page), &user_id).await;

    let (wiki_blob, wiki_path) = commit_cover_blob(&test, 0x33, 1500).await;
    let (page_blob, page_path) = commit_cover_blob(&test, 0x44, 2500).await;
    test.attach_appearance_cover(
        &workspace_id,
        AppearanceTargetKind::Container,
        &wiki.id,
        &wiki_blob,
        1500,
        CoverMime::Jpeg,
    )
    .await
    .expect("attach wiki cover");
    test.attach_appearance_cover(
        &workspace_id,
        AppearanceTargetKind::Block,
        &page.id,
        &page_blob,
        2500,
        CoverMime::Png,
    )
    .await
    .expect("attach page cover");
    assert_eq!(used_bytes(&test).await, 4000);

    // Soft-delete the wiki (and its page): before retention expires, purge leaves covers intact.
    test.delete_container(&wiki.id, &user_id)
        .await
        .expect("soft delete wiki");
    test.system()
        .purge_trash_due(0, 86_400_000)
        .await
        .expect("unexpired purge");
    assert_eq!(test.blob_ref_count(&wiki_blob).await.expect("ref"), Some(1));
    assert_eq!(test.blob_ref_count(&page_blob).await.expect("ref"), Some(1));

    // Restore the wiki: both container and page appearances survive intact.
    test.undelete_container(&wiki.id, &user_id)
        .await
        .expect("restore wiki");
    assert_eq!(
        test.get_appearance(&workspace_id, AppearanceTargetKind::Container, &wiki.id)
            .await
            .expect("get wiki appearance")
            .cover_kind,
        CoverKind::Blob
    );
    assert_eq!(
        test.get_appearance(&workspace_id, AppearanceTargetKind::Block, &page.id)
            .await
            .expect("get page appearance")
            .cover_kind,
        CoverKind::Blob
    );

    // Permanently purge first the page block, then the wiki container: both blobs hit ref_count 0.
    let future_ms = i64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_millis(),
    )
    .expect("ms")
        + 60_000;
    test.delete_block(&page.id, &user_id)
        .await
        .expect("soft delete page");
    test.system()
        .purge_trash_due(future_ms, 0)
        .await
        .expect("purge expired block");
    assert_eq!(test.blob_ref_count(&page_blob).await.expect("ref"), None);
    assert_eq!(used_bytes(&test).await, 1500);
    assert!(doomed_paths(&test).await.contains(&page_path));

    test.delete_container(&wiki.id, &user_id)
        .await
        .expect("soft delete wiki again");
    test.system()
        .purge_trash_due(future_ms, 0)
        .await
        .expect("purge expired wiki");
    assert_eq!(test.blob_ref_count(&wiki_blob).await.expect("ref"), None);
    assert_eq!(used_bytes(&test).await, 0);
    assert!(doomed_paths(&test).await.contains(&wiki_path));

    test.teardown().await;
}

#[tokio::test]
async fn workspace_purge_and_account_erasure_release_cover_blobs() {
    let test = common::setup().await;
    // Keep default org's founder separate so `carol` can be erased cleanly with her sole org.
    let _founder = common::user(&test, "founder").await;

    let (org_id, ws_id) = common::organization(&test, "Carol Studio").await;
    let org_store = test.for_org(&org_id).expect("org handle");
    let carol = common::user(&org_store, "carol").await;
    org_store
        .execute_unchecked(&format!(
            "UPDATE organization_members SET role = 'admin' WHERE user_id = '{carol}'"
        ))
        .await
        .expect("carol is org admin");
    org_store
        .execute_unchecked(&format!(
            "UPDATE workspace_members SET role = 'admin' WHERE user_id = '{carol}' AND workspace_id = '{ws_id}'"
        ))
        .await
        .expect("carol is ws admin");

    // Second workspace purged directly via `purge_workspace_due`.
    let extra_ws = Workspace {
        id: new_id(),
        title: "Scratch".to_owned(),
        ..Workspace::default()
    };
    org_store
        .create_named_workspace(&extra_ws, &carol)
        .await
        .expect("create extra ws");
    let extra_boards = common::create_test_boards(&org_store, &extra_ws.id, &carol, 1).await;
    let (ws_blob, ws_path) = commit_cover_blob(&org_store, 0x55, 1024).await;
    org_store
        .attach_appearance_cover(
            &extra_ws.id,
            AppearanceTargetKind::Container,
            &extra_boards[0].id,
            &ws_blob,
            1024,
            CoverMime::Gif,
        )
        .await
        .expect("attach extra ws cover");

    let main_boards = common::create_test_boards(&org_store, &ws_id, &carol, 1).await;
    let (erased_blob, erased_path) = commit_cover_blob(&org_store, 0x66, 3072).await;
    org_store
        .attach_appearance_cover(
            &ws_id,
            AppearanceTargetKind::Container,
            &main_boards[0].id,
            &erased_blob,
            3072,
            CoverMime::Avif,
        )
        .await
        .expect("attach main ws cover");
    assert_eq!(used_bytes(&org_store).await, 4096);

    org_store
        .trash_workspace(&extra_ws.id, &carol)
        .await
        .expect("trash extra ws");
    let future_ms = i64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_millis(),
    )
    .expect("ms")
        + 60_000;
    org_store
        .purge_workspace_due(&extra_ws.id, future_ms, 0)
        .await
        .expect("purge extra ws");
    assert_eq!(org_store.blob_ref_count(&ws_blob).await.expect("ref"), None);
    assert_eq!(used_bytes(&org_store).await, 3072);
    assert!(doomed_paths(&test).await.contains(&ws_path));

    // Full account erasure removes Carol's sole organization and dooms `erased_blob`.
    let begun = test
        .begin_account_erasure(&carol, 1_000, Erasing::AtOnce)
        .await
        .expect("begin erasure");
    assert!(matches!(begun, ErasureStart::Begun(_)), "{begun:?}");
    for org in test
        .organizations_of_account(&carol)
        .await
        .expect("orgs of carol")
    {
        test.for_org(&org)
            .expect("org scope")
            .erase_account_from_organization(&carol, Erasing::AtOnce)
            .await
            .expect("erase from org");
    }
    assert_eq!(
        test.finish_account_erasure(&carol, 2_000)
            .await
            .expect("finish erasure"),
        ErasureEnd::Erased
    );
    assert!(doomed_paths(&test).await.contains(&erased_path));

    test.teardown().await;
}
