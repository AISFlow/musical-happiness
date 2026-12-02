use fvoci_store::{DbType, ReadSet};

use super::*;

const ORG: &str = "0193a6f0-0000-7000-8000-000000000001";

const ROOMY: Limits = Limits {
    entries: 16,
    bytes: 1 << 20,
};

async fn store() -> Store {
    let store = Store::open(DbType::Sqlite, ":memory:")
        .await
        .expect("an in-memory database opens");
    store
        .hold_write_for_test(&["CREATE TABLE containers (id TEXT)"])
        .await
        .release()
        .await
        .expect("the table is made");
    store
}

fn stamp(store: &Store) -> Stamp {
    store
        .stamp(
            store.fence(),
            ReadSet {
                boards: Some(ORG),
                ..ReadSet::default()
            },
        )
        .expect("nothing is under way")
}

#[tokio::test]
async fn a_read_is_answered_until_a_write_of_it_starts() {
    let store = store().await;
    let cache = Stamped::new(ROOMY, MaxAge::default());
    cache.insert(&store, "k".to_owned(), 1, stamp(&store), 0);
    assert_eq!(cache.get(&store, "k"), Some(1), "current");
    let held = store
        .hold_write_for_test(&["UPDATE containers SET id = id"])
        .await;
    assert_eq!(cache.get(&store, "k"), None, "a write is under way");
    held.release().await.expect("the write commits");
    assert_eq!(cache.get(&store, "k"), None, "and it ended");
    assert_eq!(cache.get(&store, "other"), None, "nothing was kept for it");
}

#[tokio::test]
async fn a_read_is_not_kept_past_its_greatest_age() {
    let store = store().await;
    let cache = Stamped::new(ROOMY, MaxAge::default());
    cache.insert(&store, "k".to_owned(), 1, stamp(&store), 0);
    let now = Instant::now();
    assert_eq!(cache.get_at(&store, "k", now), Some(1), "young");
    assert_eq!(
        cache.get_at(&store, "k", now + MAX_AGE),
        None,
        "as old as it may be"
    );
}

#[tokio::test]
async fn a_stamp_that_is_no_longer_current_keeps_nothing() {
    let store = store().await;
    let cache = Stamped::new(ROOMY, MaxAge::default());
    let late = stamp(&store);
    store
        .hold_write_for_test(&["UPDATE containers SET id = id"])
        .await
        .release()
        .await
        .expect("the write commits");
    cache.insert(&store, "k".to_owned(), 0, stamp(&store), 0);
    cache.insert(&store, "k".to_owned(), 1, late, 0);
    assert_eq!(
        cache.get(&store, "k"),
        Some(0),
        "the read that came back late replaced nothing"
    );
}

#[tokio::test]
async fn the_entries_put_in_first_go_first() {
    let store = store().await;
    let cache = Stamped::new(
        Limits {
            entries: 2,
            bytes: 1 << 20,
        },
        MaxAge::default(),
    );
    for (key, value) in [("a", 1), ("b", 2), ("a", 3), ("c", 4)] {
        cache.insert(&store, key.to_owned(), value, stamp(&store), 0);
    }
    assert_eq!(cache.get(&store, "a"), Some(3), "put in again after b");
    assert_eq!(cache.get(&store, "b"), None, "the first to go");
    assert_eq!(cache.get(&store, "c"), Some(4), "the last");
    let entries = cache.entries.read().expect("unpoisoned");
    assert_eq!(entries.map.len(), 2, "within its entries");
    assert!(entries.order.len() <= 4, "{} mentions", entries.order.len());
}

#[tokio::test]
async fn a_cache_holds_no_more_bytes_than_it_may() {
    let store = store().await;
    let one = size_of::<String>() * 2 + size_of::<u8>() + ENTRY_OVERHEAD + 1_000;
    let cache = Stamped::new(
        Limits {
            entries: 100,
            bytes: one * 3,
        },
        MaxAge::default(),
    );
    for key in ["a", "b", "c", "d"] {
        cache.insert(&store, key.to_owned(), 0_u8, stamp(&store), 1_000);
    }
    assert_eq!(cache.get(&store, "a"), None, "made room for d");
    assert_eq!(cache.get(&store, "d"), Some(0), "kept");
    assert!(
        cache.entries.read().expect("unpoisoned").bytes <= one * 3,
        "within its bytes"
    );
    cache.insert(&store, "huge".to_owned(), 0, stamp(&store), one * 3);
    assert_eq!(cache.get(&store, "huge"), None, "larger than the cache");
    assert_eq!(cache.get(&store, "d"), Some(0), "and nothing went for it");
}

#[tokio::test]
async fn a_change_in_place_keeps_the_stamp() {
    let store = store().await;
    let cache = Stamped::new(ROOMY, MaxAge::default());
    cache.insert(&store, "k".to_owned(), 1, stamp(&store), 0);
    cache.update("k", |value| *value = 2);
    cache.update("absent", |value| *value = 9);
    assert_eq!(cache.get(&store, "k"), Some(2), "changed and current");
    assert_eq!(cache.get(&store, "absent"), None, "nothing was made");
}

#[tokio::test]
async fn a_poisoned_cache_answers_nothing_and_does_not_panic() {
    let store = store().await;
    let cache = std::sync::Arc::new(Stamped::new(ROOMY, MaxAge::default()));
    cache.insert(&store, "k".to_owned(), 1, stamp(&store), 0);
    let poisoning = std::sync::Arc::clone(&cache);
    let _ = std::thread::spawn(move || {
        let _entries = poisoning.entries.write().expect("unpoisoned");
        panic!("poisons the lock");
    })
    .join();
    assert_eq!(cache.get(&store, "k"), None, "nothing is answered");
    cache.insert(&store, "j".to_owned(), 1, stamp(&store), 0);
    cache.update("k", |value| *value = 2);
    assert_eq!(cache.get(&store, "j"), None, "nothing is kept");
}

#[test]
fn only_a_lookup_that_may_reuse_does() {
    assert!(!Reuse::default().allows(), "never, unless said");
    assert!(Reuse::WhileCurrent.allows(), "while current");
}
