//! Store regressions of the second review of the papers:
//! - `F4`: sharing an item holds the tree of its file before the item, as its upsert does;
//! - `F6`: the items of `users/1` and `users/12` are held in one order.
//!
//! `F5`, the owner of the search functions held by the policies, is in `table_owner.rs`.

use fvoci_model::dav::library_item::{
    LibraryVisibility, UpsertLibraryItem, ZoteroItemKey, ZoteroLibraryId,
};
use fvoci_model::paper::{PaperVisibilityKind, ParsedBibEntry};

use super::upload_dav_file;
use crate::common;

const CAP: i64 = 100 * 1024 * 1024;

fn item(
    owner: &str,
    library_id: ZoteroLibraryId,
    key: &str,
    file: Option<&str>,
) -> UpsertLibraryItem {
    UpsertLibraryItem {
        owner_id: owner.to_owned(),
        library_id,
        item_key: ZoteroItemKey::parse(key).expect("an item key"),
        visibility: LibraryVisibility::Owner,
        title: Some(format!("Paper {key}")),
        authors: None,
        year: Some(2026),
        doi: Some(format!("10.1000/{}", key.to_ascii_lowercase())),
        venue: None,
        citekey: None,
        dav_node_id: file.map(str::to_owned),
    }
}

/// The upsert of an item raced against sharing and unsharing it: each ends without a
/// deadlock, as both hold the tree of the item's file before the item. When the toggle
/// held the item first, about half of such rounds ended in `deadlock detected`.
#[tokio::test]
async fn sharing_an_item_raced_against_its_upsert_never_deadlocks() {
    let test = common::setup().await;
    let alice = common::user(&test, "alice_raced").await;
    common::works_in(&test, &test.workspace_id, &alice).await;
    let root = test
        .ensure_personal_root(&alice)
        .await
        .expect("a personal root");
    let file = upload_dav_file(&test, &root.id, "raced.pdf", &alice, 91).await;
    let upsert = item(&alice, ZoteroLibraryId::User(1), "RACE2345", Some(&file.id));
    test.upsert_library_item(&upsert).await.expect("the item");
    let keys = [(ZoteroLibraryId::User(1), upsert.item_key.clone())];
    let mut deadlocks = Vec::new();
    for round in 0..60 {
        let target = if round % 2 == 0 {
            PaperVisibilityKind::Workspace
        } else {
            PaperVisibilityKind::Owner
        };
        let (upserted, toggled) = tokio::join!(
            test.upsert_library_item(&upsert),
            test.batch_set_library_visibility(&alice, &test.workspace_id, &keys, target, CAP),
        );
        let errors = [upserted.err(), toggled.err()];
        deadlocks.extend(errors.into_iter().flatten().filter_map(|error| {
            let said = format!("{error:?}");
            (said.contains("40P01") || said.contains("deadlock"))
                .then(|| format!("{round}: {said}"))
        }));
    }
    assert!(deadlocks.is_empty(), "deadlocked: {deadlocks:#?}");
    test.teardown().await;
}

/// One batch, and one import, of an item of `users/1` and one of `users/12`: the keys
/// they are held under sort as the pairs do (`users/1` first), which a debug build
/// checks of every lock.
#[tokio::test]
async fn the_items_of_users_1_and_users_12_are_held_in_one_order() {
    let test = common::setup().await;
    let alice = common::user(&test, "alice_twelve").await;
    common::works_in(&test, &test.workspace_id, &alice).await;
    let one = item(&alice, ZoteroLibraryId::User(1), "KEYA2345", None);
    let twelve = item(&alice, ZoteroLibraryId::User(12), "KEYB2345", None);
    for upsert in [&one, &twelve] {
        test.upsert_library_item(upsert).await.expect("the item");
    }
    let keys = [
        (ZoteroLibraryId::User(12), twelve.item_key.clone()),
        (ZoteroLibraryId::User(1), one.item_key.clone()),
    ];
    let shared = test
        .batch_set_library_visibility(
            &alice,
            &test.workspace_id,
            &keys,
            PaperVisibilityKind::Workspace,
            CAP,
        )
        .await
        .expect("both are shared");
    assert_eq!(shared.updated.len(), 2, "{shared:?}");
    let entries: Vec<ParsedBibEntry> = [(&one, "NEWA2345"), (&twelve, "NEWB2345")]
        .map(|(upsert, key)| ParsedBibEntry {
            item_key: ZoteroItemKey::parse(key).expect("an item key"),
            title: Some(format!("Retitled {}", upsert.item_key.as_str())),
            authors: None,
            year: None,
            doi: upsert.doi.clone(),
            venue: None,
            citekey: None,
        })
        .into();
    let imported = test
        .batch_import_bibliography_items(
            &alice,
            &test.workspace_id,
            PaperVisibilityKind::Owner,
            &entries,
        )
        .await
        .expect("both are matched by their DOI");
    assert_eq!(
        (imported.imported, imported.updated),
        (0, 2),
        "{imported:?}"
    );
    test.teardown().await;
}
