//! The citation keys of library items (Wave 28A): a key brought is kept, one generated
//! is the item's for good, a key taken gives the next of `-b`, `-c`…, only what the
//! member sees takes a key, and members writing at once are given keys one at a time;
//! the items shared into one workspace differ in their keys, settled as they are shared
//! (the 28A R1 review), so that a citation names one paper for everyone who reads it.

use std::collections::BTreeSet;

use fvoci_model::dav::library_item::{
    LibraryAuthor, LibraryVisibility, UpsertLibraryItem, ZoteroItemKey, ZoteroLibraryId,
};
use fvoci_model::paper::citekey::Citekey;
use fvoci_model::paper::{CitekeyOrigin, PaperVisibilityKind, ParsedBibEntry};

use crate::common;

mod plugin;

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

/// Shares `owner`'s item `key` into the store's workspace: the keys it was given anew.
async fn share(
    test: &common::TestStore,
    owner: &str,
    key: &ZoteroItemKey,
) -> Vec<(String, String)> {
    let keys = [(ZoteroLibraryId::User(1), key.clone())];
    let shared = test
        .batch_set_library_visibility(
            owner,
            &test.workspace_id,
            &keys,
            PaperVisibilityKind::Workspace,
            CAP,
        )
        .await
        .expect("shared");
    shared
        .rekeyed
        .into_iter()
        .map(|item| (item.from, item.to))
        .collect()
}

/// Who `key` names for `reader` in the store's workspace: the item's owner and its key.
async fn named(test: &common::TestStore, reader: &str, key: &str) -> Option<(String, String)> {
    let key: Citekey = key.parse().expect("a key");
    let rows = test
        .resolve_citekeys(reader, &test.workspace_id, &[key])
        .await
        .expect("resolved");
    rows.into_iter()
        .next()
        .map(|row| (row.item.owner_id, row.item.item_key.as_str().to_owned()))
}

#[tokio::test]
async fn a_share_whose_key_is_taken_in_the_workspace_is_given_the_next_and_says_so() {
    let test = common::setup().await;
    let alice = common::user(&test, "alice_share").await;
    let bob = common::user(&test, "bob_share").await;
    common::works_in(&test, &test.workspace_id, &alice).await;
    common::works_in(&test, &test.workspace_id, &bob).await;
    let hers = attention(&alice, "KEYA2345", None);
    let his = attention(&bob, "KEYB2345", None);
    assert_eq!(key_of(&test, &hers).await, "vaswani2017attention");
    assert_eq!(key_of(&test, &his).await, "vaswani2017attention");
    assert_eq!(share(&test, &alice, &hers.item_key).await, []);
    let alices = Some((alice.clone(), "KEYA2345".to_owned()));
    // A page of the workspace cites it now: what Bob shares after renames nothing of it.
    assert_eq!(named(&test, &bob, "vaswani2017attention").await, alices);

    let rekeyed = share(&test, &bob, &his.item_key).await;
    assert_eq!(
        rekeyed,
        [(
            "vaswani2017attention".to_owned(),
            "vaswani2017attention-b".to_owned()
        )]
    );
    for reader in [&alice, &bob] {
        assert_eq!(named(&test, reader, "vaswani2017attention").await, alices);
        assert_eq!(
            named(&test, reader, "vaswani2017attention-b").await,
            Some((bob.clone(), "KEYB2345".to_owned()))
        );
    }
    // Shared back and again, it keeps the key it was given while that is free.
    test.batch_set_library_visibility(
        &bob,
        &test.workspace_id,
        &[(ZoteroLibraryId::User(1), his.item_key.clone())],
        PaperVisibilityKind::Owner,
        CAP,
    )
    .await
    .expect("unshared");
    assert_eq!(share(&test, &bob, &his.item_key).await, []);
    test.teardown().await;
}

#[tokio::test]
async fn two_members_sharing_one_key_at_once_get_two_keys() {
    let test = common::setup().await;
    let alice = common::user(&test, "alice_race").await;
    let bob = common::user(&test, "bob_race").await;
    common::works_in(&test, &test.workspace_id, &alice).await;
    common::works_in(&test, &test.workspace_id, &bob).await;
    let hers = attention(&alice, "RACA2345", None);
    let his = attention(&bob, "RACB2345", None);
    key_of(&test, &hers).await;
    key_of(&test, &his).await;
    let (a, b) = futures_util::future::join(
        share(&test, &alice, &hers.item_key),
        share(&test, &bob, &his.item_key),
    )
    .await;
    assert_eq!(
        a.len() + b.len(),
        1,
        "one of the two is given -b: {a:?} {b:?}"
    );
    let shared = test
        .texts_unchecked(&format!(
            "SELECT lower(citekey) FROM library_items WHERE visibility = 'workspace' \
             AND workspace_id = '{}' ORDER BY 1",
            test.workspace_id
        ))
        .await
        .expect("the keys");
    assert_eq!(shared, ["vaswani2017attention", "vaswani2017attention-b"]);
    test.teardown().await;
}

#[tokio::test]
async fn a_private_key_keeps_from_the_keys_shared_where_its_owner_works() {
    let test = common::setup().await;
    let alice = common::user(&test, "alice_kept").await;
    let bob = common::user(&test, "bob_kept").await;
    common::works_in(&test, &test.workspace_id, &alice).await;
    common::works_in(&test, &test.workspace_id, &bob).await;
    let hers = attention(&alice, "KEPA2345", None);
    key_of(&test, &hers).await;
    share(&test, &alice, &hers.item_key).await;
    // Bob's own copy, made after: a key his citations in the workspace name it by.
    let his = attention(&bob, "KEPB2345", None);
    assert_eq!(key_of(&test, &his).await, "vaswani2017attention-b");
    assert_eq!(
        named(&test, &bob, "vaswani2017attention-b").await,
        Some((bob.clone(), "KEPB2345".to_owned()))
    );

    // Given -b for a key it brought that was taken, an item keeps -b once the key is
    // free again: `[@…-b]` written of it goes on naming it.
    let first = attention(&bob, "KEPC2345", Some("kim2026costs"));
    let second = attention(&bob, "KEPD2345", Some("kim2026costs"));
    assert_eq!(key_of(&test, &first).await, "kim2026costs");
    assert_eq!(key_of(&test, &second).await, "kim2026costs-b");
    test.execute_unchecked(&format!(
        "DELETE FROM library_items WHERE owner_id = '{bob}' AND item_key = 'KEPC2345'"
    ))
    .await
    .expect("deleted");
    assert_eq!(key_of(&test, &second).await, "kim2026costs-b");
    test.teardown().await;
}

#[tokio::test]
async fn every_key_a_body_may_cite_is_resolved() {
    let test = common::setup().await;
    let carol = common::user(&test, "carol_many").await;
    common::works_in(&test, &test.workspace_id, &carol).await;
    let mut keys: Vec<Citekey> = Vec::new();
    for at in 0..150 {
        let item = attention(&carol, &format!("M{at:03}2345"), Some(&format!("k{at:03}")));
        keys.push(key_of(&test, &item).await.parse().expect("a key"));
    }
    let rows = test
        .resolve_citekeys(&carol, &test.workspace_id, &keys)
        .await
        .expect("resolved");
    assert_eq!(rows.len(), 150, "past the first 100 too");
    test.teardown().await;
}

/// `find_owner_library_item_by_doi_or_citekey` matches a citekey only when its source
/// gave it (`citekey_origin = 'source'`), never one fvoci generated; a DOI match is
/// unaffected by `citekey_origin`.
#[tokio::test]
async fn lookup_by_citekey_matches_only_source_keys_while_doi_matches_any() {
    let test = common::setup().await;
    let alice = common::user(&test, "alice_lookup_origin").await;
    common::works_in(&test, &test.workspace_id, &alice).await;

    // 1. An item whose citekey fvoci generated (no DOI).
    let generated = attention(&alice, "GENA2345", None);
    let generated_key = key_of(&test, &generated).await;
    assert_eq!(generated_key, "vaswani2017attention");

    // 2. An item with a DOI whose citekey fvoci generated.
    let mut with_doi = attention(&alice, "GENB2345", None);
    with_doi.doi = Some("10.1000/vaswani-2017".to_owned());
    let doi_key = key_of(&test, &with_doi).await;
    assert_eq!(doi_key, "vaswani2017attention-b");

    // 3. An item imported with a source-provided citekey (no DOI).
    let source_entry = ParsedBibEntry {
        item_key: ZoteroItemKey::parse("SRCA2345").expect("an item key"),
        title: Some("Source Keyed Paper".to_owned()),
        authors: None,
        year: Some(2024),
        doi: None,
        venue: None,
        citekey: Some("source2024paper".to_owned()),
        citekey_origin: CitekeyOrigin::Source,
    };
    let imported = test
        .batch_import_bibliography_items(
            &alice,
            &test.workspace_id,
            PaperVisibilityKind::Owner,
            &[source_entry],
        )
        .await
        .expect("imported");
    assert_eq!(imported.imported, 1);

    // A generated key that equals an incoming source key must not match (citekey-only
    // and DOI+citekey branches).
    let by_generated_only = test
        .find_owner_library_item_by_doi_or_citekey(&alice, None, Some(&generated_key))
        .await
        .expect("lookup");
    assert!(
        by_generated_only.is_none(),
        "generated citekey must not match: {by_generated_only:?}"
    );
    let by_generated_with_other_doi = test
        .find_owner_library_item_by_doi_or_citekey(
            &alice,
            Some("10.1000/unmatched"),
            Some(&generated_key),
        )
        .await
        .expect("lookup");
    assert!(
        by_generated_with_other_doi.is_none(),
        "generated citekey must not match with unmatched DOI: {by_generated_with_other_doi:?}"
    );

    // A source key matches in both branches.
    let by_source_only = test
        .find_owner_library_item_by_doi_or_citekey(&alice, None, Some("source2024paper"))
        .await
        .expect("lookup")
        .expect("source citekey matches");
    assert_eq!(by_source_only.item_key.as_str(), "SRCA2345");
    let by_source_with_other_doi = test
        .find_owner_library_item_by_doi_or_citekey(
            &alice,
            Some("10.1000/unmatched"),
            Some("source2024paper"),
        )
        .await
        .expect("lookup")
        .expect("source citekey matches when DOI misses");
    assert_eq!(by_source_with_other_doi.item_key.as_str(), "SRCA2345");

    // DOI lookup still matches case-insensitively even when citekey_origin is generated.
    let by_doi_only = test
        .find_owner_library_item_by_doi_or_citekey(&alice, Some("10.1000/VASWANI-2017"), None)
        .await
        .expect("lookup")
        .expect("DOI matches generated-citekey item");
    assert_eq!(by_doi_only.item_key.as_str(), "GENB2345");
    let by_doi_and_key = test
        .find_owner_library_item_by_doi_or_citekey(
            &alice,
            Some("10.1000/VASWANI-2017"),
            Some("other-key"),
        )
        .await
        .expect("lookup")
        .expect("DOI matches in combined lookup");
    assert_eq!(by_doi_and_key.item_key.as_str(), "GENB2345");

    test.teardown().await;
}
