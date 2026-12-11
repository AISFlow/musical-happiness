//! The Zotero plugin's sync rows (`library_sync_cursors`, `library_item_sync`,
//! `library_annotations`) and the WebDAV Trash their papers' files go to.

use fvoci_model::Sha256Digest;
use fvoci_model::dav::library_item::{ZoteroItemKey, ZoteroLibraryId};
use fvoci_model::dav::library_sync::{
    AnnotationColor, AnnotationPosition, AnnotationType, LIBRARY_SYNC_MAX_WORKSPACES,
    LibraryCollection, LibrarySyncBatch, LibraryTag, SyncAnnotationInput, SyncLibraryItemInput,
    ZoteroVersion,
};
use fvoci_store::Store;
use fvoci_store::dav::library_sync::UpsertLibraryItemSync;
use fvoci_store::dav::{DavRestoreOutcome, DavTrashTarget};

use crate::common;
use crate::dav::{FREE, mkcol, upload};

/// The Zotero library every row here is of.
const LIBRARY: ZoteroLibraryId = ZoteroLibraryId::User(1);

fn key(text: &str) -> ZoteroItemKey {
    ZoteroItemKey::parse(text).expect("an item key")
}

fn version(number: i64) -> ZoteroVersion {
    ZoteroVersion::try_from(number).expect("a version")
}

/// Seeds a row of each sync table for the paper `ABCD2345` that the WebDAV seed of the
/// tenancy test stored for the user (`crate::dav::seed_for_tenancy`).
pub(crate) async fn seed_for_tenancy(store: &Store, user_id: &str) {
    let (item_key, attachment_key) = (key("ABCD2345"), key("WXYZ6789"));
    store
        .advance_library_sync_cursor(user_id, LIBRARY, version(1))
        .await
        .expect("cursor stored");
    let collections = [LibraryCollection::try_new(key("COLL2345"), "Reading").expect("collection")];
    let tags = [LibraryTag::parse("ml").expect("tag")];
    store
        .upsert_library_item_sync(&UpsertLibraryItemSync {
            owner_id: user_id,
            library_id: LIBRARY,
            item_key: &item_key,
            item_version: version(1),
            attachment_key: Some(&attachment_key),
            collections: &collections,
            tags: &tags,
        })
        .await
        .expect("item sync stored");
    store
        .upsert_library_annotations(user_id, LIBRARY, &[highlight(item_key, attachment_key)])
        .await
        .expect("annotation stored");
}

fn highlight(item_key: ZoteroItemKey, attachment_key: ZoteroItemKey) -> SyncAnnotationInput {
    SyncAnnotationInput {
        item_key,
        annotation_key: key("ANNT2345"),
        attachment_key: Some(attachment_key),
        annotation_type: AnnotationType::Highlight,
        text: Some("Important theorem".to_owned()),
        comment: None,
        color: Some(AnnotationColor::parse("#ffd400").expect("color")),
        page_label: Some("3".to_owned()),
        sort_index: Some("00002|000100|00001".to_owned()),
        position: AnnotationPosition::try_new(2, Vec::new(), None, None).expect("position"),
        item_version: version(1),
    }
}

/// The plugin's batch for the paper `PAPR2345`, whose PDF is the attachment `ATTA2345`,
/// at `at` (the paper's Zotero version and the library's).
fn the_paper_at(at: i64) -> LibrarySyncBatch {
    LibrarySyncBatch {
        library_id: LIBRARY,
        cursor_version: Some(version(at)),
        items: vec![SyncLibraryItemInput {
            item_key: key("PAPR2345"),
            item_version: version(at),
            attachment_key: Some(key("ATTA2345")),
            title: Some("A paper in Zotero".to_owned()),
            authors: None,
            year: Some(2026),
            doi: None,
            venue: None,
            citekey: None,
            collections: Vec::new(),
            tags: Vec::new(),
        }],
        annotations: Vec::new(),
        deleted_item_keys: Vec::new(),
        deleted_annotation_keys: Vec::new(),
    }
}

/// How many WebDAV files the plugin's batch of the paper at `at` found for it.
async fn linked_by_a_batch_at(store: &Store, user_id: &str, at: i64) -> usize {
    let synced = store
        .apply_library_sync_batch(user_id, &the_paper_at(at))
        .await;
    synced.expect("the batch is applied").linked_dav_nodes
}

/// The file the plugin and the web read for the paper `PAPR2345`.
async fn file_of_the_paper(store: &Store, user_id: &str) -> Option<String> {
    let page = store
        .list_synced_library_items(user_id, LIBRARY, 10, None)
        .await;
    let page = page.expect("the synced items");
    let paper = page
        .items
        .iter()
        .find(|item| item.item_key == key("PAPR2345"));
    paper.expect("the paper is synced").dav_node_id.clone()
}

/// The live copies of the paper's PDF in the user's `zotero/` folder.
async fn live_copies(store: &Store, zotero: &str) -> Vec<String> {
    let query = format!(
        "SELECT id::text FROM dav_nodes WHERE parent_id = '{zotero}' \
         AND name = 'ATTA2345.zip' AND deleted_at IS NULL ORDER BY id"
    );
    store
        .texts_unchecked(&query)
        .await
        .expect("the live copies")
}

/// What Zotero's WebDAV `DELETE` of the paper's PDF does: the file goes to the Trash.
/// There the paper reads no file, and the plugin's next batch of the paper finds none,
/// while the paper keeps its link for a restore. Restored, the paper
/// reads the same file again and the next batch finds that one file, so Zotero sees it
/// on the server and nothing is uploaded again. A copy Zotero did upload while the first
/// was in the Trash is the one the paper links, and the trashed one cannot come back
/// beside it under the same name. Purged, a file is gone for good: the paper reads none,
/// a restore finds nothing, and no batch links it again.
#[tokio::test]
async fn a_file_deleted_through_zotero_waits_in_the_trash_and_a_purge_is_final() {
    let test = common::setup().await;
    let user = common::user(&test, "zotero_trash").await;
    let root = test.ensure_personal_root(&user).await.expect("root");
    let zotero = mkcol(&test, &root.id, &user, "zotero").await;
    let pdf = (Sha256Digest::from([0x51; 32]), 2048);
    let (file, _) = upload(&test, &zotero, &user, "ATTA2345.zip", pdf).await;
    assert_eq!(
        linked_by_a_batch_at(&test, &user, 1).await,
        1,
        "the PDF is found"
    );
    assert_eq!(file_of_the_paper(&test, &user).await.as_ref(), Some(&file));

    test.delete_dav_node(&file, &user, &FREE)
        .await
        .expect("Zotero's DELETE");
    let trash = DavTrashTarget::Personal(&user);
    let listed = test.list_deleted_dav_nodes(trash, None).await;
    let listed = listed.expect("the Trash");
    assert!(listed.iter().any(|entry| entry.id == file), "{listed:?}");
    assert_eq!(
        file_of_the_paper(&test, &user).await,
        None,
        "trashed: no file"
    );
    assert_eq!(
        linked_by_a_batch_at(&test, &user, 2).await,
        0,
        "trashed: none found"
    );
    assert_eq!(
        file_of_the_paper(&test, &user).await,
        None,
        "trashed: still none"
    );

    let restored = test.restore_deleted_dav_node(trash, &file).await;
    assert!(
        matches!(restored, Ok(DavRestoreOutcome::Restored(_))),
        "{restored:?}"
    );
    assert_eq!(file_of_the_paper(&test, &user).await.as_ref(), Some(&file));
    assert_eq!(
        linked_by_a_batch_at(&test, &user, 3).await,
        1,
        "restored: found"
    );
    assert_eq!(
        live_copies(&test, &zotero).await,
        std::slice::from_ref(&file),
        "no second copy"
    );

    test.delete_dav_node(&file, &user, &FREE)
        .await
        .expect("Zotero's DELETE again");
    let (copy, _) = upload(&test, &zotero, &user, "ATTA2345.zip", pdf).await;
    assert_eq!(
        linked_by_a_batch_at(&test, &user, 4).await,
        1,
        "the copy is found"
    );
    assert_eq!(file_of_the_paper(&test, &user).await.as_ref(), Some(&copy));
    let beside = test.restore_deleted_dav_node(trash, &file).await;
    assert!(
        matches!(beside, Ok(DavRestoreOutcome::NameConflict)),
        "{beside:?}"
    );
    assert_eq!(
        live_copies(&test, &zotero).await,
        std::slice::from_ref(&copy),
        "one live copy"
    );

    test.delete_dav_node(&copy, &user, &FREE)
        .await
        .expect("Zotero's DELETE of the copy");
    for purged in [&file, &copy] {
        let gone = test.purge_deleted_dav_node(trash, purged).await;
        assert!(
            gone.expect("the purge").is_some(),
            "{purged} was in the Trash"
        );
        let back = test.restore_deleted_dav_node(trash, purged).await;
        assert!(matches!(back, Ok(DavRestoreOutcome::NotFound)), "{back:?}");
    }
    assert_eq!(
        file_of_the_paper(&test, &user).await,
        None,
        "purged: no file"
    );
    assert_eq!(
        linked_by_a_batch_at(&test, &user, 5).await,
        0,
        "purged: none found"
    );
    let links = format!(
        "SELECT count(*)::text FROM library_items WHERE owner_id = '{user}' \
         AND dav_node_id IS NOT NULL"
    );
    let links = test.texts_unchecked(&links).await.expect("the links");
    assert_eq!(links, ["0"], "purged: no link is left");
    test.teardown().await;
}

/// The papers `user`'s search of the library finds for `query`, by their item keys.
async fn found(store: &Store, user: &str, workspace_id: &str, query: &str) -> Vec<String> {
    let hits = crate::paper_rag::search_hits(store, user, workspace_id, query).await;
    hits.into_iter().filter_map(|hit| hit.item_key).collect()
}

/// A paper only the plugin brought is found by its metadata, as one the library wrote
/// is: the batch writes the paper's row of the search with it. What a later batch says
/// of it is what is found, and a batch older than the paper stored changes nothing.
#[tokio::test]
async fn a_paper_only_the_plugin_brought_is_found_by_its_metadata() {
    let test = common::setup().await;
    let user = common::user(&test, "zotero_search").await;
    let ws = test.workspace_id.clone();
    let titled = |at: i64, title: &str| {
        let mut batch = the_paper_at(at);
        batch.items[0].title = Some(title.to_owned());
        batch
    };
    let first = titled(1, "Quantum annealing of sparse graphs");
    test.apply_library_sync_batch(&user, &first)
        .await
        .expect("synced");
    let paper = vec!["PAPR2345".to_owned()];
    assert_eq!(found(&test, &user, &ws, "annealing").await, paper);

    let renamed = titled(2, "Graph colouring by tabu search");
    test.apply_library_sync_batch(&user, &renamed)
        .await
        .expect("synced again");
    assert_eq!(found(&test, &user, &ws, "tabu").await, paper);
    assert_eq!(
        found(&test, &user, &ws, "annealing").await,
        Vec::<String>::new()
    );

    test.apply_library_sync_batch(&user, &first)
        .await
        .expect("an older batch");
    assert_eq!(
        found(&test, &user, &ws, "tabu").await,
        paper,
        "the older batch wrote nothing"
    );
    test.teardown().await;
}

/// A paper of the plugin's is found by the key it has once the batch settled it, not by
/// what it brought: one that brought none is given one of its metadata, found by it.
#[tokio::test]
async fn a_synced_paper_is_found_by_the_key_the_batch_gave_it() {
    let test = common::setup().await;
    let user = common::user(&test, "zotero_keys").await;
    let ws = test.workspace_id.clone();
    test.apply_library_sync_batch(&user, &the_paper_at(1))
        .await
        .expect("synced");
    let given = test
        .system()
        .texts_unchecked("SELECT citekey FROM library_items WHERE item_key = 'PAPR2345'")
        .await
        .expect("read")
        .pop()
        .expect("the paper is given a key");
    assert_eq!(
        found(&test, &user, &ws, &given).await,
        ["PAPR2345"],
        "found by the key {given}"
    );
    test.teardown().await;
}

/// A member who leaves takes the plugin's rows along: the cursors, and through their
/// papers the items' sync state and the annotations.
#[tokio::test]
async fn a_member_who_leaves_takes_the_plugins_rows_along() {
    let test = common::setup().await;
    let keeper = common::user(&test, "sync_keeper").await;
    let leaver = common::user(&test, "sync_leaver").await;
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
    crate::dav::seed_for_tenancy(&test, &test.workspace_id, &leaver, "sync_leaver").await;

    test.leave_organization(&leaver).await.expect("leave");
    for table in [
        "library_sync_cursors",
        "library_item_sync",
        "library_annotations",
    ] {
        let count = format!("SELECT count(*)::text FROM {table} WHERE owner_id = '{leaver}'");
        let left = test.texts_unchecked(&count).await.expect("counted");
        assert_eq!(left, ["0"], "{table}");
    }
    test.teardown().await;
}

/// The plugin is offered at most [`LIBRARY_SYNC_MAX_WORKSPACES`] workspaces to sync
/// into, the newest of its owner's, so that one just made is among them: the oldest past
/// the bound are left out, and a token pinned to one of them still finds it.
#[tokio::test]
async fn the_plugin_is_offered_no_more_workspaces_than_the_bound() {
    let test = common::setup().await;
    let ann = common::user(&test, "ann").await;
    let mut made = Vec::new();
    for _ in 0..=LIBRARY_SYNC_MAX_WORKSPACES {
        made.push(common::workspace_of(&test, &[&ann]).await);
    }

    let offered: Vec<String> = test
        .list_library_sync_workspaces(&ann, None)
        .await
        .expect("listed")
        .into_iter()
        .map(|workspace| workspace.id)
        .collect();
    assert_eq!(offered.len(), LIBRARY_SYNC_MAX_WORKSPACES);
    let (oldest, newest) = (&made[0], made.last().expect("made"));
    assert_eq!(offered.first(), Some(newest), "the newest first");
    assert!(
        !offered.contains(oldest),
        "the oldest past the bound left out"
    );
    let pinned = test
        .list_library_sync_workspaces(&ann, Some(oldest))
        .await
        .expect("listed");
    assert_eq!(
        pinned
            .iter()
            .map(|workspace| &workspace.id)
            .collect::<Vec<_>>(),
        [oldest],
        "a token pinned to one left out still finds it"
    );
    test.teardown().await;
}
