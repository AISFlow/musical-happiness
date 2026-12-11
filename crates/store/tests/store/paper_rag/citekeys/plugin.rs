//! The keys of the items the Zotero plugin's sync writes (25C) under one citekey per
//! workspace (28A), as merge train 8 put them together: a batch never fails because a key
//! it brings is taken, the item gets the next free one and the answer says so, or, where
//! none is free, names the item; and the batch holds its rows before the turns of keys, as
//! a share does, so that the two at once never deadlock (`40P01`).

use fvoci_model::dav::library_item::{LibraryVisibility, ZoteroItemKey, ZoteroLibraryId};
use fvoci_model::dav::library_sync::{LibrarySyncBatch, SyncLibraryItemInput, ZoteroVersion};
use fvoci_model::paper::PaperVisibilityKind;
use fvoci_model::paper::citekey::Citekey;
use serde_json::json;

use super::{CAP, attention, key_of, share};
use crate::common;

/// The plugin's item `key` at `version`, of the paper every item of `citekeys` shares.
fn synced(key: &str, version: i64, citekey: Option<&str>) -> SyncLibraryItemInput {
    let item = attention("", key, citekey);
    SyncLibraryItemInput {
        item_key: item.item_key,
        item_version: ZoteroVersion::try_from(version).expect("a version"),
        attachment_key: None,
        title: item.title,
        authors: item.authors,
        year: item.year,
        doi: None,
        venue: None,
        citekey: item.citekey,
        collections: Vec::new(),
        tags: Vec::new(),
    }
}

fn batch(items: Vec<SyncLibraryItemInput>) -> LibrarySyncBatch {
    LibrarySyncBatch {
        library_id: ZoteroLibraryId::User(1),
        cursor_version: None,
        items,
        annotations: Vec::new(),
        deleted_item_keys: Vec::new(),
        deleted_annotation_keys: Vec::new(),
    }
}

/// The key `owner`'s item `key` has.
async fn stored_key(test: &common::TestStore, owner: &str, key: &str) -> Option<String> {
    let item = test
        .get_library_item(
            owner,
            ZoteroLibraryId::User(1),
            &ZoteroItemKey::parse(key).expect("an item key"),
        )
        .await
        .expect("read");
    item.expect("the item is there").citekey
}

#[tokio::test]
async fn a_batch_whose_keys_are_taken_gives_the_next_and_says_so() {
    let test = common::setup().await;
    let alice = common::user(&test, "alice_plugin").await;
    let bob = common::user(&test, "bob_plugin").await;
    common::works_in(&test, &test.workspace_id, &alice).await;
    common::works_in(&test, &test.workspace_id, &bob).await;
    let own = attention(&alice, "OWNA2345", None);
    assert_eq!(key_of(&test, &own).await, "vaswani2017attention");
    for (key, citekey) in [("HISB2345", "kim2026costs"), ("HISC2345", "lee2025graphs")] {
        let his = attention(&bob, key, Some(citekey));
        key_of(&test, &his).await;
        assert_eq!(share(&test, &bob, &his.item_key).await, []);
    }

    let first = batch(vec![
        synced("PLGA2345", 1, Some("Vaswani2017Attention")),
        synced("PLGB2345", 1, Some("not a key!")),
        synced("PLGC2345", 1, None),
        synced("PLGD2345", 1, Some("kim2026costs")),
    ]);
    let synced_once = test
        .apply_library_sync_batch(&alice, &first)
        .await
        .expect("no key fails the batch");
    assert_eq!(synced_once.upserted_items, 4);
    let told: Vec<(String, String, String)> = synced_once
        .rekeyed
        .into_iter()
        .map(|item| (item.item_key, item.from, item.to))
        .collect();
    assert_eq!(
        told,
        [
            (
                "PLGA2345".to_owned(),
                "Vaswani2017Attention".to_owned(),
                "Vaswani2017Attention-b".to_owned()
            ),
            (
                "PLGB2345".to_owned(),
                "not a key!".to_owned(),
                "vaswani2017attention-c".to_owned()
            ),
            (
                "PLGD2345".to_owned(),
                "kim2026costs".to_owned(),
                "kim2026costs-b".to_owned()
            ),
        ],
        "a key of her own taken, one that is no key, and one shared where she works"
    );
    assert_eq!(
        stored_key(&test, &alice, "PLGC2345").await.as_deref(),
        Some("vaswani2017attention-d"),
        "an item that brings none is given one of its metadata"
    );

    // Shared into the workspace, then brought a key Bob's item shared there has: the next.
    let plugin_d = (
        ZoteroLibraryId::User(1),
        ZoteroItemKey::parse("PLGD2345").expect("key"),
    );
    let shared = test
        .batch_set_library_visibility(
            &alice,
            &test.workspace_id,
            &[plugin_d],
            PaperVisibilityKind::Workspace,
            CAP,
        )
        .await
        .expect("shared");
    assert_eq!(shared.rekeyed, [], "kim2026costs-b is free there");
    let again = batch(vec![synced("PLGD2345", 2, Some("lee2025graphs"))]);
    let again = test
        .apply_library_sync_batch(&alice, &again)
        .await
        .expect("the batch again");
    let told: Vec<(String, String)> = again
        .rekeyed
        .into_iter()
        .map(|item| (item.from, item.to))
        .collect();
    assert_eq!(
        told,
        [("lee2025graphs".to_owned(), "lee2025graphs-b".to_owned())]
    );
    let unique = test
        .texts_unchecked(&format!(
            "SELECT lower(citekey) FROM library_items WHERE visibility = 'workspace' \
             AND workspace_id = '{}' ORDER BY 1",
            test.workspace_id
        ))
        .await
        .expect("the keys");
    assert_eq!(unique, ["kim2026costs", "lee2025graphs", "lee2025graphs-b"]);
    test.teardown().await;
}

/// The plugin writes an item while its owner shares it, and the item's own upsert runs
/// beside a share too: every write of items holds the rows before the turns of keys.
#[tokio::test]
async fn a_batch_and_a_share_of_the_same_item_at_once_both_go_through() {
    let test = common::setup().await;
    let carol = common::user(&test, "carol_plugin").await;
    common::works_in(&test, &test.workspace_id, &carol).await;
    let keys = [(
        ZoteroLibraryId::User(1),
        ZoteroItemKey::parse("RACE2345").expect("key"),
    )];
    test.apply_library_sync_batch(&carol, &batch(vec![synced("RACE2345", 1, None)]))
        .await
        .expect("synced");
    for round in 0..8_i64 {
        let target = if round % 2 == 0 {
            PaperVisibilityKind::Workspace
        } else {
            PaperVisibilityKind::Owner
        };
        let brought = format!("race{round}");
        let synced_batch = batch(vec![synced("RACE2345", round + 2, Some(&brought))]);
        let (synced, shared) = futures_util::future::join(
            test.apply_library_sync_batch(&carol, &synced_batch),
            test.batch_set_library_visibility(&carol, &test.workspace_id, &keys, target, CAP),
        )
        .await;
        synced.unwrap_or_else(|error| panic!("round {round}: the batch: {error}"));
        shared.unwrap_or_else(|error| panic!("round {round}: the share: {error}"));
        let mut own = attention(&carol, "RACE2345", Some(&brought));
        own.visibility = match target {
            PaperVisibilityKind::Workspace => {
                LibraryVisibility::Workspace(test.workspace_id.clone())
            }
            PaperVisibilityKind::Owner => LibraryVisibility::Owner,
        };
        let target = match target {
            PaperVisibilityKind::Workspace => PaperVisibilityKind::Owner,
            PaperVisibilityKind::Owner => PaperVisibilityKind::Workspace,
        };
        let (upserted, shared) = futures_util::future::join(
            test.upsert_library_item(&own),
            test.batch_set_library_visibility(&carol, &test.workspace_id, &keys, target, CAP),
        )
        .await;
        upserted.unwrap_or_else(|error| panic!("round {round}: the upsert: {error}"));
        shared.unwrap_or_else(|error| panic!("round {round}: the share back: {error}"));
    }
    assert_eq!(
        stored_key(&test, &carol, "RACE2345").await.as_deref(),
        Some("race7")
    );
    test.teardown().await;
}

/// Where every key like the one an item wants is taken among its owner's own (the key,
/// then `-b` to `-zz`), the batch is applied all the same and its answer names the item,
/// as the plugin reads it: a new item has no key, one that had a key keeps it. An item
/// keyed as it asked is not named.
#[tokio::test]
async fn a_batch_names_the_items_no_key_could_be_settled_for() {
    let test = common::setup().await;
    let alice = common::user(&test, "alice_unsettled").await;
    let wanted: Citekey = "kim2026deep".parse().expect("a key");
    let candidates: Vec<String> = (0..)
        .map_while(|attempt| wanted.candidate(attempt))
        .map(|key| key.as_str().to_owned())
        .collect();
    assert_eq!(
        candidates.len(),
        702,
        "the key, then -b to -z and -aa to -zz"
    );
    let rows: Vec<String> = candidates
        .iter()
        .enumerate()
        .map(|(n, key)| format!("('{alice}', 'users/1', 'TK{n:06}', '{key}', now(), now())"))
        .collect();
    test.execute_unchecked(&format!(
        "INSERT INTO library_items \
         (owner_id, library_id, item_key, citekey, created_at, updated_at) VALUES {}",
        rows.join(", ")
    ))
    .await
    .expect("every candidate is taken");
    let own = batch(vec![synced("OLDK2345", 1, Some("lee2025own"))]);
    test.apply_library_sync_batch(&alice, &own)
        .await
        .expect("keyed");

    let taken = batch(vec![
        synced("NEWK2345", 1, Some("kim2026deep")),
        synced("OLDK2345", 2, Some("kim2026deep")),
        synced("FINE2345", 1, Some("park2024fine")),
    ]);
    let answer = test
        .apply_library_sync_batch(&alice, &taken)
        .await
        .expect("applied all the same");
    assert_eq!(answer.upserted_items, 3);
    let wire = serde_json::to_value(&answer).expect("the answer as sent");
    assert_eq!(
        wire["unsettled"],
        json!([
            {"libraryId": "users/1", "itemKey": "NEWK2345", "wanted": "kim2026deep"},
            {"libraryId": "users/1", "itemKey": "OLDK2345", "wanted": "kim2026deep", "kept": "lee2025own"},
        ]),
        "{wire}"
    );
    assert_eq!(wire["rekeyed"], json!([]));
    assert_eq!(stored_key(&test, &alice, "NEWK2345").await, None);
    assert_eq!(
        stored_key(&test, &alice, "OLDK2345").await.as_deref(),
        Some("lee2025own")
    );
    assert_eq!(
        stored_key(&test, &alice, "FINE2345").await.as_deref(),
        Some("park2024fine")
    );
    test.teardown().await;
}
