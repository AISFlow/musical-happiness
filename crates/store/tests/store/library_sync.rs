//! The Zotero plugin's sync rows (`library_sync_cursors`, `library_item_sync`,
//! `library_annotations`).

use fvoci_model::dav::library_item::{ZoteroItemKey, ZoteroLibraryId};
use fvoci_model::dav::library_sync::{
    AnnotationColor, AnnotationPosition, AnnotationType, LibraryCollection, LibraryTag,
    SyncAnnotationInput, ZoteroVersion,
};
use fvoci_store::Store;
use fvoci_store::dav::library_sync::UpsertLibraryItemSync;

use crate::common;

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
