//! Integration tests for `page_appearances` RLS tenancy, gradient/icon CRUD, cover blob
//! `ref_count` & `org_storage.used_bytes` accounting across attach/replace/delete, trash
//! restore preservation, permanent trash purge, workspace purge, and account erasure.

use fvoci_model::appearance::{
    AppearanceTargetKind, CoverKind, CoverMime, CoverPreset, PutAppearanceRequest,
};
use fvoci_model::{
    BlobKey, Block, BlockType, Container, ContainerKind, ContainerKinds, ContainerVisibility,
    Sha256Digest, Workspace, new_id,
};
use fvoci_store::{
    AppearanceMutation, CommitCover, Erasing, ErasureEnd, ErasureStart, LooseState,
    SettleReservation, Store, StoreError,
};

use crate::common;

/// The storage cap of the tests' organizations.
const CAP: i64 = 10 * 1024 * 1024;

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

/// A cover image to upload in a test: its target, its content (`seed` repeated) and type.
#[derive(Clone, Copy)]
struct Cover<'a> {
    workspace_id: &'a str,
    target_kind: AppearanceTargetKind,
    target_id: &'a str,
    seed: u8,
    size: i64,
    mime: CoverMime,
}

impl<'a> Cover<'a> {
    fn of(
        workspace_id: &'a str,
        (target_kind, target_id): (AppearanceTargetKind, &'a str),
        seed: u8,
        size: i64,
        mime: CoverMime,
    ) -> Self {
        Self {
            workspace_id,
            target_kind,
            target_id,
            seed,
            size,
            mime,
        }
    }
}

/// Uploads `cover` as the blob sink does: the organization's blob of the content if it
/// has one, else the object marked as being written and committed with the cover.
/// Returns the outcome and the blob the cover names, with its path.
async fn upload_cover(store: &Store, cover: Cover<'_>) -> (AppearanceMutation, String, String) {
    let res = store
        .reserve_storage(cover.size, CAP, i64::MAX)
        .await
        .expect("reserve storage");
    let commit = CommitCover {
        workspace_id: cover.workspace_id,
        target_kind: cover.target_kind,
        target_id: cover.target_id,
        mime: cover.mime,
        sha256: Sha256Digest::from([cover.seed; 32]),
        size: cover.size,
        reservation: SettleReservation {
            id: &res.id,
            cap: CAP,
        },
    };
    let hit = store.commit_cover_blob_hit(commit).await.expect("hit");
    let outcome = if let Some(outcome) = hit {
        outcome
    } else {
        let blob_id = new_id();
        store
            .mark_writing(&BlobKey::for_id(&blob_id), i64::MAX)
            .await
            .expect("mark writing");
        store
            .commit_uploaded_cover(commit, &blob_id)
            .await
            .expect("commit uploaded cover")
    };
    let blob_id = store
        .get_appearance_cover_blob(cover.workspace_id, cover.target_kind, cover.target_id)
        .await
        .expect("cover blob")
        .expect("a blob cover")
        .blob_id;
    let path = BlobKey::for_id(&blob_id);
    (outcome, blob_id, path)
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

    let (attached_a, blob_a, path_a) = upload_cover(
        &test,
        Cover::of(
            &workspace_id,
            (AppearanceTargetKind::Container, board_id),
            0x11,
            2048,
            CoverMime::Png,
        ),
    )
    .await;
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
    let (attached_b, blob_b, path_b) = upload_cover(
        &test,
        Cover::of(
            &workspace_id,
            (AppearanceTargetKind::Container, board_id),
            0x22,
            4096,
            CoverMime::Webp,
        ),
    )
    .await;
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
    let (_, wiki_blob, wiki_path) = upload_cover(
        &test,
        Cover::of(
            &workspace_id,
            (AppearanceTargetKind::Container, &wiki.id),
            0x33,
            1500,
            CoverMime::Jpeg,
        ),
    )
    .await;
    let (_, page_blob, page_path) = upload_cover(
        &test,
        Cover::of(
            &workspace_id,
            (AppearanceTargetKind::Block, &page.id),
            0x44,
            2500,
            CoverMime::Png,
        ),
    )
    .await;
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

/// A wiki of `workspace_id` made by `user_id`, with a page, a cover on each: the wiki,
/// the page and the two covers' blobs.
async fn covered_wiki(
    test: &Store,
    workspace_id: &str,
    user_id: &str,
    seed: u8,
) -> (Container, Block, [String; 2]) {
    let mut wiki = Container {
        id: new_id(),
        workspace_id: workspace_id.to_owned(),
        visibility: ContainerVisibility::Open,
        kind: ContainerKind::Wiki,
        title: "Covered".to_owned(),
        ..Container::default()
    };
    test.insert_container_with_admin(&mut wiki, user_id)
        .await
        .expect("insert wiki");
    let mut page = Block {
        id: new_id(),
        container_id: wiki.id.clone(),
        block_type: BlockType::Page,
        title: "Covered page".to_owned(),
        ..Block::default()
    };
    common::insert_blocks(test, std::slice::from_mut(&mut page), user_id).await;
    let wiki_cover = (AppearanceTargetKind::Container, wiki.id.as_str());
    let (_, wiki_blob, _) = upload_cover(
        test,
        Cover::of(workspace_id, wiki_cover, seed, 1000, CoverMime::Png),
    )
    .await;
    let page_cover = (AppearanceTargetKind::Block, page.id.as_str());
    let (_, page_blob, _) = upload_cover(
        test,
        Cover::of(workspace_id, page_cover, seed + 1, 500, CoverMime::Jpeg),
    )
    .await;
    (wiki, page, [wiki_blob, page_blob])
}

/// A purge asked for by hand gives the covers of what it takes back with it, as a due
/// purge does: of one container from the trash, and of the whole trash emptied.
#[tokio::test]
async fn a_manual_purge_releases_the_covers_of_what_it_takes() {
    let test = common::setup().await;
    let user_id = common::user(&test, "carol").await;
    let workspace_id = common::workspace_of(&test, &[&user_id]).await;
    let (one, _, one_blobs) = covered_wiki(&test, &workspace_id, &user_id, 0x51).await;
    let (other, _, other_blobs) = covered_wiki(&test, &workspace_id, &user_id, 0x61).await;
    let (_, third_page, third_blobs) = covered_wiki(&test, &workspace_id, &user_id, 0x71).await;
    assert_eq!(used_bytes(&test).await, 4500);

    test.delete_container(&one.id, &user_id)
        .await
        .expect("trash one");
    let purged = test
        .purge_deleted_container(&workspace_id, &one.id, None, ContainerKinds::EVERY)
        .await
        .expect("purge one")
        .expect("one was in the trash");
    for blob in &one_blobs {
        assert_eq!(test.blob_ref_count(blob).await.expect("ref"), None);
        let path = BlobKey::for_id(blob);
        assert!(purged.zeroed_blob_paths.contains(&path), "{path} is kept");
    }
    assert_eq!(used_bytes(&test).await, 3000);

    // A wiki in the trash, and a page of a wiki that stays, trashed on its own.
    test.delete_container(&other.id, &user_id)
        .await
        .expect("trash the other");
    test.delete_block(&third_page.id, &user_id)
        .await
        .expect("trash the third's page");
    let emptied = test
        .empty_workspace_trash(&workspace_id, None, ContainerKinds::EVERY, None)
        .await
        .expect("empty the trash");
    let [third_wiki_blob, third_page_blob] = third_blobs;
    for blob in other_blobs.iter().chain([&third_page_blob]) {
        assert_eq!(test.blob_ref_count(blob).await.expect("ref"), None);
        let path = BlobKey::for_id(blob);
        assert!(emptied.zeroed_blob_paths.contains(&path), "{path} is kept");
    }
    let kept = test.blob_ref_count(&third_wiki_blob).await.expect("ref");
    assert_eq!(kept, Some(1), "the cover of a wiki that stays");
    assert_eq!(used_bytes(&test).await, 1000);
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
    let (_, ws_blob, ws_path) = upload_cover(
        &org_store,
        Cover::of(
            &extra_ws.id,
            (AppearanceTargetKind::Container, &extra_boards[0].id),
            0x55,
            1024,
            CoverMime::Gif,
        ),
    )
    .await;

    let main_boards = common::create_test_boards(&org_store, &ws_id, &carol, 1).await;
    let (_, _, erased_path) = upload_cover(
        &org_store,
        Cover::of(
            &ws_id,
            (AppearanceTargetKind::Container, &main_boards[0].id),
            0x66,
            3072,
            CoverMime::Avif,
        ),
    )
    .await;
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

    // Full account erasure removes Carol's sole organization and dooms its cover's blob.
    // Not printed when it fails: what an erasure begins with is the account's to know.
    assert!(matches!(
        test.begin_account_erasure(&carol, 1_000, Erasing::AtOnce)
            .await
            .expect("begin erasure"),
        ErasureStart::Begun(_)
    ));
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

#[tokio::test]
async fn a_cover_position_set_alone_is_kept() {
    // Only an appearance that reads as none at all goes without a row: a position set on
    // a page with no icon and no cover yet, or left when the icon is cleared, is kept.
    let test = common::setup().await;
    let user_id = common::user(&test, "frank").await;
    let workspace_id = common::workspace_of(&test, &[&user_id]).await;
    let boards = common::create_test_boards(&test, &workspace_id, &user_id, 1).await;
    let board_id = &boards[0].id;
    let put = |request: PutAppearanceRequest| {
        let test = &test;
        let workspace_id = &workspace_id;
        async move {
            test.put_appearance(
                workspace_id,
                AppearanceTargetKind::Container,
                board_id,
                &request,
            )
            .await
            .expect("put")
            .expect("valid")
            .appearance
        }
    };
    let placed = put(PutAppearanceRequest {
        icon: Some(Some("🧭".to_owned())),
        cover_kind: None,
        cover_preset: None,
        cover_position: Some(20),
    })
    .await;
    assert_eq!(placed.cover_position, 20);
    let cleared = put(PutAppearanceRequest {
        icon: Some(None),
        cover_kind: None,
        cover_preset: None,
        cover_position: None,
    })
    .await;
    assert_eq!((cleared.icon, cleared.cover_position), (None, 20));
    let read = test
        .get_appearance(&workspace_id, AppearanceTargetKind::Container, board_id)
        .await
        .expect("get");
    assert_eq!(read.cover_position, 20);
    let reset = put(PutAppearanceRequest {
        icon: None,
        cover_kind: None,
        cover_preset: None,
        cover_position: Some(50),
    })
    .await;
    assert_eq!(reset.cover_position, 50);

    test.teardown().await;
}

#[tokio::test]
async fn a_cover_whose_target_went_while_it_streamed_counts_nothing() {
    // The blob, the cover that names it and the reservation are one transaction: a
    // target removed while its image streamed in leaves no blob counted that no cover
    // names, and the object is still marked as being written for the sink to give up.
    let test = common::setup().await;
    let user_id = common::user(&test, "dana").await;
    let workspace_id = common::workspace_of(&test, &[&user_id]).await;
    let boards = common::create_test_boards(&test, &workspace_id, &user_id, 2).await;
    let (gone, kept) = (&boards[0].id, &boards[1].id);
    let cover = |target_id, seed| Cover {
        workspace_id: &workspace_id,
        target_kind: AppearanceTargetKind::Container,
        target_id,
        seed,
        size: 2048,
        mime: CoverMime::Png,
    };
    // The organization holds the second image already, under the kept board.
    let (_, held_blob, _) = upload_cover(&test, cover(kept, 0x78)).await;
    assert_eq!(used_bytes(&test).await, 2048);
    test.delete_container(gone, &user_id)
        .await
        .expect("trash the target");

    for (seed, written) in [(0x77, true), (0x78, false)] {
        let res = test
            .reserve_storage(2048, CAP, i64::MAX)
            .await
            .expect("reserve storage");
        let commit = CommitCover {
            workspace_id: &workspace_id,
            target_kind: AppearanceTargetKind::Container,
            target_id: gone,
            mime: CoverMime::Png,
            sha256: Sha256Digest::from([seed; 32]),
            size: 2048,
            reservation: SettleReservation {
                id: &res.id,
                cap: CAP,
            },
        };
        let blob_id = new_id();
        let path = BlobKey::for_id(&blob_id);
        let refused = if written {
            test.mark_writing(&path, i64::MAX)
                .await
                .expect("mark writing");
            test.commit_uploaded_cover(commit, &blob_id).await.err()
        } else {
            test.commit_cover_blob_hit(commit).await.err()
        };
        assert!(
            matches!(refused, Some(StoreError::NotFound(_))),
            "seed {seed:#x}: {refused:?}"
        );
        assert_eq!(
            test.blob_ref_count(&blob_id).await.expect("ref"),
            None,
            "seed {seed:#x}: no new blob is counted"
        );
        let counters = test.org_storage_counters().await.expect("counters");
        assert_eq!(
            counters.used_bytes, 2048,
            "seed {seed:#x}: no bytes are counted"
        );
        assert_eq!(
            counters.reserved_bytes, 2048,
            "seed {seed:#x}: the reservation is left for the sink to release"
        );
        test.release_storage_reservation(&res.id)
            .await
            .expect("release reservation");
        if written {
            let marked = test
                .system()
                .loose_objects()
                .await
                .expect("loose_objects")
                .into_iter()
                .any(|object| object.path == path && object.state == LooseState::Writing);
            assert!(marked, "the written object is still marked for the sink");
        }
    }
    assert_eq!(
        test.blob_ref_count(&held_blob).await.expect("ref"),
        Some(1),
        "the blob the organization held gains no reference"
    );

    test.teardown().await;
}

#[tokio::test]
async fn the_same_image_again_and_two_swapped_covers_net_out() {
    let test = common::setup().await;
    let user_id = common::user(&test, "erin").await;
    let workspace_id = common::workspace_of(&test, &[&user_id]).await;
    let boards = common::create_test_boards(&test, &workspace_id, &user_id, 2).await;
    let (first, second) = (&boards[0].id, &boards[1].id);
    let cover = |target_id, seed, size| Cover {
        workspace_id: &workspace_id,
        target_kind: AppearanceTargetKind::Container,
        target_id,
        seed,
        size,
        mime: CoverMime::Jpeg,
    };
    let (_, x, x_path) = upload_cover(&test, cover(first, 0x81, 1000)).await;
    let (_, y, _) = upload_cover(&test, cover(second, 0x82, 3000)).await;
    assert_eq!(used_bytes(&test).await, 4000);

    // The same image again: one reference, its bytes once, nothing doomed.
    let (again, again_blob, _) = upload_cover(&test, cover(first, 0x81, 1000)).await;
    assert_eq!(again_blob, x);
    assert_eq!(again.doomed_paths, Vec::<String>::new());
    assert_eq!(test.blob_ref_count(&x).await.expect("ref x"), Some(1));
    assert_eq!(used_bytes(&test).await, 4000);

    // The first board takes the second's image: that one is shared, the first's is gone.
    let (took, took_blob, _) = upload_cover(&test, cover(first, 0x82, 3000)).await;
    assert_eq!(took_blob, y);
    assert_eq!(took.doomed_paths, vec![x_path.clone()]);
    assert_eq!(test.blob_ref_count(&x).await.expect("ref x"), None);
    assert_eq!(test.blob_ref_count(&y).await.expect("ref y"), Some(2));
    assert_eq!(used_bytes(&test).await, 6000);
    assert!(doomed_paths(&test).await.contains(&x_path));

    // The second board takes a new image: the shared one keeps the first board's reference.
    let (_, z, _) = upload_cover(&test, cover(second, 0x83, 500)).await;
    assert_eq!(test.blob_ref_count(&y).await.expect("ref y"), Some(1));
    assert_eq!(test.blob_ref_count(&z).await.expect("ref z"), Some(1));
    assert_eq!(used_bytes(&test).await, 3500);
    assert_eq!(
        test.recompute_all_org_storage()
            .await
            .expect("reconcile")
            .total_abs_drift_bytes,
        0,
        "what the covers name is what is counted"
    );

    test.teardown().await;
}
