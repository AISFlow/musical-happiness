//! The citation keys of library items (Wave 28A): a key brought is kept, one generated
//! is the item's for good, a key taken gives the next of `-b`, `-c`…, only what the
//! member sees takes a key, and members writing at once are given keys one at a time.

use std::collections::BTreeSet;

use fvoci_model::dav::library_item::{
    LibraryAuthor, LibraryVisibility, UpsertLibraryItem, ZoteroItemKey, ZoteroLibraryId,
};
use fvoci_model::paper::PaperVisibilityKind;

use crate::common;

const CAP: i64 = 100 * 1024 * 1024;

/// An item of `owner` with the metadata of one paper, which every item here shares.
fn attention(owner: &str, key: &str, citekey: Option<&str>) -> UpsertLibraryItem {
    UpsertLibraryItem {
        owner_id: owner.to_owned(),
        library_id: ZoteroLibraryId::User(1),
        item_key: ZoteroItemKey::parse(key).expect("an item key"),
        visibility: LibraryVisibility::Owner,
        title: Some("Attention Is All You Need".to_owned()),
        authors: Some(vec![LibraryAuthor {
            family: Some("Vaswani".to_owned()),
            given: Some("Ashish".to_owned()),
            literal: None,
        }]),
        year: Some(2017),
        doi: None,
        venue: None,
        citekey: citekey.map(str::to_owned),
        dav_node_id: None,
    }
}

async fn key_of(test: &common::TestStore, item: &UpsertLibraryItem) -> String {
    test.upsert_library_item(item)
        .await
        .expect("the item is stored")
        .citekey
        .expect("every item has a key")
}

#[tokio::test]
async fn a_taken_key_is_suffixed_a_kept_one_stays_and_a_given_one_is_kept() {
    let test = common::setup().await;
    let alice = common::user(&test, "alice_keys").await;
    common::works_in(&test, &test.workspace_id, &alice).await;

    let first = attention(&alice, "KEYA2345", None);
    assert_eq!(key_of(&test, &first).await, "vaswani2017attention");
    let second = attention(&alice, "KEYB2345", None);
    assert_eq!(key_of(&test, &second).await, "vaswani2017attention-b");
    // Written again with no key, each keeps its own, so `[@key]` goes on naming it.
    assert_eq!(key_of(&test, &first).await, "vaswani2017attention");
    assert_eq!(key_of(&test, &second).await, "vaswani2017attention-b");
    // A key brought is kept; one that is no key is not, and the item keeps its own.
    let given = attention(&alice, "KEYC2345", Some("Vaswani:Attn+2017"));
    assert_eq!(key_of(&test, &given).await, "Vaswani:Attn+2017");
    let unfit = attention(&alice, "KEYC2345", Some("not a key!"));
    assert_eq!(key_of(&test, &unfit).await, "Vaswani:Attn+2017");
    // Another case of a key taken is the same key.
    let cased = attention(&alice, "KEYD2345", Some("VASWANI2017ATTENTION"));
    assert_eq!(key_of(&test, &cased).await, "VASWANI2017ATTENTION-c");
    test.teardown().await;
}

#[tokio::test]
async fn only_the_items_a_member_sees_take_a_key() {
    let test = common::setup().await;
    let alice = common::user(&test, "alice_seen").await;
    let bob = common::user(&test, "bob_seen").await;
    common::works_in(&test, &test.workspace_id, &alice).await;
    common::works_in(&test, &test.workspace_id, &bob).await;

    let hers = attention(&alice, "KEYA2345", None);
    assert_eq!(key_of(&test, &hers).await, "vaswani2017attention");
    // Her private item says nothing to Bob: his takes the key as well.
    let his = attention(&bob, "KEYB2345", None);
    assert_eq!(key_of(&test, &his).await, "vaswani2017attention");

    let keys = [(ZoteroLibraryId::User(1), hers.item_key.clone())];
    test.batch_set_library_visibility(
        &alice,
        &test.workspace_id,
        &keys,
        PaperVisibilityKind::Workspace,
        CAP,
    )
    .await
    .expect("shared");
    // Shared into the workspace, it takes the key of what Bob shares there too.
    let mut shared = attention(&bob, "KEYC2345", None);
    shared.visibility = LibraryVisibility::Workspace(test.workspace_id.clone());
    assert_eq!(key_of(&test, &shared).await, "vaswani2017attention-b");
    test.teardown().await;
}

#[tokio::test]
async fn items_written_at_once_are_given_keys_one_at_a_time() {
    let test = common::setup().await;
    let carol = common::user(&test, "carol_race").await;
    common::works_in(&test, &test.workspace_id, &carol).await;
    let items: Vec<UpsertLibraryItem> = (0..8)
        .map(|at| attention(&carol, &format!("RACE{at}345"), None))
        .collect();
    let written =
        futures_util::future::join_all(items.iter().map(|item| test.upsert_library_item(item)))
            .await;
    let keys: BTreeSet<String> = written
        .into_iter()
        .map(|stored| stored.expect("no write is refused").citekey.expect("a key"))
        .collect();
    let expected: BTreeSet<String> = ["", "-b", "-c", "-d", "-e", "-f", "-g", "-h"]
        .iter()
        .map(|suffix| format!("vaswani2017attention{suffix}"))
        .collect();
    assert_eq!(keys, expected);
    test.teardown().await;
}
