//! Integration tests for WebDAV storage (`dav_tokens`, `dav_nodes`, `dav_props`, `dav_locks`)
//! and the shared bibliographic `library_items` base table.

use fvoci_model::dav::{DAV_MAX_PROPS_BYTES_PER_NODE, DavNodeKind, DavTokenScope, DavTokenScopes};
use fvoci_model::library_item::{
    LibraryAuthor, LibraryVisibility, UpsertLibraryItem, ZoteroItemKey,
};
use fvoci_model::{BlobKey, Sha256Digest, new_id};
use fvoci_store::dav::props::DavLivePropPatch;
use fvoci_store::dav::{
    CommitDavShortHit, CommitDavUploaded, CopyDavParams, CopyMoveOutcome, DavLockOutcome,
    DavPropOp, DavTokenIssuance, MoveDavParams, NewDavLock, NewDavTokenRow, PutEmptyDav,
};
use fvoci_store::{Store, StoreError};

use crate::common;

/// Seeds one distinct row per organization table added by Wave 25A (`dav_tokens`,
/// `dav_nodes`, `dav_props`, `dav_locks`, `library_items`) for RLS tenancy verification.
pub(crate) async fn seed_for_tenancy(
    store: &Store,
    workspace_id: &str,
    user_id: &str,
    username: &str,
) {
    let token_id = new_id();
    let mut hash = [0_u8; 32];
    for (i, b) in username.as_bytes().iter().take(32).enumerate() {
        hash[i] = *b;
    }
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
                created_at: 10,
                expires_at: None,
            },
            None,
        )
        .await
        .expect("dav token stored");
    assert!(
        matches!(issued, DavTokenIssuance::Issued(_)),
        "seed dav token must be issued"
    );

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
        })
        .await
        .expect("empty dav resource");
    store
        .proppatch_dav_node(
            &put.node.id,
            &[DavPropOp::Set {
                namespace: "urn:test",
                local_name: "tag",
                value_xml: r#"<p0:tag xmlns:p0="urn:test">v1</p0:tag>"#,
            }],
            DavLivePropPatch::default(),
        )
        .await
        .expect("dav prop stored");
    let lock = store
        .create_dav_lock(NewDavLock {
            node_id: &put.node.id,
            ancestor_ids: &[&root.id],
            owner_user_id: user_id,
            scope: "exclusive",
            depth: "0",
            owner_xml: None,
            timeout_secs: 600,
            now: 100,
        })
        .await
        .expect("dav lock stored");
    assert!(
        matches!(lock, DavLockOutcome::Acquired { .. }),
        "seed dav lock must be acquired"
    );

    store
        .upsert_library_item(&UpsertLibraryItem {
            owner_id: user_id.to_owned(),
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
        store
            .org_storage_counters()
            .await
            .expect("counters")
            .used_bytes,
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
        store
            .org_storage_counters()
            .await
            .expect("counters")
            .used_bytes,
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
        .create_dav_collection(&root.id, "archive", &user_id, None, &[])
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
        &root.id,
        &report_id,
        &copied_node.id,
        &new_blob_id,
        &blob_path,
    )
    .await;
    test.teardown().await;
}

async fn verify_move_and_delete(
    store: &Store,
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
        })
        .await
        .expect("move");
    assert!(
        matches!(moved, CopyMoveOutcome::Done { created: false, .. }),
        "move overwriting existing file must report created=false"
    );
    assert_eq!(
        store.blob_ref_count(blob_id).await.expect("rc"),
        Some(2),
        "move replacing duplicate drops ref_count to 2"
    );
    assert_eq!(
        store.org_storage_counters().await.expect("cnt").used_bytes,
        8192,
        "move replacing duplicate frees 4096 bytes"
    );
    let del1 = store.delete_dav_node(report_id).await.expect("del1");
    assert_eq!(
        del1.zeroed_blob_paths,
        Vec::<String>::new(),
        "blob still referenced by second node"
    );
    let del2 = store.delete_dav_node(copied_id).await.expect("del2");
    assert_eq!(
        del2.zeroed_blob_paths,
        vec![blob_path.to_owned()],
        "last node deletion dooms the blob"
    );
    assert_eq!(
        store.blob_ref_count(blob_id).await.expect("rc"),
        None,
        "blob row removed at ref_count 0"
    );
    assert_eq!(
        store.org_storage_counters().await.expect("cnt").used_bytes,
        0,
        "all logical bytes freed"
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
        })
        .await
        .expect("empty put")
        .node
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
            .upsert_library_item(&UpsertLibraryItem {
                owner_id: alice.clone(),
                item_key: ZoteroItemKey::parse("HIDE1234").expect("key"),
                visibility: LibraryVisibility::Owner,
                title: Some("Should fail".to_owned()),
                authors: None,
                year: None,
                doi: None,
                venue: None,
                citekey: None,
                dav_node_id: Some(hidden_id.clone()),
            })
            .await
            .expect_err("quarantined node must be rejected");
        assert!(matches!(err, StoreError::InvalidInput(_)), "{err:?}");
    }

    let key = ZoteroItemKey::parse("ZOTR2026").expect("key");
    let created = org_store
        .upsert_library_item(&UpsertLibraryItem {
            owner_id: alice.clone(),
            item_key: key.clone(),
            visibility: LibraryVisibility::Owner,
            title: Some("Initial Title".to_owned()),
            authors: Some(vec![LibraryAuthor {
                family: Some("Park".to_owned()),
                given: Some("Mina".to_owned()),
                literal: None,
            }]),
            year: Some(2026),
            doi: Some("10.1234/abc".to_owned()),
            venue: Some("NeurIPS".to_owned()),
            citekey: Some("park2026".to_owned()),
            dav_node_id: Some(real_pdf.id.clone()),
        })
        .await
        .expect("upsert owner item");
    assert_eq!(created.visibility, LibraryVisibility::Owner);
    assert_eq!(
        org_store
            .list_library_items_in_workspace(&ws_id)
            .await
            .expect("ws list"),
        Vec::new()
    );

    let updated = org_store
        .upsert_library_item(&UpsertLibraryItem {
            owner_id: alice.clone(),
            item_key: key.clone(),
            visibility: LibraryVisibility::Workspace(ws_id.clone()),
            title: Some("Updated Title".to_owned()),
            authors: created.authors.clone(),
            year: Some(2026),
            doi: created.doi.clone(),
            venue: created.venue.clone(),
            citekey: created.citekey.clone(),
            dav_node_id: Some(real_pdf.id),
        })
        .await
        .expect("upsert workspace item");
    assert_eq!(updated.title.as_deref(), Some("Updated Title"));
    assert_eq!(
        org_store
            .get_library_item(&alice, &key)
            .await
            .expect("get")
            .expect("exists"),
        updated
    );
    assert_eq!(
        org_store
            .list_library_items_in_workspace(&ws_id)
            .await
            .expect("ws list"),
        vec![updated]
    );
    test.teardown().await;
}
