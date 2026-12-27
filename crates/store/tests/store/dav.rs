//! Integration tests for WebDAV storage (`dav_tokens`, `dav_nodes`, `dav_props`, `dav_locks`)
//! and the shared bibliographic `library_items` base table.

use fvoci_model::dav::library_item::{
    LibraryAuthor, LibraryVisibility, UpsertLibraryItem, ZoteroItemKey, ZoteroLibraryId,
};
use fvoci_model::dav::{DAV_MAX_PROPS_BYTES_PER_NODE, DavNode, DavNodeKind, DavWriteGuard};
use fvoci_model::{BlobKey, BlockType, Sha256Digest, Workspace, WorkspaceRole, new_id};
use fvoci_store::dav::props::DavLivePropPatch;
use fvoci_store::dav::{
    CommitDavShortHit, CommitDavUploaded, CopyDavParams, CopyMoveOutcome, DavLockOutcome,
    DavLockPlace, DavPropOp, DavTrashTarget, MoveDavParams, NewDavLock, PutEmptyDav,
};
use fvoci_store::paper::{IngestJobKind, NewPaperCitation, prepare_pages_for_storage};
use fvoci_store::{Departure, LooseState, Store, StoreError, WorkspaceTrashing};

use crate::calls::{read, run};
use crate::common;
use crate::rows::new_block;

/// The guard of a write that found nothing to check again: no place, no token.
pub(crate) const FREE: DavWriteGuard<'static> = DavWriteGuard {
    user_id: "",
    tokens: &[],
    targets: &[],
    now: 0,
};

/// What a copy or a move finds at its destination.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Over {
    Nothing,
    Something,
}

/// A collection of a WebDAV drive, and the user who works in it.
pub(crate) struct Drive {
    pub(crate) store: Store,
    pub(crate) user: String,
    pub(crate) at: String,
}

impl Drive {
    /// The root of the user's personal drive.
    pub(crate) async fn personal(store: &Store, user_id: &str) -> Self {
        let root = store.ensure_personal_root(user_id).await;
        Self::of(store, user_id, root.expect("the personal root"))
    }

    /// The root of the workspace's drive.
    pub(crate) async fn shared(store: &Store, workspace_id: &str, user_id: &str) -> Self {
        let root = store.ensure_workspace_root(workspace_id, user_id).await;
        Self::of(store, user_id, root.expect("the workspace's root"))
    }

    fn of(store: &Store, user_id: &str, root: DavNode) -> Self {
        assert_eq!(root.kind, DavNodeKind::Collection, "a root");
        Self {
            store: store.clone(),
            user: user_id.to_owned(),
            at: root.id,
        }
    }

    /// A new collection in this one.
    pub(crate) async fn folder(&self, name: &str) -> Self {
        Self {
            store: self.store.clone(),
            user: self.user.clone(),
            at: mkcol(&self.store, &self.at, &self.user, name).await,
        }
    }

    /// Stores a file of no bytes.
    pub(crate) async fn empty(&self, name: &str) -> DavNode {
        let put = self.store.put_dav_empty_resource(PutEmptyDav {
            parent_id: &self.at,
            name,
            content_type: "application/octet-stream",
            actor_id: &self.user,
            mtime: None,
            reservation: None,
            complete_upload: None,
            guard: FREE,
        });
        let put = put.await.expect("a file of no bytes");
        assert!(put.created, "{name} is new");
        put.node
    }

    /// Uploads `size` bytes of this content: the file and its blob.
    pub(crate) async fn upload(&self, name: &str, content: u8, size: i64) -> (String, String) {
        let content = (Sha256Digest::from([content; 32]), size);
        upload(&self.store, &self.at, &self.user, name, content).await
    }

    /// Sends the node to the Trash, which lets go of none of its blobs.
    pub(crate) async fn trash(&self, node_id: &str) {
        let deleted = self.store.delete_dav_node(node_id, &self.user, &FREE).await;
        let zeroed = deleted.expect("trashed").zeroed_blob_paths;
        assert_eq!(zeroed, [""; 0], "the Trash keeps the blob");
    }

    /// Purges the node from the personal Trash: the objects to delete.
    pub(crate) async fn purge(&self, node_id: &str) -> Vec<String> {
        let target = DavTrashTarget::Personal(&self.user);
        let purged = self.store.purge_deleted_dav_node(target, node_id).await;
        let purged = purged.expect("purged").expect("it was in the Trash");
        purged.zeroed_blob_paths
    }

    /// Moves the node here under a name that is taken: the node.
    pub(crate) async fn move_over(&self, source_id: &str, dest_name: &str) -> DavNode {
        let moved = self.store.move_dav_subtree(MoveDavParams {
            overwrite: true,
            actor_id: &self.user,
            ..moving(source_id, &self.at, dest_name)
        });
        done(moved.await, Over::Something)
    }

    /// Copies the node here, over what has the name or over nothing: the copy.
    pub(crate) async fn copy(&self, source_id: &str, dest_name: &str, over: Over) -> DavNode {
        let copied = self.store.copy_dav_subtree(CopyDavParams {
            source_id,
            dest_parent_id: &self.at,
            dest_name,
            actor_id: &self.user,
            depth_zero: false,
            overwrite: over == Over::Something,
            storage_cap: 1_000_000,
            guard: FREE,
        });
        done(copied.await, over)
    }

    /// Asserts how many nodes hold the blob, and the bytes the organization uses.
    pub(crate) async fn holds(&self, blob_id: &str, refs: Option<i64>, bytes: i64, after: &str) {
        let held = self.store.blob_ref_count(blob_id).await.expect("read");
        assert_eq!(held, refs, "references after {after}");
        assert_eq!(used_bytes(&self.store).await, bytes, "bytes after {after}");
    }
}

/// The node a copy or a move made, which is new at its place or replaced what was there.
#[track_caller]
fn done(answer: Result<CopyMoveOutcome, StoreError>, over: Over) -> DavNode {
    match answer.expect("copied or moved") {
        CopyMoveOutcome::Done { node, created } => {
            assert_eq!(created, over == Over::Nothing, "whether it is new");
            *node
        }
        other => panic!("copied or moved: {other:?}"),
    }
}

/// Seeds one distinct row per WebDAV organization table (`dav_tokens`, `dav_nodes`,
/// `dav_props`, `dav_locks`, `library_items`) for RLS tenancy verification.
pub(crate) async fn seed_for_tenancy(
    store: &Store,
    workspace_id: &str,
    user_id: &str,
    username: &str,
) {
    crate::dav_credentials::seed_dav_token_for_tenancy(store, workspace_id, user_id, username)
        .await;
    let drive = Drive::shared(store, workspace_id, user_id).await;
    let file = drive.empty(&format!("paper-{username}.pdf")).await;
    the_pages_of(store, &file.id, &file.etag, username).await;
    let value_xml = r#"<p0:tag xmlns:p0="urn:test">v1</p0:tag>"#;
    let patched = set_props(store, &file.id, "urn:test", &[("tag", value_xml)]).await;
    patched.expect("dav prop stored");
    let lock = store.create_dav_lock(NewDavLock {
        place: DavLockPlace::Node(&file.id),
        owner_user_id: user_id,
        scope: "exclusive",
        depth: "0",
        owner_xml: None,
        timeout_secs: 600,
        now: 100,
        guard: FREE,
    });
    let lock = lock.await.expect("dav lock stored");
    let is_acquired = matches!(lock, DavLockOutcome::Acquired { .. });
    assert!(is_acquired, "seed dav lock must be acquired");

    common::works_in(store, workspace_id, user_id).await;
    let visibility = LibraryVisibility::Workspace(workspace_id.to_owned());
    let paper = UpsertLibraryItem {
        title: Some(format!("Paper by {username}")),
        ..item(user_id, "ABCD2345", visibility, Some(&file.id))
    };
    let stored = store.upsert_library_item(&paper).await;
    stored.expect("library item stored");
    a_card_citing(store, workspace_id, user_id).await;
    crate::library_sync::seed_for_tenancy(store, user_id).await;
}

/// Stores the properties, each a name and its element, in one patch.
async fn set_props(
    store: &Store,
    node_id: &str,
    namespace: &str,
    props: &[(&str, &str)],
) -> Result<(), StoreError> {
    let props: Vec<DavPropOp<'_>> = props
        .iter()
        .map(|&(local_name, value_xml)| DavPropOp::Set {
            namespace,
            local_name,
            value_xml,
        })
        .collect();
    let live = DavLivePropPatch::default();
    let patched = store.proppatch_dav_node(node_id, &props, live, &FREE).await;
    patched.map(drop)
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
    let mut card = new_block(&board.id, "", BlockType::Card);
    common::insert_blocks(store, std::slice::from_mut(&mut card), user_id).await;
    let citation = NewPaperCitation {
        container_id: &board.id,
        block_id: &card.id,
        item_ref: Some((user_id, ZoteroLibraryId::User(1), &key)),
        dav_node_id: None,
        page_number: Some(1),
        quote: Some("핵심 인용 문장"),
        actor_id: user_id,
        workspace_id,
        actor_role: WorkspaceRole::Member,
    };
    let cited = store.create_paper_citation(&citation).await;
    cited.expect("paper citation");
}

/// Stores the object of an upload, still to be committed: its blob and its reservation.
async fn written(store: &Store, size: i64) -> (String, String) {
    let blob_id = new_id();
    let marked = store
        .mark_writing(&BlobKey::for_id(&blob_id), 999_999)
        .await;
    marked.expect("the object is being written");
    let reserved = store.reserve_storage(size, 1_000_000, 999_999).await;
    (blob_id, reserved.expect("the bytes are reserved").id)
}

#[tokio::test]
async fn dav_tree_dedup_copy_move_delete_and_reconciliation() {
    let test = common::setup().await;
    let user = common::user(&test, "dav_owner").await;
    let drive = Drive::personal(&test, &user).await;

    // A file of no bytes has a blob and no object; an upload replaces it in place.
    let empty = drive.empty("report.pdf").await;
    let empty_blob = empty.blob_id.expect("the empty blob");
    drive.holds(&empty_blob, Some(1), 0, "0-byte put").await;
    let content = Sha256Digest::from([0x11; 32]);
    let (blob, reservation) = written(&test, 4096).await;
    let put = test.commit_dav_uploaded_blob(CommitDavUploaded {
        parent_id: &drive.at,
        name: "report.pdf",
        content_type: "application/pdf",
        actor_id: &user,
        mtime: Some(1_700_000_000_000),
        new_blob_id: &blob,
        sha256: content,
        size: 4096,
        reservation_id: &reservation,
        cap: 100_000,
        complete_upload: None,
        guard: FREE,
    });
    let put = put.await.expect("full put");
    assert!(!put.created, "replaced existing 0-byte resource");
    assert_eq!(put.zeroed_blob_paths, [""; 0], "no object to doom");
    drive.holds(&empty_blob, None, 4096, "the upload").await;
    drive.holds(&blob, Some(1), 4096, "the upload").await;
    let report = put.node.id;

    // Content that is stored already is named again, and counted again.
    let (_, reservation) = written(&test, 4096).await;
    let hit = test.commit_dav_short_blob_hit(CommitDavShortHit {
        parent_id: &drive.at,
        name: "duplicate.pdf",
        content_type: "application/pdf",
        actor_id: &user,
        mtime: None,
        sha256: content,
        size: 4096,
        reservation_id: &reservation,
        cap: 100_000,
        complete_upload: None,
        guard: FREE,
    });
    let hit = hit.await.expect("asked").expect("dedup hit");
    assert_eq!(hit.node.blob_id.as_ref(), Some(&blob));
    drive.holds(&blob, Some(2), 8192, "the duplicate").await;
    let archive = drive.folder("archive").await;
    let copied = archive.copy(&report, "copy.pdf", Over::Nothing).await;
    assert_eq!(copied.blob_id.as_ref(), Some(&blob));
    drive.holds(&blob, Some(3), 12_288, "the copy").await;
    let drift = test.recompute_all_org_storage().await.expect("reconciled");
    assert_eq!(drift.total_abs_drift_bytes, 0, "drift: {drift:?}");

    // The replaced file goes to the Trash, as a DELETE sends it: its reference and its
    // bytes stay until it is purged.
    drive.move_over(&copied.id, "duplicate.pdf").await;
    let target = DavTrashTarget::Personal(&user);
    let trashed = test.list_deleted_dav_nodes(target, None).await;
    let trashed = trashed.expect("the Trash");
    let [replaced] = &trashed[..] else {
        panic!("the replaced duplicate is in the trash: {trashed:?}");
    };
    assert_eq!(
        (&*replaced.name, &replaced.id),
        ("duplicate.pdf", &hit.node.id)
    );
    drive.holds(&blob, Some(3), 12_288, "the move").await;
    for file in [&report, &copied.id] {
        drive.trash(file).await;
        drive.holds(&blob, Some(3), 12_288, "a soft-delete").await;
    }
    for (file, left) in [(&replaced.id, 2), (&report, 1)] {
        assert_eq!(drive.purge(file).await, [""; 0], "it is held still");
        let bytes = left * 4096;
        drive.holds(&blob, Some(left), bytes, "a purge").await;
    }
    let zeroed = drive.purge(&copied.id).await;
    assert_eq!(zeroed, [BlobKey::for_id(&blob)], "last purge dooms blob");
    drive.holds(&blob, None, 0, "the last purge").await;
}

#[tokio::test]
async fn dav_props_enforce_64k_per_node_atomically() {
    let test = common::setup().await;
    let user = common::user(&test, "prop_owner").await;
    let node = Drive::personal(&test, &user)
        .await
        .empty("doc.txt")
        .await
        .id;
    // 4 properties of 15 KiB = 60 KiB fits; adding a 5th (75 KiB > 64 KiB) fails atomically.
    let payload = "x".repeat(15 * 1024);
    let names = ["k0", "k1", "k2", "k3", "k4"];
    let values = names.map(|name| format!(r#"<p0:{name} xmlns:p0="urn:p">{payload}</p0:{name}>"#));
    let props: Vec<(&str, &str)> = names
        .into_iter()
        .zip(values.iter().map(|xml| &**xml))
        .collect();
    let fits = set_props(&test, &node, "urn:p", &props[..4]).await;
    fits.expect("60 KiB fits");
    let small = ("small", r#"<p0:small xmlns:p0="urn:p">ok</p0:small>"#);
    let over = set_props(&test, &node, "urn:p", &[small, props[4]]).await;
    let is_too_large = matches!(
        over,
        Err(StoreError::DavPropsTooLarge {
            limit: DAV_MAX_PROPS_BYTES_PER_NODE
        })
    );
    assert!(is_too_large, "over 64 KiB: {over:?}");
    let listed = test.list_dav_props_for_nodes(&[&node]).await;
    let listed = listed.expect("listed");
    assert_eq!(listed[&node].len(), 4, "atomic rollback left `small` unset");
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

/// Asserts that the store refuses the item's input.
async fn invalid_item(store: &Store, item: &UpsertLibraryItem, what: &str) {
    let refused = store.upsert_library_item(item).await;
    let is_refused = matches!(refused, Err(StoreError::InvalidInput(_)));
    assert!(is_refused, "{what}: {refused:?}");
}

#[tokio::test]
async fn library_items_upsert_read_visibility_and_finder_quarantine() {
    let test = common::setup().await;
    let (org_id, ws_id) = common::organization(&test, "lib-org").await;
    let store = test.for_org(&org_id).expect("org store");
    let alice = common::user(&store, "alice_lib").await;
    let drive = Drive::personal(&store, &alice).await;
    let paper = drive.empty("paper.pdf").await;
    assert!(!paper.is_metadata_hidden, "normal pdf is visible");
    let of_alice = |visibility, file: Option<&str>| item(&alice, "ZOTR2026", visibility, file);
    let owner = LibraryVisibility::Owner;
    for name in ["._paper.pdf", ".DS_Store"] {
        let chatter = drive.empty(name).await;
        assert!(chatter.is_metadata_hidden, "{name} is quarantined");
        let backed = of_alice(owner.clone(), Some(&chatter.id));
        invalid_item(&store, &backed, name).await;
    }
    let alone = of_alice(owner.clone(), Some(&paper.id));
    let created = store.upsert_library_item(&alone).await;
    assert_eq!(created.expect("owner item").visibility, owner);
    let listed = async || {
        let listed = store.list_library_items_in_workspace(&ws_id).await;
        listed.expect("the workspace's items")
    };
    assert_eq!(listed().await, [], "it is the owner's alone");

    // Shared with a workspace, the file must be of the workspace's drive, and the owner
    // a member of it.
    let elsewhere = LibraryVisibility::Workspace(common::workspace(&store).await);
    let refused = store.upsert_library_item(&of_alice(elsewhere, None)).await;
    let is_refused = matches!(refused, Err(StoreError::NotFound(_)));
    assert!(is_refused, "no member of the workspace: {refused:?}");
    let shared = LibraryVisibility::Workspace(ws_id.clone());
    common::works_in(&store, &ws_id, &alice).await;
    let backed = of_alice(shared.clone(), Some(&paper.id));
    invalid_item(&store, &backed, "a personal file never backs a shared item").await;
    let drive = Drive::shared(&store, &ws_id, &alice).await;
    let file = drive.empty("shared.pdf").await;
    let retitled = UpsertLibraryItem {
        title: Some("Updated Title".to_owned()),
        ..of_alice(shared, Some(&file.id))
    };
    let updated = store.upsert_library_item(&retitled).await;
    let updated = updated.expect("shared item");
    assert_eq!(updated.title.as_deref(), Some("Updated Title"));
    let read = store.get_library_item(&alice, retitled.library_id, &retitled.item_key);
    let read = read.await.expect("read").expect("exists");
    assert_eq!(read, updated);
    assert_eq!(listed().await, [updated]);
}

/// The key of an item names its library too: one key in two libraries is two items.
/// A field past its limit is refused.
#[tokio::test]
async fn library_items_are_keyed_by_library_and_bounded() {
    let test = common::setup().await;
    let alice = common::user(&test, "alice_keys").await;
    let owned = |key| item(&alice, key, LibraryVisibility::Owner, None);
    let group = UpsertLibraryItem {
        library_id: ZoteroLibraryId::Group(4711),
        ..owned("SAME0001")
    };
    for item in [owned("SAME0001"), group] {
        let stored = test.upsert_library_item(&item).await;
        stored.expect("an item of one of two libraries");
    }
    let items = test.list_library_items_by_owner(&alice).await;
    assert_eq!(items.expect("listed").len(), 2);

    let long = UpsertLibraryItem {
        title: Some("t".repeat(2001)),
        ..owned("LONG0001")
    };
    invalid_item(&test, &long, "title too long").await;
    let nobody = LibraryAuthor {
        family: None,
        given: None,
        literal: None,
    };
    let many = UpsertLibraryItem {
        authors: Some(vec![nobody; 501]),
        ..owned("MANY0001")
    };
    invalid_item(&test, &many, "too many authors").await;
}

/// A file that leaves the item's space, or is renamed to Finder metadata, backs the item
/// no more: the item stays, and names no file.
#[tokio::test]
async fn a_file_that_leaves_its_items_space_lets_go_of_them() {
    let test = common::setup().await;
    let alice = common::user(&test, "alice_links").await;
    let ws_id = &test.workspace_id;
    common::works_in(&test, ws_id, &alice).await;
    let shared = Drive::shared(&test, ws_id, &alice).await;
    let personal = Drive::personal(&test, &alice).await;
    let mine = personal.empty("mine.pdf").await.id;
    let theirs = shared.empty("theirs.pdf").await.id;
    let of_workspace = LibraryVisibility::Workspace(ws_id.clone());
    // Moved into the workspace's drive, and renamed to AppleDouble in place.
    for (key, visibility, file, name) in [
        ("MINE0001", LibraryVisibility::Owner, &mine, "mine.pdf"),
        ("OURS0001", of_workspace, &theirs, "._theirs.pdf"),
    ] {
        let linked = item(&alice, key, visibility, Some(file));
        let linked = test.upsert_library_item(&linked).await;
        linked.expect("linked item");
        let moved = test.move_dav_subtree(moving(file, &shared.at, name)).await;
        done(moved, Over::Nothing);
    }
    let items = test.list_library_items_by_owner(&alice).await;
    let files = items.expect("listed").into_iter();
    let files: Vec<Option<String>> = files.map(|item| item.dav_node_id).collect();
    assert_eq!(files, [None, None], "the items stay, and name no file");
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
    let (new_blob_id, reservation_id) = written(store, size).await;
    let put = store.commit_dav_uploaded_blob(CommitDavUploaded {
        parent_id,
        name,
        content_type: "application/pdf",
        actor_id: user_id,
        mtime: None,
        new_blob_id: &new_blob_id,
        sha256: sha,
        size,
        reservation_id: &reservation_id,
        cap: 1_000_000,
        complete_upload: None,
        guard: FREE,
    });
    let node = put.await.expect("upload").node;
    (node.id, node.blob_id.expect("blob"))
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
    let made = store.create_dav_collection(parent_id, name, user_id, None, &[], &FREE);
    made.await.expect("mkcol").id
}

/// Whether the object of the blob waits to be deleted.
async fn is_doomed(store: &Store, blob_id: &str) -> bool {
    let objects = store.loose_objects().await.expect("listed");
    let path = BlobKey::for_id(blob_id);
    let mut doomed = objects.iter().filter(|one| one.state == LooseState::Doomed);
    doomed.any(|one| one.path == path)
}

pub(crate) async fn used_bytes(store: &Store) -> i64 {
    let counters = store.org_storage_counters().await;
    counters.expect("counters").used_bytes
}

/// Every name that starts with a dot is a file of its own, as Git, Obsidian and Finder
/// keep them; only `._*` and `.DS_Store` are Finder's chatter, hidden.
#[tokio::test]
async fn dotfiles_are_files_and_only_finder_chatter_is_hidden() {
    let test = common::setup().await;
    let user = common::user(&test, "dotfiles").await;
    let drive = Drive::personal(&test, &user).await;
    for name in [".gitignore", ".env", ".Trashes", ".a", ".localized"] {
        let node = drive.empty(name).await;
        assert!(!node.is_metadata_hidden, "{name} is a file of its own");
    }
    let vault = test.create_dav_collection(&drive.at, ".obsidian", &user, None, &[], &FREE);
    let vault = vault.await.expect("a dot collection");
    assert!(!vault.is_metadata_hidden);
    let chatter = drive.empty("._notes.md").await;
    assert!(chatter.is_metadata_hidden);
    for (name, is_hidden) in [(".notes.md", false), ("._notes.md", true)] {
        let renamed = moving(&chatter.id, &drive.at, name);
        let renamed = done(test.move_dav_subtree(renamed).await, Over::Nothing);
        assert_eq!(renamed.is_metadata_hidden, is_hidden, "{name}");
    }
}

/// A member who leaves takes along what they had of WebDAV in the organization: their
/// personal drive (its blobs let go of, their objects doomed, their bytes given back),
/// their device tokens, their locks and their library.
#[tokio::test]
async fn a_member_who_leaves_takes_their_drive_and_device_tokens_along() {
    let test = common::setup().await;
    let keeper = common::user(&test, "drive_keeper").await;
    let leaver = common::user(&test, "drive_leaver").await;
    let password = "$argon2id$v=19$m=19456,t=2,p=1$test$test";
    let password = format!("UPDATE users SET password_hash = '{password}' WHERE id = '{leaver}'");
    assert_eq!(run(&test.system(), password).await, 1);
    let admin = "UPDATE organization_members SET role = 'admin'";
    let admin = format!("{admin} WHERE user_id = '{keeper}'");
    assert_eq!(run(&test, admin).await, 1);
    seed_for_tenancy(&test, &test.workspace_id, &leaver, "drive_leaver").await;
    let drive = Drive::personal(&test, &leaver).await;
    let thesis = drive.folder("thesis").await;
    let (_, blob) = thesis.upload("draft.pdf", 0x33, 4096).await;

    let departure = test.leave_organization(&leaver).await.expect("leave");
    assert!(matches!(departure, Departure::Left(_)), "{departure:?}");
    drive.holds(&blob, None, 0, "they left").await;
    assert!(is_doomed(&test, &blob).await);
    for (table, column) in [
        ("dav_nodes", "owner_id"),
        ("dav_tokens", "user_id"),
        ("dav_locks", "owner_user_id"),
        ("library_items", "owner_id"),
    ] {
        let left = format!("SELECT count(*)::text FROM {table} WHERE {column} = '{leaver}'");
        assert_eq!(read(&test, left).await, ["0"], "{table}");
    }
    // A request that began before they left makes them no drive after it is gone.
    let again = test.ensure_personal_root(&leaver).await;
    assert!(matches!(again, Err(StoreError::NotFound(_))), "{again:?}");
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
        assert_eq!(run(&test, statement).await, 1);
    }
    let workspace = Workspace {
        id: new_id(),
        title: "Doomed".to_owned(),
        ..Workspace::default()
    };
    let created = test.create_named_workspace(&workspace, &admin).await;
    created.expect("workspace");
    common::works_in(&test, &workspace.id, &admin).await;
    let drive = Drive::shared(&test, &workspace.id, &admin).await;
    let data = drive.folder("data").await;
    let (_, blob) = data.upload("a.bin", 0x44, 4096).await;
    drive.upload("b.bin", 0x44, 4096).await;
    drive.holds(&blob, Some(2), 8192, "two uploads").await;

    let trashed = test.trash_workspace(&workspace.id, &admin).await;
    assert_eq!(trashed.expect("trashed"), WorkspaceTrashing::Done);
    let purged = test.purge_workspace(&workspace.id, i64::MAX).await;
    purged.expect("purged");
    drive.holds(&blob, None, 0, "the purge").await;
    assert!(is_doomed(&test, &blob).await);
}
