//! Store integration tests for `catalogs` and `catalog_entries`: the writer's hold and
//! who may delete, the caps, the keyset pages and their filters, the recap, and the
//! cover photos' blob references and storage bytes, given back on replace, delete,
//! catalog delete, workspace purge and account erasure with nothing left to drift.

use fvoci_model::catalog::{
    CatalogCategory, CatalogCoverTarget, CatalogEntryChange, CatalogEntryCursor, CatalogEntryDraft,
    CatalogEntryFilter, CatalogLocation, CoverImageType, LocationChange, NewCatalog,
};
use fvoci_model::{BlobKey, Sha256Digest, WorkspaceRole, new_id, sha256_hex};
use fvoci_store::{BlobAttach, SettleReservation, Store, StoreError};

use crate::common::{self, TestStore};

const T0: i64 = 1_760_000_000_000;
const CAP: i64 = 1 << 40;

/// A photo of `len` bytes that the sniffer takes for a PNG, made different by `seed`.
fn png(seed: u8, len: usize) -> Vec<u8> {
    let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
    bytes.resize(len.max(16), seed);
    bytes
}

pub(crate) fn new_catalog(title: &str) -> NewCatalog {
    NewCatalog {
        title: title.to_owned(),
        category: CatalogCategory::Dining,
        icon: "🍜".to_owned(),
        description: String::new(),
    }
}

pub(crate) fn draft(title: &str, day: &str, rating: Option<u8>) -> CatalogEntryDraft {
    CatalogEntryDraft {
        title: title.to_owned(),
        experienced_on: day.to_owned(),
        rating_half: rating,
        ..CatalogEntryDraft::default()
    }
}

/// Commits `bytes` as the cover of the entry, as the upload of a photo does, and
/// returns the blob it is: on a short upload whose digest is stored already, by the hit.
pub(crate) async fn put_cover(
    store: &Store,
    target: (&str, &str, &str, &str),
    bytes: &[u8],
) -> Result<String, StoreError> {
    let (workspace_id, catalog_id, entry_id, user_id) = target;
    let target = CatalogCoverTarget {
        workspace_id: workspace_id.to_owned(),
        catalog_id: catalog_id.to_owned(),
        entry_id: entry_id.to_owned(),
        user_id: user_id.to_owned(),
        content_type: CoverImageType::Png,
    };
    let digest: Sha256Digest = sha256_hex(bytes).parse().expect("a digest");
    let size = i64::try_from(bytes.len()).expect("a size");
    let expires = T0 * 2;
    let reservation = store.reserve_storage(size, CAP, expires).await?;
    let settle = Some(SettleReservation::new(&reservation.id, CAP));
    let attach = Some(BlobAttach::CatalogCover(&target));
    if let Some(hit) = store
        .commit_short_blob_hit(digest, size, settle, attach)
        .await?
    {
        return Ok(hit.blob_id);
    }
    let blob_id = new_id();
    store
        .mark_writing(&BlobKey::for_id(&blob_id), expires)
        .await?;
    let outcome = store
        .commit_uploaded_blob(&blob_id, digest, size, settle, attach)
        .await?;
    Ok(outcome.blob_ref().blob_id.clone())
}

/// Seeds a catalog and an entry with a cover in the workspace, for
/// `tenancy_tables::what_two_organizations_store_stays_apart_in_every_table`.
pub(crate) async fn seed_tenancy(store: &Store, workspace_id: &str, user_id: &str) {
    common::works_in(store, workspace_id, user_id).await;
    let catalog = store
        .create_catalog(workspace_id, user_id, &new_catalog("seen apart"), T0)
        .await
        .expect("a catalog");
    let entry = store
        .create_catalog_entry(
            workspace_id,
            &catalog.id,
            user_id,
            &draft("a", "", None),
            T0,
        )
        .await
        .expect("an entry");
    put_cover(
        store,
        (workspace_id, &catalog.id, &entry.id, user_id),
        &png(7, 64),
    )
    .await
    .expect("a cover");
}

/// The bytes the organization counts, after a recount that finds no drift.
async fn used_without_drift(test: &TestStore) -> i64 {
    let report = test.recompute_all_org_storage().await.expect("recounted");
    assert_eq!(report.total_abs_drift_bytes, 0, "no drift: {report:?}");
    test.org_storage_counters()
        .await
        .expect("counters")
        .used_bytes
}

#[tokio::test]
async fn a_writer_makes_changes_and_deletes_by_role() {
    let test = common::setup().await;
    let maker = common::user(&test, "maker").await;
    let other = common::user(&test, "other").await;
    let guest = common::user(&test, "guest").await;
    let ws = common::workspace_of(&test, &[&maker, &other]).await;
    test.add_workspace_member(&ws, &guest, WorkspaceRole::Guest)
        .await
        .expect("a guest");

    let catalog = test
        .create_catalog(&ws, &maker, &new_catalog("Ramen"), T0)
        .await
        .expect("made");
    assert_eq!((catalog.entry_count, catalog.sort_order), (0, 0));
    let refused = test
        .create_catalog(&ws, &guest, &new_catalog("no"), T0)
        .await;
    assert!(
        matches!(refused, Err(StoreError::NotFound(_))),
        "{refused:?}"
    );
    let stranger = common::user(&test, "stranger").await;
    let refused = test
        .create_catalog(&ws, &stranger, &new_catalog("no"), T0)
        .await;
    assert!(
        matches!(refused, Err(StoreError::NotFound(_))),
        "{refused:?}"
    );

    let change = fvoci_model::catalog::CatalogChange {
        title: Some("Ramen 2026".to_owned()),
        sort_order: Some(5),
        ..Default::default()
    };
    let changed = test
        .update_catalog(&ws, &catalog.id, &other, &change, T0 + 1)
        .await
        .expect("a member changes it");
    assert_eq!(
        (changed.title.as_str(), changed.sort_order),
        ("Ramen 2026", 5)
    );

    let entry = test
        .create_catalog_entry(&ws, &catalog.id, &maker, &draft("Ichiran", "", Some(8)), T0)
        .await
        .expect("recorded");
    let refused = test
        .delete_catalog_entry(&ws, &catalog.id, &entry.id, &other)
        .await;
    assert!(
        matches!(refused, Err(StoreError::NotFound(_))),
        "not the maker's: {refused:?}"
    );
    let refused = test.delete_catalog(&ws, &catalog.id, &other).await;
    assert!(
        matches!(refused, Err(StoreError::NotFound(_))),
        "not the maker's: {refused:?}"
    );
    test.change_workspace_role(
        &ws,
        &other,
        (WorkspaceRole::Member, WorkspaceRole::Admin),
        &maker,
    )
    .await
    .expect("made an administrator");
    test.delete_catalog(&ws, &catalog.id, &other)
        .await
        .expect("an administrator deletes it");
    assert_eq!(test.list_catalogs(&ws).await.expect("listed"), Vec::new());
    test.teardown().await;
}

#[tokio::test]
async fn a_workspace_holds_fifty_catalogs_and_no_more() {
    let test = common::setup().await;
    let maker = common::user(&test, "maker").await;
    let ws = common::workspace_of(&test, &[&maker]).await;
    for index in 0..50 {
        test.create_catalog(&ws, &maker, &new_catalog(&format!("c{index}")), T0)
            .await
            .expect("made");
    }
    let refused = test
        .create_catalog(&ws, &maker, &new_catalog("51"), T0)
        .await;
    assert!(
        matches!(refused, Err(StoreError::Refused(_))),
        "{refused:?}"
    );
    let listed = test.list_catalogs(&ws).await.expect("listed");
    assert_eq!(listed.len(), 50);
    assert_eq!(listed.last().map(|c| c.sort_order), Some(49));
    test.teardown().await;
}

#[tokio::test]
async fn entries_page_by_day_and_narrow_by_every_filter() {
    let test = common::setup().await;
    let maker = common::user(&test, "maker").await;
    let ws = common::workspace_of(&test, &[&maker]).await;
    let catalog = test
        .create_catalog(&ws, &maker, &new_catalog("Cafés"), T0)
        .await
        .expect("made");
    let other = test
        .create_catalog(&ws, &maker, &new_catalog("Books"), T0)
        .await
        .expect("made");
    let mut seoul = draft("Café Onion", "2026-03-04", Some(9));
    seoul.tags = vec!["coffee".to_owned(), "seoul".to_owned()];
    seoul.region = "Seongsu".to_owned();
    seoul.location = Some(CatalogLocation {
        lat: 37.54,
        lng: 127.05,
    });
    let mut tokyo = draft("Fuglen", "2025-11-20", Some(6));
    tokyo.tags = vec!["coffee".to_owned()];
    tokyo.one_liner = "NORDIC café in Shibuya".to_owned();
    let undated = draft("Someday", "", None);
    let book = draft("Pachinko", "2026-01-02", Some(10));
    for (catalog_id, entry, at) in [
        (&catalog.id, &seoul, T0),
        (&catalog.id, &tokyo, T0 + 1),
        (&catalog.id, &undated, T0 + 2),
        (&other.id, &book, T0 + 3),
    ] {
        test.create_catalog_entry(&ws, catalog_id, &maker, entry, at)
            .await
            .expect("recorded");
    }
    let titles = |page: &fvoci_model::catalog::CatalogEntryPage| {
        page.entries
            .iter()
            .map(|e| e.title.clone())
            .collect::<Vec<_>>()
    };
    let mut filter = CatalogEntryFilter {
        catalog_id: Some(catalog.id.clone()),
        limit: 2,
        ..CatalogEntryFilter::default()
    };
    let first = test.catalog_entries(&ws, &filter).await.expect("page");
    assert_eq!(titles(&first), ["Café Onion", "Fuglen"]);
    let cursor: CatalogEntryCursor = first.next_cursor.expect("more").parse().expect("ours");
    filter.after = Some(cursor);
    let second = test.catalog_entries(&ws, &filter).await.expect("page");
    assert_eq!(
        (titles(&second), second.next_cursor),
        (vec!["Someday".to_owned()], None)
    );

    let all = |filter: CatalogEntryFilter| CatalogEntryFilter {
        limit: 50,
        ..filter
    };
    let found =
        |filter| async { titles(&test.catalog_entries(&ws, &all(filter)).await.expect("page")) };
    let by_rating = CatalogEntryFilter {
        min_rating_half: Some(7),
        ..Default::default()
    };
    assert_eq!(found(by_rating).await, ["Café Onion", "Pachinko"]);
    let by_tag = CatalogEntryFilter {
        tag: Some("coffee".to_owned()),
        ..Default::default()
    };
    assert_eq!(found(by_tag).await, ["Café Onion", "Fuglen"]);
    let by_year = CatalogEntryFilter {
        year: Some(2026),
        ..Default::default()
    };
    assert_eq!(found(by_year).await, ["Café Onion", "Pachinko"]);
    let placed = CatalogEntryFilter {
        has_location: Some(true),
        ..Default::default()
    };
    assert_eq!(found(placed).await, ["Café Onion"]);
    let words = CatalogEntryFilter {
        words: vec!["nordic".to_owned(), "café".to_owned()],
        ..Default::default()
    };
    assert_eq!(found(words).await, ["Fuglen"]);
    let decomposed = CatalogEntryFilter {
        words: vec!["Cafe\u{301}".to_owned()],
        ..Default::default()
    };
    assert_eq!(found(decomposed).await, ["Café Onion", "Fuglen"]);
    let region = CatalogEntryFilter {
        words: vec!["seongsu".to_owned()],
        ..Default::default()
    };
    assert_eq!(found(region).await, ["Café Onion"]);
    test.teardown().await;
}

#[tokio::test]
async fn a_change_moves_clears_or_keeps_the_place() {
    let test = common::setup().await;
    let maker = common::user(&test, "maker").await;
    let ws = common::workspace_of(&test, &[&maker]).await;
    let catalog = test
        .create_catalog(&ws, &maker, &new_catalog("c"), T0)
        .await
        .expect("made");
    let entry = test
        .create_catalog_entry(&ws, &catalog.id, &maker, &draft("e", "", Some(4)), T0)
        .await
        .expect("recorded");
    let change = |location, rating| CatalogEntryChange {
        location,
        rating_half: rating,
        country_code: Some(Some("JP".to_owned())),
        ..CatalogEntryChange::default()
    };
    let set = LocationChange::Set(CatalogLocation {
        lat: 35.0,
        lng: 139.0,
    });
    let moved = test
        .update_catalog_entry(
            &ws,
            &catalog.id,
            &entry.id,
            &maker,
            &change(set, Some(None)),
            T0 + 1,
        )
        .await
        .expect("moved");
    assert_eq!(
        (moved.lat, moved.lng, moved.rating_half),
        (Some(35.0), Some(139.0), None)
    );
    assert_eq!(moved.country_code.as_deref(), Some("JP"));
    let kept = test
        .update_catalog_entry(
            &ws,
            &catalog.id,
            &entry.id,
            &maker,
            &change(LocationChange::Keep, None),
            T0 + 2,
        )
        .await
        .expect("kept");
    assert_eq!(kept.lat, Some(35.0));
    let cleared = test
        .update_catalog_entry(
            &ws,
            &catalog.id,
            &entry.id,
            &maker,
            &change(LocationChange::Clear, None),
            T0 + 3,
        )
        .await
        .expect("cleared");
    assert_eq!((cleared.lat, cleared.lng), (None, None));
    assert_eq!(
        test.catalog(&ws, &catalog.id)
            .await
            .expect("read")
            .placed_count,
        0
    );
    test.teardown().await;
}

#[tokio::test]
async fn the_recap_counts_a_year() {
    let test = common::setup().await;
    let maker = common::user(&test, "maker").await;
    let ws = common::workspace_of(&test, &[&maker]).await;
    let catalog = test
        .create_catalog(&ws, &maker, &new_catalog("c"), T0)
        .await
        .expect("made");
    let mut kyoto = draft("Kyoto", "2026-04-01", Some(10));
    kyoto.country_code = Some("JP".to_owned());
    kyoto.region = "Kyoto".to_owned();
    kyoto.location = Some(CatalogLocation {
        lat: 35.0,
        lng: 135.7,
    });
    let mut osaka = draft("Osaka", "2026-04-20", Some(7));
    osaka.country_code = Some("JP".to_owned());
    let paris = draft("Paris", "2026-12-24", Some(7));
    let old = draft("Old", "2024-01-01", Some(2));
    for (index, entry) in [kyoto, osaka, paris, old].iter().enumerate() {
        let at = T0 + i64::try_from(index).expect("small");
        test.create_catalog_entry(&ws, &catalog.id, &maker, entry, at)
            .await
            .expect("recorded");
    }
    let recap = test
        .catalog_recap(&ws, Some(&catalog.id), Some(2026))
        .await
        .expect("recap");
    assert_eq!(
        (recap.total_count, recap.placed_count, recap.rated_count),
        (3, 1, 3)
    );
    assert_eq!(recap.average_rating_half, Some(8.0));
    assert_eq!(recap.rating_histogram, [0, 0, 0, 0, 0, 0, 2, 0, 0, 1]);
    assert_eq!(recap.monthly_counts, [0, 0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 1]);
    assert_eq!(
        recap.top_entries.first().map(|e| e.title.as_str()),
        Some("Kyoto")
    );
    assert_eq!(
        recap
            .top_countries
            .first()
            .map(|t| (t.name.as_str(), t.count)),
        Some(("JP", 2))
    );
    assert_eq!(
        (recap.first_day.as_str(), recap.last_day.as_str()),
        ("2026-04-01", "2026-12-24")
    );
    let all_time = test.catalog_recap(&ws, None, None).await.expect("recap");
    assert_eq!(all_time.total_count, 4);
    let missing = test.catalog_recap(&ws, Some(&new_id()), None).await;
    assert!(
        matches!(missing, Err(StoreError::NotFound(_))),
        "{missing:?}"
    );
    test.teardown().await;
}

#[tokio::test]
async fn covers_are_counted_once_and_given_back_on_every_way_out() {
    let test = common::setup().await;
    let maker = common::user(&test, "maker").await;
    let ws = common::workspace_of(&test, &[&maker]).await;
    let catalog = test
        .create_catalog(&ws, &maker, &new_catalog("c"), T0)
        .await
        .expect("made");
    let mut entries = Vec::new();
    for title in ["one", "two", "three"] {
        let entry = test
            .create_catalog_entry(&ws, &catalog.id, &maker, &draft(title, "", None), T0)
            .await
            .expect("recorded");
        entries.push(entry.id);
    }
    let (a, b) = (png(1, 300), png(2, 500));
    let first = (
        ws.as_str(),
        catalog.id.as_str(),
        entries[0].as_str(),
        maker.as_str(),
    );
    let blob_a = put_cover(&test, first, &a).await.expect("a cover");
    assert_eq!(test.blob_ref_count(&blob_a).await.expect("read"), Some(1));
    assert_eq!(used_without_drift(&test).await, 300);

    // Replaced: the old photo is given back, the new one counted.
    let blob_b = put_cover(&test, first, &b).await.expect("replaced");
    assert_eq!(
        test.blob_ref_count(&blob_a).await.expect("read"),
        None,
        "a is gone"
    );
    assert_eq!(used_without_drift(&test).await, 500);
    // The same photo again on the same entry changes nothing.
    assert_eq!(put_cover(&test, first, &b).await.expect("again"), blob_b);
    assert_eq!(test.blob_ref_count(&blob_b).await.expect("read"), Some(1));
    assert_eq!(used_without_drift(&test).await, 500);

    // The same photo on two more entries: one blob, counted at each.
    for entry in &entries[1..] {
        let target = (
            ws.as_str(),
            catalog.id.as_str(),
            entry.as_str(),
            maker.as_str(),
        );
        let same = put_cover(&test, target, &b).await.expect("deduplicated");
        assert_eq!(same, blob_b);
    }
    assert_eq!(test.blob_ref_count(&blob_b).await.expect("read"), Some(3));
    assert_eq!(used_without_drift(&test).await, 1_500);

    test.remove_catalog_cover(&ws, &catalog.id, &entries[0], &maker)
        .await
        .expect("taken off");
    assert!(
        test.catalog_entry(&ws, &catalog.id, &entries[0])
            .await
            .expect("read")
            .cover
            .is_none()
    );
    test.delete_catalog_entry(&ws, &catalog.id, &entries[1], &maker)
        .await
        .expect("deleted");
    assert_eq!(test.blob_ref_count(&blob_b).await.expect("read"), Some(1));
    assert_eq!(used_without_drift(&test).await, 500);
    test.delete_catalog(&ws, &catalog.id, &maker)
        .await
        .expect("deleted");
    assert_eq!(test.blob_ref_count(&blob_b).await.expect("read"), None);
    assert_eq!(used_without_drift(&test).await, 0);
    let gone = put_cover(&test, first, &a).await;
    assert!(matches!(gone, Err(StoreError::NotFound(_))), "{gone:?}");
    assert_eq!(
        used_without_drift(&test).await,
        0,
        "the reservation was given back"
    );
    test.teardown().await;
}

#[tokio::test]
async fn a_purged_workspace_and_an_erased_space_give_their_covers_back() {
    let test = common::setup().await;
    let admin = common::user(&test, "admin").await;
    test.execute_unchecked(&format!(
        "UPDATE organization_members SET role = 'admin' WHERE user_id = '{admin}'"
    ))
    .await
    .expect("the user administers the organization");
    let ws = common::workspace_of(&test, &[&admin]).await;
    let catalog = test
        .create_catalog(&ws, &admin, &new_catalog("c"), T0)
        .await
        .expect("made");
    let entry = test
        .create_catalog_entry(&ws, &catalog.id, &admin, &draft("e", "", None), T0)
        .await
        .expect("recorded");
    let blob = put_cover(&test, (&ws, &catalog.id, &entry.id, &admin), &png(3, 700))
        .await
        .expect("a cover");
    assert_eq!(used_without_drift(&test).await, 700);
    test.trash_workspace(&ws, &admin).await.expect("trashed");
    test.purge_workspace(&ws, i64::MAX).await.expect("purged");
    assert_eq!(test.blob_ref_count(&blob).await.expect("read"), None);
    assert_eq!(used_without_drift(&test).await, 0);

    // The one administrator of an organization is not erased: one who only works in it is.
    let owner = common::user(&test, "owner").await;
    let (own, own_ws) = common::in_own_space(&test, &owner).await;
    let catalog = own
        .create_catalog(&own_ws, &owner, &new_catalog("mine"), T0)
        .await
        .expect("made");
    let entry = own
        .create_catalog_entry(&own_ws, &catalog.id, &owner, &draft("e", "", None), T0)
        .await
        .expect("recorded");
    let blob = put_cover(
        &own,
        (&own_ws, &catalog.id, &entry.id, &owner),
        &png(4, 900),
    )
    .await
    .expect("a cover");
    assert_eq!(own.blob_ref_count(&blob).await.expect("read"), Some(1));
    crate::account_erasure::erase(&test, &owner, fvoci_store::Erasing::AtOnce, T0 + 1).await;
    let left = test
        .system()
        .texts_unchecked(&format!(
            "SELECT CAST(ref_count AS TEXT) FROM blobs WHERE blob_id = '{blob}'"
        ))
        .await
        .expect("read");
    assert!(
        left.is_empty(),
        "the erased space's cover is given back: {left:?}"
    );
    let doomed = test
        .system()
        .texts_unchecked(&format!(
            "SELECT state FROM loose_objects WHERE path = '{}'",
            BlobKey::for_id(&blob)
        ))
        .await
        .expect("read");
    assert_eq!(doomed, ["doomed"]);
    test.teardown().await;
}

/// Waits until at least `expected` backend sessions on this test's database are blocked on
/// a lock, so a deterministic AB-BA lock ordering test exercises real lock contention.
async fn wait_for_lock_waiters(database_connection: &str, expected: i64) {
    let mut conn = common::connect_past_the_store(database_connection).await;
    for _ in 0..80 {
        let waiting: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM pg_stat_activity \
             WHERE datname = current_database() AND wait_event_type = 'Lock'",
        )
        .fetch_one(&mut conn)
        .await
        .expect("pg_stat_activity readable");
        if waiting >= expected {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(15)).await;
    }
    let _ = sqlx::Connection::close(conn).await;
}

/// Returns two PNG payloads whose SHA-256 digests are in strictly descending order
/// (`sha256(first) > sha256(second)`), so uploading `first` before `second` produces
/// `blob_id_first < blob_id_second` with inverted digest order.
fn inverted_digest_pngs() -> (Vec<u8>, Vec<u8>) {
    let a = png(1, 300);
    let b = png(2, 500);
    if sha256_hex(&a) > sha256_hex(&b) {
        (a, b)
    } else {
        (b, a)
    }
}

/// Opens a raw connection inside a transaction holding `FOR UPDATE` on the given query.
async fn hold_row_lock(
    database_connection: &str,
    sql: &'static str,
    id: &str,
) -> sqlx::PgConnection {
    let mut conn = common::connect_past_the_store(database_connection).await;
    sqlx::raw_sql("BEGIN")
        .execute(&mut conn)
        .await
        .expect("begin");
    sqlx::query(sql)
        .bind(id.to_owned())
        .fetch_one(&mut conn)
        .await
        .expect("hold row lock");
    conn
}

/// Rolls back and closes a raw lock-holding connection.
async fn release_row_lock(mut conn: sqlx::PgConnection) {
    use sqlx::Connection as _;
    sqlx::raw_sql("ROLLBACK")
        .execute(&mut conn)
        .await
        .expect("rollback");
    conn.close().await.expect("close blocker");
}

#[tokio::test]
async fn cover_replacement_and_catalog_delete_lock_blobs_in_canonical_blob_id_order() {
    let test = common::setup().await;
    let maker = common::user(&test, "maker").await;
    let ws = common::workspace_of(&test, &[&maker]).await;
    let c1 = test
        .create_catalog(&ws, &maker, &new_catalog("one"), T0)
        .await
        .expect("c1");
    let c2 = test
        .create_catalog(&ws, &maker, &new_catalog("two"), T0)
        .await
        .expect("c2");
    let e1 = test
        .create_catalog_entry(&ws, &c1.id, &maker, &draft("e1", "", None), T0)
        .await
        .expect("e1");
    let e1_b = test
        .create_catalog_entry(&ws, &c1.id, &maker, &draft("e1b", "", None), T0)
        .await
        .expect("e1b");
    let e2 = test
        .create_catalog_entry(&ws, &c2.id, &maker, &draft("e2", "", None), T0)
        .await
        .expect("e2");
    let e3 = test
        .create_catalog_entry(&ws, &c2.id, &maker, &draft("e3", "", None), T0)
        .await
        .expect("e3");

    let (bytes_a, bytes_b) = inverted_digest_pngs();
    let blob_a = put_cover(&test, (&ws, &c1.id, &e1.id, &maker), &bytes_a)
        .await
        .expect("blob A");
    tokio::time::sleep(std::time::Duration::from_millis(2)).await;
    let blob_b = put_cover(&test, (&ws, &c1.id, &e1_b.id, &maker), &bytes_b)
        .await
        .expect("blob B");
    assert!(blob_a < blob_b, "UUIDv7 order: {blob_a} < {blob_b}");
    assert!(sha256_hex(&bytes_a) > sha256_hex(&bytes_b));
    assert_eq!(
        put_cover(&test, (&ws, &c2.id, &e2.id, &maker), &bytes_a)
            .await
            .expect("c2 A"),
        blob_a
    );
    assert_eq!(
        put_cover(&test, (&ws, &c2.id, &e3.id, &maker), &bytes_b)
            .await
            .expect("c2 B"),
        blob_b
    );

    // Hold `blob_b` so `delete_catalog(c2)` locks `blob_a` first and blocks on `blob_b`.
    // Cover replacement (`A -> B`) must also lock `blob_a` first (blocking behind
    // `delete_catalog` rather than grabbing `blob_b` first and deadlocking 40P01).
    let blocker = hold_row_lock(
        &test.database_connection(),
        "SELECT 1 FROM blobs WHERE blob_id = $1::uuid FOR UPDATE",
        &blob_b,
    )
    .await;
    let (del_store, del_ws, del_c2, del_maker) =
        (test.store.clone(), ws.clone(), c2.id.clone(), maker.clone());
    let del_task =
        tokio::spawn(async move { del_store.delete_catalog(&del_ws, &del_c2, &del_maker).await });
    wait_for_lock_waiters(&test.database_connection(), 1).await;

    let (swap_store, swap_ws, swap_catalog, swap_entry, swap_maker, swap_bytes) = (
        test.store.clone(),
        ws.clone(),
        c1.id.clone(),
        e1.id.clone(),
        maker.clone(),
        bytes_b.clone(),
    );
    let swap_handle = tokio::spawn(async move {
        put_cover(
            &swap_store,
            (&swap_ws, &swap_catalog, &swap_entry, &swap_maker),
            &swap_bytes,
        )
        .await
    });
    wait_for_lock_waiters(&test.database_connection(), 2).await;
    release_row_lock(blocker).await;

    del_task
        .await
        .expect("join delete")
        .expect("delete succeeds without 40P01 deadlock");
    let replaced = swap_handle
        .await
        .expect("join replace")
        .expect("replace succeeds without 40P01 deadlock");
    assert_eq!(replaced, blob_b);
    assert_eq!(test.blob_ref_count(&blob_a).await.expect("a"), None);
    assert_eq!(test.blob_ref_count(&blob_b).await.expect("b"), Some(2));
    assert_eq!(
        used_without_drift(&test).await,
        i64::try_from(bytes_b.len() * 2).expect("len")
    );
    test.teardown().await;
}

#[tokio::test]
async fn cover_replacement_settles_reservation_before_org_storage_without_deadlock() {
    let test = common::setup().await;
    let maker = common::user(&test, "maker").await;
    let ws = common::workspace_of(&test, &[&maker]).await;
    let catalog = test
        .create_catalog(&ws, &maker, &new_catalog("c"), T0)
        .await
        .expect("catalog");
    let entry = test
        .create_catalog_entry(&ws, &catalog.id, &maker, &draft("e", "", None), T0)
        .await
        .expect("entry");
    let e2 = test
        .create_catalog_entry(&ws, &catalog.id, &maker, &draft("e2", "", None), T0)
        .await
        .expect("e2");
    let (old_bytes, new_bytes) = (png(11, 300), png(12, 500));
    let new_size = i64::try_from(new_bytes.len()).expect("len");
    put_cover(&test, (&ws, &catalog.id, &entry.id, &maker), &old_bytes)
        .await
        .expect("initial");
    put_cover(&test, (&ws, &catalog.id, &e2.id, &maker), &new_bytes)
        .await
        .expect("seed new");

    // Reserve with `expires_at = T0`, hold `org_storage` so `reap_expired_reservations`
    // deletes `storage_reservations` first and blocks on `org_storage`, then run cover
    // replacement concurrently: it must also lock `storage_reservations` before
    // `org_storage` (failing cleanly with NotFound, never deadlocking 40P01).
    let res = test
        .reserve_storage(new_size, CAP, T0)
        .await
        .expect("reservation");
    let blocker = hold_row_lock(
        &test.database_connection(),
        "SELECT 1 FROM org_storage WHERE org_id = $1::uuid FOR UPDATE",
        &test.org_id,
    )
    .await;
    let reaper = test.store.clone();
    let reap_handle = tokio::spawn(async move { reaper.reap_expired_reservations(T0).await });
    wait_for_lock_waiters(&test.database_connection(), 1).await;

    let swapper = test.store.clone();
    let target = CatalogCoverTarget {
        workspace_id: ws.clone(),
        catalog_id: catalog.id.clone(),
        entry_id: entry.id.clone(),
        user_id: maker.clone(),
        content_type: CoverImageType::Png,
    };
    let digest: Sha256Digest = sha256_hex(&new_bytes).parse().expect("digest");
    let res_id = res.id.clone();
    let swap_handle = tokio::spawn(async move {
        swapper
            .commit_short_blob_hit(
                digest,
                new_size,
                Some(SettleReservation::new(&res_id, CAP)),
                Some(BlobAttach::CatalogCover(&target)),
            )
            .await
    });
    wait_for_lock_waiters(&test.database_connection(), 2).await;
    release_row_lock(blocker).await;

    assert_eq!(
        reap_handle
            .await
            .expect("join reap")
            .expect("reap succeeds")
            .count,
        1
    );
    let swap_result = swap_handle.await.expect("join replace");
    assert!(
        matches!(swap_result, Err(StoreError::NotFound(_))),
        "reaped reservation fails cleanly with NotFound (never 40P01): {swap_result:?}"
    );
    assert_eq!(used_without_drift(&test).await, 800);

    // A live replacement racing an unrelated expired reservation succeeds with zero drift.
    let _expired = test.reserve_storage(128, CAP, T0).await.expect("expired");
    let (reaped_live, live_cover) = tokio::join!(
        test.reap_expired_reservations(T0),
        put_cover(&test, (&ws, &catalog.id, &entry.id, &maker), &new_bytes),
    );
    assert_eq!(reaped_live.expect("reap").count, 1);
    live_cover.expect("live replacement succeeds");
    assert_eq!(used_without_drift(&test).await, 1_000);
    test.teardown().await;
}
