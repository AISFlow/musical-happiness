//! Integration tests for WebDAV storage (`dav_tokens`, `dav_nodes`, `dav_props`, `dav_locks`)
//! and the shared bibliographic `library_items` base table.

use fvoci_model::dav::library_item::{
    LibraryAuthor, LibraryVisibility, UpsertLibraryItem, ZoteroItemKey, ZoteroLibraryId,
};
use fvoci_model::dav::{
    DAV_MAX_PROPS_BYTES_PER_NODE, DavNodeKind, DavTokenAccess, DavTokenScope, DavTokenScopes,
    DavWriteGuard,
};
use fvoci_model::{BlobKey, Block, BlockType, Sha256Digest, Workspace, WorkspaceRole, new_id};
use fvoci_store::dav::props::DavLivePropPatch;
use fvoci_store::dav::{
    CommitDavShortHit, CommitDavUploaded, CopyDavParams, CopyMoveOutcome, DavLockOutcome,
    DavLockPlace, DavPropOp, DavTokenIssuance, MoveDavParams, NewDavLock, NewDavTokenRow,
    PutEmptyDav,
};
use fvoci_store::paper::{IngestJobKind, NewPaperCitation, prepare_pages_for_storage};
use fvoci_store::{Departure, LooseState, Store, StoreError, WorkspaceTrashing};

use crate::common;

/// The guard of a write that found nothing to check again: no place, no token.
pub(crate) const FREE: DavWriteGuard<'static> = DavWriteGuard {
    user_id: "",
    tokens: &[],
    targets: &[],
    now: 0,
};

async fn seed_dav_token_for_tenancy(
    store: &Store,
    workspace_id: &str,
    user_id: &str,
    username: &str,
) {
    let token_id = new_id();
    let mut hash = [0_u8; 32];
    let bytes = username.as_bytes();
    hash[..bytes.len().min(32)].copy_from_slice(&bytes[..bytes.len().min(32)]);
    hash[31] = token_id.as_bytes()[0];
    let scopes =
        DavTokenScopes::try_new([DavTokenScope::Dav, DavTokenScope::LibrarySync]).expect("scopes");
    let issued = store
        .create_dav_token(
            NewDavTokenRow {
                id: &token_id,
                user_id,
                workspace_id: Some(workspace_id),
                name: &format!("dav-{username}"),
                token_prefix: "fvoci_dav_abcdef",
                token_hash: &hash,
                scopes: &scopes,
                access: DavTokenAccess::ReadWrite,
                created_at: 10,
                expires_at: None,
            },
            None,
        )
        .await
        .expect("dav token stored");
    assert!(
        matches!(issued, DavTokenIssuance::Issued(_)),
        "the token is issued"
    );
}

/// Seeds one distinct row per WebDAV organization table (`dav_tokens`, `dav_nodes`,
/// `dav_props`, `dav_locks`, `library_items`) for RLS tenancy verification.
pub(crate) async fn seed_for_tenancy(
    store: &Store,
    workspace_id: &str,
    user_id: &str,
    username: &str,
) {
    seed_dav_token_for_tenancy(store, workspace_id, user_id, username).await;

    let root = store
        .ensure_workspace_root(workspace_id, user_id)
        .await
        .expect("workspace root");
    let put = store
        .put_dav_empty_resource(PutEmptyDav {
            parent_id: &root.id,
            name: &format!("paper-{username}.pdf"),
            content_type: "application/pdf",
            actor_id: user_id,
            mtime: None,
            reservation: None,
            complete_upload: None,
            guard: FREE,
        })
        .await
        .expect("empty dav resource");
    the_pages_of(store, &put.node.id, &put.node.etag, username).await;
    store
        .proppatch_dav_node(
            &put.node.id,
            &[DavPropOp::Set {
                namespace: "urn:test",
                local_name: "tag",
                value_xml: r#"<p0:tag xmlns:p0="urn:test">v1</p0:tag>"#,
            }],
            DavLivePropPatch::default(),
            &FREE,
        )
        .await
        .expect("dav prop stored");
    let lock = store
        .create_dav_lock(NewDavLock {
            place: DavLockPlace::Node(&put.node.id),
            owner_user_id: user_id,
            scope: "exclusive",
            depth: "0",
            owner_xml: None,
            timeout_secs: 600,
            now: 100,
            guard: FREE,
        })
        .await
        .expect("dav lock stored");
    assert!(
        matches!(lock, DavLockOutcome::Acquired { .. }),
        "seed dav lock must be acquired"
    );

    common::works_in(store, workspace_id, user_id).await;
    store
        .upsert_library_item(&UpsertLibraryItem {
            owner_id: user_id.to_owned(),
            library_id: ZoteroLibraryId::User(1),
            item_key: ZoteroItemKey::parse("ABCD2345").expect("key"),
            visibility: LibraryVisibility::Workspace(workspace_id.to_owned()),
            title: Some(format!("Paper by {username}")),
            authors: Some(vec![LibraryAuthor {
                family: Some("Kim".to_owned()),
                given: Some("Jisoo".to_owned()),
                literal: None,
            }]),
            year: Some(2026),
            doi: Some("10.1000/test".to_owned()),
            venue: Some("ICML".to_owned()),
            citekey: Some("kim2026".to_owned()),
            dav_node_id: Some(put.node.id),
        })
        .await
        .expect("library item stored");
    a_card_citing(store, workspace_id, user_id).await;
    crate::library_sync::seed_for_tenancy(store, user_id).await;
}

/// The papers' tables of a file: its pages, and its job in the queue.
async fn the_pages_of(store: &Store, file: &str, etag: &str, username: &str) {
    let pages = prepare_pages_for_storage(&[(1, format!("연구 보고서 {username}"))]);
    let stored = store.replace_library_pages(file, etag, &pages).await;
    assert!(stored.expect("pages"), "the file's pages are stored");
    let queued = store.enqueue_library_ingest_job(file, etag, IngestJobKind::Reindex);
    queued.await.expect("the file's job is queued");
}

/// A card of a new board citing the user's paper `ABCD2345`.
async fn a_card_citing(store: &Store, workspace_id: &str, user_id: &str) {
    let key = ZoteroItemKey::parse("ABCD2345").expect("key");
    let board = &common::create_test_boards(store, workspace_id, user_id, 1).await[0];
    let mut card = Block {
        id: new_id(),
        container_id: board.id.clone(),
        block_type: BlockType::Card,
        ..Block::default()
    };
    common::insert_blocks(store, std::slice::from_mut(&mut card), user_id).await;
    store
        .create_paper_citation(&NewPaperCitation {
            container_id: &board.id,
            block_id: &card.id,
            item_ref: Some((user_id, ZoteroLibraryId::User(1), &key)),
            dav_node_id: None,
            page_number: Some(1),
            quote: Some("핵심 인용 문장"),
            actor_id: user_id,
            workspace_id,
            actor_role: WorkspaceRole::Member,
        })
        .await
        .expect("paper citation");
}

async fn seed_uploaded_pdf(
    store: &Store,
    root_id: &str,
    user_id: &str,
    sha: Sha256Digest,
) -> (String, String, String) {
    let empty_put = store
        .put_dav_empty_resource(PutEmptyDav {
            parent_id: root_id,
            name: "report.pdf",
            content_type: "application/pdf",
            actor_id: user_id,
            mtime: None,
            reservation: None,
            complete_upload: None,
            guard: FREE,
        })
        .await
        .expect("0-byte put");
    assert!(empty_put.created, "initial empty put creates a node");
    let empty_blob_id = empty_put.node.blob_id.clone().expect("empty blob");
    assert_eq!(
        store.blob_ref_count(&empty_blob_id).await.expect("rc"),
        Some(1),
        "empty blob starts at ref_count 1"
    );
    assert_eq!(
        used_bytes(store).await,
        0,
        "0-byte put consumes zero logical quota"
    );

    let new_blob_id = new_id();
    let blob_path = BlobKey::for_id(&new_blob_id);
    store
        .mark_writing(&blob_path, 999_999)
        .await
        .expect("mark writing");
    let res = store
        .reserve_storage(4096, 100_000, 999_999)
        .await
        .expect("reserve");
    let full_put = store
        .commit_dav_uploaded_blob(CommitDavUploaded {
            parent_id: root_id,
            name: "report.pdf",
            content_type: "application/pdf",
            actor_id: user_id,
            mtime: Some(1_700_000_000_000),
            new_blob_id: &new_blob_id,
            sha256: sha,
            size: 4096,
            reservation_id: &res.id,
            cap: 100_000,
            complete_upload: None,
            guard: FREE,
        })
        .await
        .expect("full put");
    assert!(!full_put.created, "replaced existing 0-byte resource");
    assert_eq!(
        full_put.zeroed_blob_paths,
        Vec::<String>::new(),
        "empty blob had no S3 object to doom"
    );
    assert_eq!(
        store.blob_ref_count(&empty_blob_id).await.expect("rc"),
        None,
        "empty blob row deleted when ref_count dropped to 0"
    );
    assert_eq!(
        store.blob_ref_count(&new_blob_id).await.expect("rc"),
        Some(1),
        "uploaded blob ref_count is 1"
    );
    assert_eq!(
        used_bytes(store).await,
        4096,
        "uploaded blob adds 4096 logical bytes"
    );
    (full_put.node.id, new_blob_id, blob_path)
}

#[tokio::test]
async fn dav_tree_dedup_copy_move_delete_and_reconciliation() {
    let test = common::setup().await;
    let user_id = common::user(&test, "dav_owner").await;
    let root = test
        .ensure_personal_root(&user_id)
        .await
        .expect("personal root");
    assert_eq!(root.kind, DavNodeKind::Collection);

    let sha = Sha256Digest::from([0x11; 32]);
    let (report_id, new_blob_id, blob_path) =
        seed_uploaded_pdf(&test, &root.id, &user_id, sha).await;

    let res2 = test
        .reserve_storage(4096, 100_000, 999_999)
        .await
        .expect("r2");
    let hit = test
        .commit_dav_short_blob_hit(CommitDavShortHit {
            parent_id: &root.id,
            name: "duplicate.pdf",
            content_type: "application/pdf",
            actor_id: &user_id,
            mtime: None,
            sha256: sha,
            size: 4096,
            reservation_id: &res2.id,
            cap: 100_000,
            complete_upload: None,
            guard: FREE,
        })
        .await
        .expect("hit")
        .expect("dedup hit");
    assert_eq!(hit.node.blob_id.as_deref(), Some(new_blob_id.as_str()));
    assert_eq!(
        test.blob_ref_count(&new_blob_id).await.expect("rc"),
        Some(2)
    );

    let folder = test
        .create_dav_collection(&root.id, "archive", &user_id, None, &[], &FREE)
        .await
        .expect("mkcol");
    let CopyMoveOutcome::Done {
        node: copied_node,
        created,
        ..
    } = test
        .copy_dav_subtree(CopyDavParams {
            source_id: &report_id,
            dest_parent_id: &folder.id,
            dest_name: "copy.pdf",
            actor_id: &user_id,
            depth_zero: false,
            overwrite: false,
            storage_cap: 100_000,
            guard: FREE,
        })
        .await
        .expect("copy")
    else {
        panic!("expected copy Done");
    };
    assert!(created, "copy creates destination");
    assert_eq!(copied_node.blob_id.as_deref(), Some(new_blob_id.as_str()));
    assert_eq!(
        test.blob_ref_count(&new_blob_id).await.expect("rc"),
        Some(3)
    );
    assert_eq!(
        test.org_storage_counters().await.expect("cnt").used_bytes,
        12_288
    );

    let drift = test
        .recompute_all_org_storage()
        .await
        .expect("reconcile storage");
    assert_eq!(drift.total_abs_drift_bytes, 0, "drift: {drift:?}");
    verify_move_and_delete(
        &test,
        &user_id,
        &root.id,
        &report_id,
        &copied_node.id,
        &new_blob_id,
        &blob_path,
    )
    .await;
    test.teardown().await;
}

/// The references of `blob_id` and the organization's bytes are `refs` and `bytes`.
async fn assert_held(store: &Store, blob_id: &str, refs: i64, bytes: i64, after: &str) {
    let rc = store.blob_ref_count(blob_id).await.expect("rc");
    assert_eq!(rc, Some(refs), "references after {after}");
    let used = store.org_storage_counters().await.expect("cnt").used_bytes;
    assert_eq!(used, bytes, "bytes after {after}");
}

async fn verify_move_and_delete(
    store: &Store,
    user_id: &str,
    root_id: &str,
    report_id: &str,
    copied_id: &str,
    blob_id: &str,
    blob_path: &str,
) {
    let moved = store
        .move_dav_subtree(MoveDavParams {
            source_id: copied_id,
            dest_parent_id: root_id,
            dest_name: "duplicate.pdf",
            overwrite: true,
            actor_id: user_id,
            guard: FREE,
        })
        .await
        .expect("move");
    assert!(
        matches!(moved, CopyMoveOutcome::Done { created: false, .. }),
        "move overwriting existing file must report created=false"
    );
    // The replaced file went to the Trash, as a DELETE sends it: its reference and its
    // bytes stay until it is purged.
    let target = fvoci_store::dav::DavTrashTarget::Personal(user_id);
    let trashed = store
        .list_deleted_dav_nodes(target, None)
        .await
        .expect("trash");
    let [replaced] = trashed.as_slice() else {
        panic!("the replaced duplicate is in the trash: {trashed:?}");
    };
    assert_eq!(
        replaced.name, "duplicate.pdf",
        "the trash holds the replaced file"
    );
    assert_held(
        store,
        blob_id,
        3,
        12_288,
        "move replacing duplicate, kept in the trash",
    )
    .await;
    let del1 = store
        .delete_dav_node(report_id, user_id, &FREE)
        .await
        .expect("del1");
    assert!(
        del1.zeroed_blob_paths.is_empty(),
        "soft-delete retains blob"
    );
    assert_held(store, blob_id, 3, 12_288, "soft-delete").await;
    let del2 = store
        .delete_dav_node(copied_id, user_id, &FREE)
        .await
        .expect("del2");
    assert!(
        del2.zeroed_blob_paths.is_empty(),
        "soft-delete retains blob"
    );
    assert_eq!(
        store.org_storage_counters().await.expect("cnt").used_bytes,
        12_288,
        "second soft-delete retains org storage quota"
    );
    let p0 = store
        .purge_deleted_dav_node(target, &replaced.id)
        .await
        .expect("p0")
        .expect("p0 some");
    assert!(p0.zeroed_blob_paths.is_empty(), "two nodes still hold blob");
    let p1 = store
        .purge_deleted_dav_node(target, report_id)
        .await
        .expect("p1")
        .expect("p1 some");
    assert!(
        p1.zeroed_blob_paths.is_empty(),
        "second node still holds blob"
    );
    let p2 = store
        .purge_deleted_dav_node(target, copied_id)
        .await
        .expect("p2")
        .expect("p2 some");
    assert_eq!(
        p2.zeroed_blob_paths,
        vec![blob_path.to_owned()],
        "last purge dooms blob"
    );
    assert_eq!(
        store.blob_ref_count(blob_id).await.expect("rc"),
        None,
        "blob removed at ref 0"
    );
    assert_eq!(
        store.org_storage_counters().await.expect("cnt").used_bytes,
        0,
        "all bytes freed"
    );
}

#[tokio::test]
async fn dav_props_enforce_64k_per_node_atomically() {
    let test = common::setup().await;
    let user_id = common::user(&test, "prop_owner").await;
    let root = test.ensure_personal_root(&user_id).await.expect("root");
    let node = test
        .put_dav_empty_resource(PutEmptyDav {
            parent_id: &root.id,
            name: "doc.txt",
            content_type: "text/plain",
            actor_id: &user_id,
            mtime: None,
            reservation: None,
            complete_upload: None,
            guard: FREE,
        })
        .await
        .expect("put")
        .node;

    // 4 properties of 15 KiB = 60 KiB fits; adding a 5th (75 KiB > 64 KiB) fails atomically.
    let payload = "x".repeat(15 * 1024);
    let p0 = format!(r#"<p0:k0 xmlns:p0="urn:p">{payload}</p0:k0>"#);
    let p1 = format!(r#"<p0:k1 xmlns:p0="urn:p">{payload}</p0:k1>"#);
    let p2 = format!(r#"<p0:k2 xmlns:p0="urn:p">{payload}</p0:k2>"#);
    let p3 = format!(r#"<p0:k3 xmlns:p0="urn:p">{payload}</p0:k3>"#);
    let p4 = format!(r#"<p0:k4 xmlns:p0="urn:p">{payload}</p0:k4>"#);
    test.proppatch_dav_node(
        &node.id,
        &[
            DavPropOp::Set {
                namespace: "urn:p",
                local_name: "k0",
                value_xml: &p0,
            },
            DavPropOp::Set {
                namespace: "urn:p",
                local_name: "k1",
                value_xml: &p1,
            },
            DavPropOp::Set {
                namespace: "urn:p",
                local_name: "k2",
                value_xml: &p2,
            },
            DavPropOp::Set {
                namespace: "urn:p",
                local_name: "k3",
                value_xml: &p3,
            },
        ],
        DavLivePropPatch::default(),
        &FREE,
    )
    .await
    .expect("60 KiB fits");

    let err = test
        .proppatch_dav_node(
            &node.id,
            &[
                DavPropOp::Set {
                    namespace: "urn:p",
                    local_name: "small",
                    value_xml: r#"<p0:small xmlns:p0="urn:p">ok</p0:small>"#,
                },
                DavPropOp::Set {
                    namespace: "urn:p",
                    local_name: "k4",
                    value_xml: &p4,
                },
            ],
            DavLivePropPatch::default(),
            &FREE,
        )
        .await
        .expect_err("over 64 KiB must fail atomically");
    assert!(matches!(
        err,
        StoreError::DavPropsTooLarge {
            limit: DAV_MAX_PROPS_BYTES_PER_NODE
        }
    ));
    let listed = test
        .list_dav_props_for_nodes(&[&node.id])
        .await
        .expect("list");
    assert_eq!(
        listed[&node.id].len(),
        4,
        "atomic rollback left `small` unset"
    );
    test.teardown().await;
}

async fn put_empty_name(
    store: &Store,
    parent_id: &str,
    actor_id: &str,
    name: &str,
) -> fvoci_model::dav::DavNode {
    store
        .put_dav_empty_resource(PutEmptyDav {
            parent_id,
            name,
            content_type: "application/octet-stream",
            actor_id,
            mtime: None,
            reservation: None,
            complete_upload: None,
            guard: FREE,
        })
        .await
        .expect("empty put")
        .node
}

/// An item of `owner` in Zotero library `users/1` with key `key`, seen as `visibility`,
/// whose file is `node`.
fn item(
    owner: &str,
    key: &str,
    visibility: LibraryVisibility,
    node: Option<&str>,
) -> UpsertLibraryItem {
    UpsertLibraryItem {
        owner_id: owner.to_owned(),
        library_id: ZoteroLibraryId::User(1),
        item_key: ZoteroItemKey::parse(key).expect("key"),
        visibility,
        title: Some("A Paper".to_owned()),
        authors: Some(vec![LibraryAuthor {
            family: Some("Park".to_owned()),
            given: Some("Mina".to_owned()),
            literal: None,
        }]),
        year: Some(2026),
        doi: Some("10.1234/abc".to_owned()),
        venue: Some("NeurIPS".to_owned()),
        citekey: Some("park2026".to_owned()),
        dav_node_id: node.map(str::to_owned),
    }
}

#[tokio::test]
async fn library_items_upsert_read_visibility_and_finder_quarantine() {
    let test = common::setup().await;
    let (org_id, ws_id) = common::organization(&test, "lib-org").await;
    let org_store = test.for_org(&org_id).expect("org store");
    let alice = common::user(&org_store, "alice_lib").await;
    let root = org_store.ensure_personal_root(&alice).await.expect("root");

    let real_pdf = put_empty_name(&org_store, &root.id, &alice, "paper.pdf").await;
    let appledouble = put_empty_name(&org_store, &root.id, &alice, "._paper.pdf").await;
    let ds_store = put_empty_name(&org_store, &root.id, &alice, ".DS_Store").await;
    assert!(!real_pdf.is_metadata_hidden, "normal pdf is visible");
    assert!(appledouble.is_metadata_hidden, "AppleDouble is quarantined");
    assert!(ds_store.is_metadata_hidden, ".DS_Store is quarantined");
    for hidden_id in [&appledouble.id, &ds_store.id] {
        let err = org_store
            .upsert_library_item(&item(
                &alice,
                "HIDE1234",
                LibraryVisibility::Owner,
                Some(hidden_id),
            ))
            .await
            .expect_err("quarantined node must be rejected");
        assert!(matches!(err, StoreError::InvalidInput(_)), "{err:?}");
    }

    let key = ZoteroItemKey::parse("ZOTR2026").expect("key");
    let owned = item(
        &alice,
        "ZOTR2026",
        LibraryVisibility::Owner,
        Some(&real_pdf.id),
    );
    let created = org_store
        .upsert_library_item(&owned)
        .await
        .expect("owner item");
    assert_eq!(created.visibility, LibraryVisibility::Owner);
    let none = org_store
        .list_library_items_in_workspace(&ws_id)
        .await
        .expect("ws list");
    assert_eq!(none, Vec::new());

    // Shared with a workspace, the file must be of the workspace's drive, and the owner
    // a member of it.
    let elsewhere = LibraryVisibility::Workspace(common::workspace(&org_store).await);
    let err = org_store
        .upsert_library_item(&item(&alice, "ZOTR2026", elsewhere, None))
        .await
        .expect_err("no member of the workspace");
    assert!(matches!(err, StoreError::NotFound(_)), "{err:?}");
    let shared = LibraryVisibility::Workspace(ws_id.clone());
    common::works_in(&org_store, &ws_id, &alice).await;
    let err = org_store
        .upsert_library_item(&item(
            &alice,
            "ZOTR2026",
            shared.clone(),
            Some(&real_pdf.id),
        ))
        .await
        .expect_err("a personal file never backs a shared item");
    assert!(matches!(err, StoreError::InvalidInput(_)), "{err:?}");
    let ws_root = org_store
        .ensure_workspace_root(&ws_id, &alice)
        .await
        .expect("ws root");
    let ws_pdf = put_empty_name(&org_store, &ws_root.id, &alice, "shared.pdf").await;
    let mut update = item(&alice, "ZOTR2026", shared, Some(&ws_pdf.id));
    update.title = Some("Updated Title".to_owned());
    let updated = org_store
        .upsert_library_item(&update)
        .await
        .expect("shared item");
    assert_eq!(updated.title.as_deref(), Some("Updated Title"));
    let read = org_store
        .get_library_item(&alice, ZoteroLibraryId::User(1), &key)
        .await;
    assert_eq!(read.expect("get").expect("exists"), updated);
    let listed = org_store
        .list_library_items_in_workspace(&ws_id)
        .await
        .expect("ws list");
    assert_eq!(listed, vec![updated]);
    test.teardown().await;
}

/// The key of an item names its library too: one key in two libraries is two items.
/// A field past its limit is refused.
#[tokio::test]
async fn library_items_are_keyed_by_library_and_bounded() {
    let test = common::setup().await;
    let alice = common::user(&test, "alice_keys").await;
    let mut group = item(&alice, "SAME0001", LibraryVisibility::Owner, None);
    group.library_id = ZoteroLibraryId::Group(4711);
    test.upsert_library_item(&item(&alice, "SAME0001", LibraryVisibility::Owner, None))
        .await
        .expect("user library item");
    test.upsert_library_item(&group)
        .await
        .expect("group library item");
    assert_eq!(
        test.list_library_items_by_owner(&alice)
            .await
            .expect("list")
            .len(),
        2
    );

    let mut long = item(&alice, "LONG0001", LibraryVisibility::Owner, None);
    long.title = Some("t".repeat(2001));
    let err = test
        .upsert_library_item(&long)
        .await
        .expect_err("title too long");
    assert!(matches!(err, StoreError::InvalidInput(_)), "{err:?}");
    let mut many = item(&alice, "MANY0001", LibraryVisibility::Owner, None);
    many.authors = Some(vec![
        LibraryAuthor {
            family: None,
            given: None,
            literal: None
        };
        501
    ]);
    let err = test
        .upsert_library_item(&many)
        .await
        .expect_err("too many authors");
    assert!(matches!(err, StoreError::InvalidInput(_)), "{err:?}");
    test.teardown().await;
}

/// A file that leaves the item's space, or is renamed to Finder metadata, backs the item
/// no more: the item stays, and names no file.
#[tokio::test]
async fn a_file_that_leaves_its_items_space_lets_go_of_them() {
    let test = common::setup().await;
    let alice = common::user(&test, "alice_links").await;
    common::works_in(&test, &test.workspace_id, &alice).await;
    let root = test.ensure_personal_root(&alice).await.expect("root");
    let ws_root = test
        .ensure_workspace_root(&test.workspace_id, &alice)
        .await
        .expect("ws");
    let mine = put_empty_name(&test, &root.id, &alice, "mine.pdf").await;
    let theirs = put_empty_name(&test, &ws_root.id, &alice, "theirs.pdf").await;
    let shared = LibraryVisibility::Workspace(test.workspace_id.clone());
    for upsert in [
        item(&alice, "MINE0001", LibraryVisibility::Owner, Some(&mine.id)),
        item(&alice, "OURS0001", shared, Some(&theirs.id)),
    ] {
        test.upsert_library_item(&upsert)
            .await
            .expect("linked item");
    }
    // Moved into the workspace's drive, and renamed to AppleDouble in place.
    for (source, parent, name) in [
        (&mine.id, &ws_root.id, "mine.pdf"),
        (&theirs.id, &ws_root.id, "._theirs.pdf"),
    ] {
        let moved = test
            .move_dav_subtree(moving(source, parent, name))
            .await
            .expect("move");
        assert!(matches!(moved, CopyMoveOutcome::Done { .. }), "{moved:?}");
    }
    let items = test
        .list_library_items_by_owner(&alice)
        .await
        .expect("items");
    assert_eq!(items.len(), 2, "the items stay");
    assert!(
        items.iter().all(|item| item.dav_node_id.is_none()),
        "{items:?}"
    );
    test.teardown().await;
}

/// Stores `size` bytes of content `sha` as `name` under `parent_id` as an upload does:
/// the object written first, then committed. Returns the node and the blob it names.
pub(crate) async fn upload(
    store: &Store,
    parent_id: &str,
    user_id: &str,
    name: &str,
    (sha, size): (Sha256Digest, i64),
) -> (String, String) {
    let new_blob_id = new_id();
    store
        .mark_writing(&BlobKey::for_id(&new_blob_id), 999_999)
        .await
        .expect("mark writing");
    let res = store
        .reserve_storage(size, 1_000_000, 999_999)
        .await
        .expect("reserve");
    let put = store
        .commit_dav_uploaded_blob(CommitDavUploaded {
            parent_id,
            name,
            content_type: "application/pdf",
            actor_id: user_id,
            mtime: None,
            new_blob_id: &new_blob_id,
            sha256: sha,
            size,
            reservation_id: &res.id,
            cap: 1_000_000,
            complete_upload: None,
            guard: FREE,
        })
        .await
        .expect("upload");
    (put.node.id, put.node.blob_id.expect("blob"))
}

/// A `MOVE` of `source_id` into `dest_parent_id` as `dest_name`, replacing nothing.
pub(crate) fn moving<'a>(
    source_id: &'a str,
    dest_parent_id: &'a str,
    dest_name: &'a str,
) -> MoveDavParams<'a> {
    MoveDavParams {
        source_id,
        dest_parent_id,
        dest_name,
        overwrite: false,
        // It replaces nothing, so nobody deletes anything by it.
        actor_id: "",
        guard: FREE,
    }
}

pub(crate) async fn mkcol(store: &Store, parent_id: &str, user_id: &str, name: &str) -> String {
    store
        .create_dav_collection(parent_id, name, user_id, None, &[], &FREE)
        .await
        .expect("mkcol")
        .id
}

pub(crate) async fn doomed(store: &Store) -> Vec<String> {
    let objects = store.loose_objects().await.expect("listed");
    let doomed = objects
        .into_iter()
        .filter(|o| o.state == LooseState::Doomed);
    doomed.map(|object| object.path).collect()
}

pub(crate) async fn used_bytes(store: &Store) -> i64 {
    store
        .org_storage_counters()
        .await
        .expect("counters")
        .used_bytes
}

/// Every name that starts with a dot is a file of its own, as Git, Obsidian and Finder
/// keep them; only `._*` and `.DS_Store` are Finder's chatter, hidden.
#[tokio::test]
async fn dotfiles_are_files_and_only_finder_chatter_is_hidden() {
    let test = common::setup().await;
    let user = common::user(&test, "dotfiles").await;
    let root = test.ensure_personal_root(&user).await.expect("root");
    for name in [".gitignore", ".env", ".Trashes", ".a", ".localized"] {
        let node = put_empty_name(&test, &root.id, &user, name).await;
        assert!(!node.is_metadata_hidden, "{name} is a file of its own");
    }
    let vault = test
        .create_dav_collection(&root.id, ".obsidian", &user, None, &[], &FREE)
        .await
        .expect("a dot collection");
    assert!(!vault.is_metadata_hidden);
    let chatter = put_empty_name(&test, &root.id, &user, "._notes.md").await;
    assert!(chatter.is_metadata_hidden);
    for (name, hidden) in [(".notes.md", false), ("._notes.md", true)] {
        let renamed = test
            .move_dav_subtree(moving(&chatter.id, &root.id, name))
            .await
            .expect("rename");
        let CopyMoveOutcome::Done { node, .. } = renamed else {
            panic!("renamed: {renamed:?}");
        };
        assert_eq!(node.is_metadata_hidden, hidden, "{name}");
    }
    test.teardown().await;
}

/// A member who leaves takes along what they had of WebDAV in the organization: their
/// personal drive (its blobs let go of, their objects doomed, their bytes given back),
/// their device tokens, their locks and their library.
#[tokio::test]
async fn a_member_who_leaves_takes_their_drive_and_device_tokens_along() {
    let test = common::setup().await;
    let keeper = common::user(&test, "drive_keeper").await;
    let leaver = common::user(&test, "drive_leaver").await;
    test.system()
        .execute_unchecked(&format!(
            "UPDATE users SET password_hash = '$argon2id$v=19$m=19456,t=2,p=1$test$test' \
             WHERE id = '{leaver}'"
        ))
        .await
        .expect("leaver password");
    test.execute_unchecked(&format!(
        "UPDATE organization_members SET role = 'admin' WHERE user_id = '{keeper}'"
    ))
    .await
    .expect("keeper admin");
    seed_for_tenancy(&test, &test.workspace_id, &leaver, "drive_leaver").await;
    let root = test.ensure_personal_root(&leaver).await.expect("root");
    let thesis = mkcol(&test, &root.id, &leaver, "thesis").await;
    let content = (Sha256Digest::from([0x33; 32]), 4096);
    let (_, blob_id) = upload(&test, &thesis, &leaver, "draft.pdf", content).await;

    let departure = test.leave_organization(&leaver).await.expect("leave");
    assert!(matches!(departure, Departure::Left(_)), "{departure:?}");
    assert_eq!(test.blob_ref_count(&blob_id).await.expect("rc"), None);
    assert!(doomed(&test).await.contains(&BlobKey::for_id(&blob_id)));
    assert_eq!(
        used_bytes(&test).await,
        0,
        "the drive's bytes are given back"
    );
    for (table, column) in [
        ("dav_nodes", "owner_id"),
        ("dav_tokens", "user_id"),
        ("dav_locks", "owner_user_id"),
        ("library_items", "owner_id"),
    ] {
        let left = test
            .texts_unchecked(&format!(
                "SELECT count(*)::text FROM {table} WHERE {column} = '{leaver}'"
            ))
            .await
            .expect("counted");
        assert_eq!(left, ["0"], "{table}");
    }
    // A request that began before they left makes them no drive after it is gone.
    let again = test.ensure_personal_root(&leaver).await;
    assert!(matches!(again, Err(StoreError::NotFound(_))), "{again:?}");
    test.teardown().await;
}

/// A workspace that goes for good takes its drive along: its files let go of their
/// blobs, whose objects are doomed, and of their bytes.
#[tokio::test]
async fn a_purged_workspace_lets_go_of_its_drive() {
    let test = common::setup().await;
    let admin = common::user(&test, "drive_admin").await;
    for statement in [
        format!("UPDATE organization_members SET role = 'admin' WHERE user_id = '{admin}'"),
        format!("UPDATE users SET is_admin = true WHERE id = '{admin}'"),
    ] {
        test.execute_unchecked(&statement).await.expect("admin");
    }
    let workspace = Workspace {
        id: new_id(),
        title: "Doomed".to_owned(),
        ..Workspace::default()
    };
    test.create_named_workspace(&workspace, &admin)
        .await
        .expect("workspace");
    common::works_in(&test, &workspace.id, &admin).await;
    let root = test
        .ensure_workspace_root(&workspace.id, &admin)
        .await
        .expect("root");
    let data = mkcol(&test, &root.id, &admin, "data").await;
    let content = (Sha256Digest::from([0x44; 32]), 4096);
    let (_, blob_id) = upload(&test, &data, &admin, "a.bin", content).await;
    upload(&test, &root.id, &admin, "b.bin", content).await;
    assert_eq!(test.blob_ref_count(&blob_id).await.expect("rc"), Some(2));

    let trashed = test.trash_workspace(&workspace.id, &admin).await;
    assert_eq!(trashed.expect("trashed"), WorkspaceTrashing::Done);
    test.purge_workspace(&workspace.id, i64::MAX)
        .await
        .expect("purged");
    assert_eq!(test.blob_ref_count(&blob_id).await.expect("rc"), None);
    assert!(doomed(&test).await.contains(&BlobKey::for_id(&blob_id)));
    assert_eq!(
        used_bytes(&test).await,
        0,
        "the drive's bytes are given back"
    );
    test.teardown().await;
}
