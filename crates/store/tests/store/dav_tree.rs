//! WebDAV trees in the store: copied, moved and deleted whole, and every write and lock
//! checked again, with its tree held, against the locks and the state its request found
//! (`DavWriteGuard`).

use fvoci_model::dav::{DavGuardReach, DavGuardTarget, DavRefusal, DavWriteGuard};
use fvoci_model::{BlobKey, Sha256Digest};
use fvoci_store::dav::props::DavLivePropPatch;
use fvoci_store::dav::{
    CopyDavParams, CopyMoveOutcome, DavLockOutcome, DavLockPlace, DavPropOp, NewDavLock,
    PutEmptyDav,
};
use fvoci_store::{Store, StoreError};

use crate::common;
use crate::dav::{FREE, mkcol, moving, upload, used_bytes};

/// When the locks of these tests are taken and checked (ms since the Unix epoch).
const NOW: i64 = 1_000;

async fn found(store: &Store, root_id: &str, path: &[&str]) -> Option<String> {
    let lookup = store
        .resolve_dav_path(root_id, path)
        .await
        .expect("resolve");
    lookup.target.map(|node| node.id)
}

/// An exclusive lock of `owner` at `place`, for an hour from [`NOW`].
fn lock_at<'a>(
    place: DavLockPlace<'a>,
    owner: &'a str,
    depth: &'a str,
    guard: DavWriteGuard<'a>,
) -> NewDavLock<'a> {
    NewDavLock {
        place,
        owner_user_id: owner,
        scope: "exclusive",
        depth,
        owner_xml: None,
        timeout_secs: 3600,
        now: NOW,
        guard,
    }
}

/// The token of the lock `params` takes.
async fn locked(store: &Store, params: NewDavLock<'_>) -> String {
    match store.create_dav_lock(params).await.expect("lock") {
        DavLockOutcome::Acquired { created, .. } => created.token,
        other => panic!("not acquired: {other:?}"),
    }
}

/// The write, in the tree of `root_id`, of the member `name` of `parent_id`, the node
/// `node_id` the request found there and acts on, as far as `reach`.
fn place<'a>(
    root_id: &'a str,
    parent_id: &'a str,
    name: &'a str,
    node_id: Option<&'a str>,
    reach: DavGuardReach,
) -> DavGuardTarget<'a> {
    DavGuardTarget {
        root_id,
        node_id,
        parent_id: Some(parent_id),
        name,
        membership: node_id.is_none(),
        reach,
        seen_etag: None,
    }
}

/// The guard of `user_id`, who submitted `tokens`, writing `targets`.
fn guard<'a>(
    user_id: &'a str,
    tokens: &'a [String],
    targets: &'a [DavGuardTarget<'a>],
) -> DavWriteGuard<'a> {
    DavWriteGuard {
        user_id,
        tokens,
        targets,
        now: NOW,
    }
}

/// An empty resource `name` in `parent_id`, written by `actor_id` under `guard`.
fn empty<'a>(
    parent_id: &'a str,
    name: &'a str,
    actor_id: &'a str,
    guard: DavWriteGuard<'a>,
) -> PutEmptyDav<'a> {
    PutEmptyDav {
        parent_id,
        name,
        content_type: "text/plain",
        actor_id,
        mtime: None,
        reservation: None,
        complete_upload: None,
        guard,
    }
}

/// The empty resource `name` that `actor_id` makes in `parent_id`, unguarded: its id.
async fn made(store: &Store, parent_id: &str, name: &str, actor_id: &str) -> String {
    let at = empty(parent_id, name, actor_id, FREE);
    store.put_dav_empty_resource(at).await.expect("put").node.id
}

/// Asserts the store refused `result` as a place found where it is no more.
fn gone<T: std::fmt::Debug>(result: Result<T, StoreError>) {
    match result {
        Err(StoreError::NotFound(_)) => {}
        other => panic!("not refused as gone: {other:?}"),
    }
}

/// Why the store refused `result`.
fn refusal<T: std::fmt::Debug>(result: Result<T, StoreError>) -> DavRefusal {
    match result {
        Err(StoreError::DavRefused(refusal)) => refusal,
        other => panic!("not refused: {other:?}"),
    }
}

/// A lock taken between a request's checks and its write stops the write, unless the
/// request submitted its token, and a token counts only for the account that took it.
#[tokio::test]
async fn a_lock_taken_after_the_checks_stops_the_write_of_another_account() {
    let test = common::setup().await;
    let alice = common::user(&test, "guard_alice").await;
    let bob = common::user(&test, "guard_bob").await;
    let root = test.ensure_personal_root(&alice).await.expect("root");
    let file = test
        .put_dav_empty_resource(empty(&root.id, "f.txt", &alice, FREE))
        .await
        .expect("put")
        .node;
    let token = locked(
        &test,
        lock_at(DavLockPlace::Node(&file.id), &bob, "0", FREE),
    )
    .await;
    let tokens = [token];
    let at_file = [place(
        &root.id,
        &root.id,
        "f.txt",
        Some(&file.id),
        DavGuardReach::Place,
    )];

    let theirs = guard(&alice, &tokens, &at_file);
    let put = test.put_dav_empty_resource(empty(&root.id, "f.txt", &alice, theirs));
    let locked_file = DavRefusal::Locked {
        node_id: file.id.clone(),
    };
    assert_eq!(
        refusal(put.await),
        locked_file,
        "bob's token is not alice's"
    );
    let none = guard(&alice, &[], &at_file);
    let patch = test.proppatch_dav_node(&file.id, &[], DavLivePropPatch::default(), &none);
    assert_eq!(refusal(patch.await), locked_file);
    let own = guard(&bob, &tokens, &at_file);
    let put = test.put_dav_empty_resource(empty(&root.id, "f.txt", &bob, own));
    put.await.expect("the lock's own account writes");

    // A lock below a collection holds the whole of it against a DELETE or a MOVE.
    let dir = mkcol(&test, &root.id, &alice, "dir").await;
    let inner = test
        .put_dav_empty_resource(empty(&dir, "g.txt", &alice, FREE))
        .await
        .expect("put inner")
        .node;
    locked(
        &test,
        lock_at(DavLockPlace::Node(&inner.id), &bob, "0", FREE),
    )
    .await;
    let at_dir = [place(
        &root.id,
        &root.id,
        "dir",
        Some(&dir),
        DavGuardReach::Subtree,
    )];
    let locked_inner = DavRefusal::Locked { node_id: inner.id };
    let delete = test
        .delete_dav_node(&dir, &alice, &guard(&alice, &[], &at_dir))
        .await;
    assert_eq!(refusal(delete), locked_inner);
    let mut away = moving(&dir, &root.id, "moved");
    away.guard = guard(&alice, &[], &at_dir);
    assert_eq!(refusal(test.move_dav_subtree(away).await), locked_inner);
    assert!(found(&test, &root.id, &["dir", "g.txt"]).await.is_some());
    test.teardown().await;
}

/// A write goes on only where its request found its place: in the tree the request was
/// let write, at the node it acts on. Each is refused, and nothing is touched, after a
/// parent moved into another tree, a node renamed away for a newcomer, a source moved out.
#[tokio::test]
async fn a_write_is_refused_where_its_place_is_no_more() {
    let test = common::setup().await;
    let alice = common::user(&test, "place_alice").await;
    let bob = common::user(&test, "place_bob").await;
    let root = test.ensure_personal_root(&alice).await.expect("root");
    let other = test.ensure_personal_root(&bob).await.expect("bob's root");

    let dir = mkcol(&test, &root.id, &alice, "dir").await;
    let at_new = [place(&root.id, &dir, "new.txt", None, DavGuardReach::Place)];
    let out = moving(&dir, &other.id, "dir");
    test.move_dav_subtree(out).await.expect("moved out");
    let put = empty(&dir, "new.txt", &alice, guard(&alice, &[], &at_new));
    gone(test.put_dav_empty_resource(put).await);
    assert!(found(&test, &other.id, &["dir", "new.txt"]).await.is_none());

    let file = made(&test, &root.id, "a.txt", &alice).await;
    let reach = DavGuardReach::Subtree;
    let at_file = [place(&root.id, &root.id, "a.txt", Some(&file), reach)];
    let away = moving(&file, &root.id, "b.txt");
    test.move_dav_subtree(away).await.expect("renamed");
    let newcomer = made(&test, &root.id, "a.txt", &alice).await;
    let stale = guard(&alice, &[], &at_file);
    gone(test.delete_dav_node(&file, &alice, &stale).await);
    let patch = test.proppatch_dav_node(&file, &[], DavLivePropPatch::default(), &stale);
    gone(patch.await);
    let lock = lock_at(DavLockPlace::Node(&file), &alice, "0", stale);
    gone(test.create_dav_lock(lock).await);
    assert_eq!(found(&test, &root.id, &["a.txt"]).await, Some(newcomer));
    assert_eq!(found(&test, &root.id, &["b.txt"]).await, Some(file));

    let source = made(&test, &root.id, "c.txt", &alice).await;
    let at_copy = [
        place(
            &root.id,
            &root.id,
            "c.txt",
            Some(&source),
            DavGuardReach::Presence,
        ),
        place(&root.id, &root.id, "copy.txt", None, DavGuardReach::Place),
    ];
    let out = moving(&source, &other.id, "c.txt");
    test.move_dav_subtree(out).await.expect("moved out");
    let copy = test.copy_dav_subtree(CopyDavParams {
        source_id: &source,
        dest_parent_id: &root.id,
        dest_name: "copy.txt",
        actor_id: &alice,
        depth_zero: false,
        overwrite: false,
        storage_cap: 1_000_000,
        guard: guard(&alice, &[], &at_copy),
    });
    gone(copy.await);
    assert!(found(&test, &root.id, &["copy.txt"]).await.is_none());
    test.teardown().await;
}

/// A conditional write goes on only while the place is as its conditions found it.
#[tokio::test]
async fn a_write_whose_conditions_no_longer_hold_is_refused() {
    let test = common::setup().await;
    let alice = common::user(&test, "etag_alice").await;
    let root = test.ensure_personal_root(&alice).await.expect("root");
    let file = test
        .put_dav_empty_resource(empty(&root.id, "f.txt", &alice, FREE))
        .await
        .expect("put")
        .node;
    let mut seen = place(
        &root.id,
        &root.id,
        "f.txt",
        Some(&file.id),
        DavGuardReach::Place,
    );
    for (etag, refused) in [
        (Some("\"gone\""), true),
        (None, true),
        (Some(&*file.etag), false),
    ] {
        seen.seen_etag = Some(etag);
        let targets = [seen];
        let put = test.put_dav_empty_resource(empty(
            &root.id,
            "f.txt",
            &alice,
            guard(&alice, &[], &targets),
        ));
        match put.await {
            Err(StoreError::DavRefused(DavRefusal::PreconditionFailed)) => {
                assert!(refused, "{etag:?}");
            }
            other => assert!(!refused && other.is_ok(), "{etag:?}: {other:?}"),
        }
    }
    test.teardown().await;
}

/// A `LOCK` of an unmapped URL makes its empty resource and records the lock in one
/// transaction: two at once leave one resource and one lock, a resource made there since
/// the request looked is locked as it is, and a lock of the parent stops it whole.
#[tokio::test]
async fn an_unmapped_url_is_locked_whole_or_not_at_all() {
    let test = common::setup().await;
    let alice = common::user(&test, "unmapped_alice").await;
    let bob = common::user(&test, "unmapped_bob").await;
    let root = test.ensure_personal_root(&alice).await.expect("root");
    let new = DavLockPlace::Unmapped {
        parent_id: &root.id,
        name: "new.txt",
    };
    let at_new = [place(
        &root.id,
        &root.id,
        "new.txt",
        None,
        DavGuardReach::Place,
    )];
    let (one, two) = tokio::join!(
        test.create_dav_lock(lock_at(new, &alice, "0", guard(&alice, &[], &at_new))),
        test.create_dav_lock(lock_at(new, &bob, "0", guard(&bob, &[], &at_new)))
    );
    let outcomes = [one.expect("alice"), two.expect("bob")];
    let made = outcomes
        .iter()
        .filter(|o| matches!(o, DavLockOutcome::Acquired { made: true, .. }));
    assert_eq!(made.count(), 1, "{outcomes:?}");
    let refused = outcomes
        .iter()
        .filter(|o| matches!(o, DavLockOutcome::Conflict { .. }));
    assert_eq!(refused.count(), 1, "{outcomes:?}");

    let content = (Sha256Digest::from([0x66; 32]), 100);
    let (full, blob_id) = upload(&test, &root.id, &alice, "full.pdf", content).await;
    let full_place = DavLockPlace::Unmapped {
        parent_id: &root.id,
        name: "full.pdf",
    };
    let at_full = [place(
        &root.id,
        &root.id,
        "full.pdf",
        None,
        DavGuardReach::Place,
    )];
    match test
        .create_dav_lock(lock_at(full_place, &bob, "0", guard(&bob, &[], &at_full)))
        .await
        .expect("lock")
    {
        DavLockOutcome::Acquired { node, made, .. } => {
            assert!(!made, "it was there");
            assert_eq!(
                (node.id, node.blob_id),
                (full, Some(blob_id)),
                "not emptied"
            );
        }
        other => panic!("not acquired: {other:?}"),
    }

    let dir = mkcol(&test, &root.id, &alice, "box").await;
    locked(&test, lock_at(DavLockPlace::Node(&dir), &bob, "0", FREE)).await;
    let inside = DavLockPlace::Unmapped {
        parent_id: &dir,
        name: "in.txt",
    };
    let at_inside = [place(&root.id, &dir, "in.txt", None, DavGuardReach::Place)];
    let lock = test.create_dav_lock(lock_at(inside, &alice, "0", guard(&alice, &[], &at_inside)));
    assert_eq!(
        refusal(lock.await),
        DavRefusal::Locked {
            node_id: dir.clone()
        }
    );
    assert!(
        found(&test, &root.id, &["box", "in.txt"]).await.is_none(),
        "nothing made"
    );
    test.teardown().await;
}

/// Two `MOVE`s that cross (each folder into the other) take the tree one after the
/// other: one is done, the other finds the cycle, and both folders stay in the tree.
#[tokio::test]
async fn crossing_moves_never_make_a_cycle() {
    let test = common::setup().await;
    let user = common::user(&test, "crossing").await;
    let root = test.ensure_personal_root(&user).await.expect("root");
    for round in 0..4 {
        let (a_name, b_name) = (format!("a{round}"), format!("b{round}"));
        let a = mkcol(&test, &root.id, &user, &a_name).await;
        let b = mkcol(&test, &root.id, &user, &b_name).await;
        let a_into_b = moving(&a, &b, &a_name);
        let b_into_a = moving(&b, &a, &b_name);
        let (one, two) = tokio::join!(
            test.move_dav_subtree(a_into_b),
            test.move_dav_subtree(b_into_a)
        );
        let outcomes = [one.expect("first"), two.expect("second")];
        let done = outcomes
            .iter()
            .filter(|o| matches!(o, CopyMoveOutcome::Done { .. }));
        assert_eq!(done.count(), 1, "{outcomes:?}");
        let ab = found(&test, &root.id, &[&a_name, &b_name]).await;
        let ba = found(&test, &root.id, &[&b_name, &a_name]).await;
        assert!(
            ab.is_some() != ba.is_some(),
            "one holds the other: {ab:?} {ba:?}"
        );
    }
    test.teardown().await;
}

/// A tree is copied whole (or its collection alone at `Depth: 0`), moved and deleted
/// whole, each blob gaining and losing the references of its nodes.
#[tokio::test]
async fn a_tree_is_copied_moved_and_deleted_whole() {
    let test = common::setup().await;
    let user = common::user(&test, "tree_owner").await;
    let root = test.ensure_personal_root(&user).await.expect("root");
    let dir = mkcol(&test, &root.id, &user, "dir").await;
    let sub = mkcol(&test, &dir, &user, "sub").await;
    let content = (Sha256Digest::from([0x55; 32]), 1000);
    let (_, blob_id) = upload(&test, &sub, &user, "f1.pdf", content).await;
    upload(&test, &dir, &user, "f2.pdf", content).await;
    let tag = r#"<p0:tag xmlns:p0="urn:t">x</p0:tag>"#;
    let set = DavPropOp::Set {
        namespace: "urn:t",
        local_name: "tag",
        value_xml: tag,
    };
    test.proppatch_dav_node(&sub, &[set], DavLivePropPatch::default(), &FREE)
        .await
        .expect("prop");
    for (name, depth_zero) in [("dir2", false), ("dir3", true)] {
        let copied = test
            .copy_dav_subtree(CopyDavParams {
                source_id: &dir,
                dest_parent_id: &root.id,
                dest_name: name,
                actor_id: &user,
                depth_zero,
                overwrite: false,
                storage_cap: 1_000_000,
                guard: FREE,
            })
            .await
            .expect("copy");
        assert!(matches!(
            copied,
            CopyMoveOutcome::Done { created: true, .. }
        ));
    }
    assert_eq!(test.blob_ref_count(&blob_id).await.expect("rc"), Some(4));
    assert_eq!(used_bytes(&test).await, 4000);
    assert!(found(&test, &root.id, &["dir2", "f2.pdf"]).await.is_some());
    let copied_sub = found(&test, &root.id, &["dir2", "sub"])
        .await
        .expect("sub copied");
    let props = test
        .list_dav_props_for_nodes(&[&copied_sub])
        .await
        .expect("props");
    assert_eq!(
        props[&copied_sub].len(),
        1,
        "its dead properties come along"
    );
    assert!(
        found(&test, &root.id, &["dir3", "sub"]).await.is_none(),
        "Depth: 0"
    );

    let dir2 = found(&test, &root.id, &["dir2"]).await.expect("dir2");
    let dir3 = found(&test, &root.id, &["dir3"]).await.expect("dir3");
    let into = moving(&dir2, &dir3, "in");
    test.move_dav_subtree(into).await.expect("move");
    assert!(
        found(&test, &root.id, &["dir3", "in", "sub", "f1.pdf"])
            .await
            .is_some()
    );
    test.delete_dav_node(&dir, &user, &FREE)
        .await
        .expect("delete dir");
    assert_eq!(test.blob_ref_count(&blob_id).await.expect("rc"), Some(4));
    assert_eq!(used_bytes(&test).await, 4000);
    let target = fvoci_store::dav::DavTrashTarget::Personal(&user);
    test.purge_deleted_dav_node(target, &dir)
        .await
        .expect("purge dir")
        .expect("dir purged");
    assert_eq!(test.blob_ref_count(&blob_id).await.expect("rc"), Some(2));
    assert_eq!(used_bytes(&test).await, 2000);
    let deleted = test
        .delete_dav_node(&dir3, &user, &FREE)
        .await
        .expect("delete dir3");
    assert_eq!(deleted.deleted_nodes, 5, "dir3, in, sub, f1 and f2");
    assert_eq!(
        deleted.zeroed_blob_paths,
        Vec::<String>::new(),
        "soft-delete frees no blobs"
    );
    assert_eq!(used_bytes(&test).await, 2000);
    let purged = test
        .purge_deleted_dav_node(target, &dir3)
        .await
        .expect("purge dir3")
        .expect("dir3 purged");
    assert_eq!(purged.deleted_nodes, 5);
    assert_eq!(purged.zeroed_blob_paths, vec![BlobKey::for_id(&blob_id)]);
    assert_eq!(used_bytes(&test).await, 0);
    test.teardown().await;
}
