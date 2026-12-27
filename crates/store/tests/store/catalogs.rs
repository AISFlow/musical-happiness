//! Store integration tests for `catalogs` and `catalog_entries`: the writer's hold and
//! who may delete, the caps, the keyset pages and their filters, the recap, and the
//! cover photos' blob references and storage bytes, given back on replace, delete,
//! catalog delete, workspace purge and account erasure with nothing left to drift.

use std::ops::Deref;

use fvoci_model::catalog::{
    Catalog, CatalogCategory, CatalogChange, CatalogCoverTarget, CatalogEntryChange,
    CatalogEntryCursor, CatalogEntryDraft, CatalogEntryFilter, CatalogEntryPage, CatalogLocation,
    CoverImageType, LocationChange, NewCatalog,
};
use fvoci_model::{BlobKey, Sha256Digest, WorkspaceRole, new_id, sha256_hex};
use fvoci_store::{BlobAttach, Erasing, SettleReservation, Store, StoreError};

use crate::account_erasure::erase;
use crate::calls::{exact_not_found, read, run};
use crate::common::{self, TestStore};
use crate::staged_blob_refs::{BLOB, Gate, STORAGE};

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

/// A user who keeps catalogs in a workspace.
struct Keeper {
    store: Store,
    user: String,
    ws: String,
}

impl Keeper {
    /// A new user with a workspace of their own making.
    async fn start(test: &TestStore, name: &str) -> Self {
        let user = common::user(test, name).await;
        let ws = common::workspace_of(test, &[&user]).await;
        Self::of(test, &user, &ws)
    }

    fn of(store: &Store, user_id: &str, workspace_id: &str) -> Self {
        Self {
            store: store.clone(),
            user: user_id.to_owned(),
            ws: workspace_id.to_owned(),
        }
    }

    async fn make(&self, title: &str) -> Result<Catalog, StoreError> {
        let (ws, user, new) = (&self.ws, &self.user, new_catalog(title));
        self.store.create_catalog(ws, user, &new, T0).await
    }

    async fn catalog(&self, title: &str) -> String {
        self.make(title).await.expect("the catalog is made").id
    }

    /// Records an entry in the catalog at this time: its place.
    async fn record(&self, catalog_id: &str, entry: &CatalogEntryDraft, at: i64) -> Entry {
        let (ws, user) = (&self.ws, &self.user);
        let made = self
            .store
            .create_catalog_entry(ws, catalog_id, user, entry, at);
        Entry(CatalogCoverTarget {
            workspace_id: ws.clone(),
            catalog_id: catalog_id.to_owned(),
            entry_id: made.await.expect("the entry is recorded").id,
            user_id: user.clone(),
            content_type: CoverImageType::Png,
        })
    }

    async fn entry(&self, catalog_id: &str) -> Entry {
        self.record(catalog_id, &draft("e", "", None), T0).await
    }

    async fn delete(&self, catalog_id: &str) -> Result<(), StoreError> {
        let (ws, user) = (&self.ws, &self.user);
        let deleted = self.store.delete_catalog(ws, catalog_id, user).await;
        deleted.map(drop)
    }

    async fn found(&self, filter: &CatalogEntryFilter) -> CatalogEntryPage {
        let page = self.store.catalog_entries(&self.ws, filter).await;
        page.expect("a page")
    }
}

/// An entry of a catalog, as whoever puts a cover on it names it.
#[derive(Clone)]
struct Entry(CatalogCoverTarget);

impl Deref for Entry {
    type Target = CatalogCoverTarget;

    fn deref(&self) -> &CatalogCoverTarget {
        &self.0
    }
}

impl Entry {
    /// Commits `bytes` as the cover of the entry, as the upload of a photo does, and
    /// returns the blob it is: on a short upload whose digest is stored already, by the
    /// hit.
    async fn cover(&self, store: &Store, bytes: &[u8]) -> Result<String, StoreError> {
        let (digest, size) = content(bytes);
        let expires = T0 * 2;
        let reservation = store.reserve_storage(size, CAP, expires).await?;
        let settle = Some(SettleReservation::new(&reservation.id, CAP));
        let attach = Some(BlobAttach::CatalogCover(&self.0));
        let hit = store.commit_short_blob_hit(digest, size, settle, attach);
        if let Some(hit) = hit.await? {
            return Ok(hit.blob_id);
        }
        let blob_id = new_id();
        let path = BlobKey::for_id(&blob_id);
        store.mark_writing(&path, expires).await?;
        let outcome = store.commit_uploaded_blob(&blob_id, digest, size, settle, attach);
        Ok(outcome.await?.blob_ref().blob_id.clone())
    }

    async fn covered(&self, store: &Store, bytes: &[u8]) -> String {
        self.cover(store, bytes).await.expect("a cover")
    }
}

/// The digest and the size of the bytes.
fn content(bytes: &[u8]) -> (Sha256Digest, i64) {
    let digest = sha256_hex(bytes).parse().expect("a digest");
    (digest, i64::try_from(bytes.len()).expect("a size"))
}

/// Seeds a catalog and an entry with a cover in the workspace, for
/// `tenancy_tables::what_two_organizations_store_stays_apart_in_every_table`.
pub(crate) async fn seed_tenancy(store: &Store, workspace_id: &str, user_id: &str) {
    common::works_in(store, workspace_id, user_id).await;
    let keeper = Keeper::of(store, user_id, workspace_id);
    let catalog = keeper.catalog("seen apart").await;
    keeper
        .entry(&catalog)
        .await
        .covered(store, &png(7, 64))
        .await;
}

/// Asserts how many covers are the blob, and the bytes the organization counts, after a
/// recount that finds no drift.
async fn holds(test: &TestStore, blob_id: &str, refs: Option<i64>, bytes: i64) {
    let held = test.blob_ref_count(blob_id).await.expect("read");
    assert_eq!(held, refs, "the covers of the blob");
    let report = test.recompute_all_org_storage().await.expect("recounted");
    assert_eq!(report.total_abs_drift_bytes, 0, "no drift: {report:?}");
    let counters = test.org_storage_counters().await.expect("counters");
    assert_eq!(counters.used_bytes, bytes, "the bytes");
}

#[tokio::test]
async fn a_writer_makes_changes_and_deletes_by_role() {
    let test = common::setup().await;
    let maker = Keeper::start(&test, "maker").await;
    let ws = &maker.ws;
    let member = async |name: &str, role: Option<WorkspaceRole>| {
        let user = common::user(&test, name).await;
        if let Some(role) = role {
            let added = test.add_workspace_member(ws, &user, role).await;
            added.expect("in the workspace");
        }
        Keeper::of(&test, &user, ws)
    };
    let other = member("other", Some(WorkspaceRole::Member)).await;
    let guest = member("guest", Some(WorkspaceRole::Guest)).await;
    let stranger = member("stranger", None).await;

    let made = maker.make("Ramen").await.expect("made");
    assert_eq!((made.entry_count, made.sort_order), (0, 0));
    exact_not_found(guest.make("no").await);
    exact_not_found(stranger.make("no").await);
    let change = CatalogChange {
        title: Some("Ramen 2026".to_owned()),
        sort_order: Some(5),
        ..CatalogChange::default()
    };
    let changed = test.update_catalog(ws, &made.id, &other.user, &change, T0 + 1);
    let changed = changed.await.expect("a member changes it");
    let now = (changed.title.as_str(), changed.sort_order);
    assert_eq!(now, ("Ramen 2026", 5));

    let ichiran = draft("Ichiran", "", Some(8));
    let entry = maker.record(&made.id, &ichiran, T0).await.entry_id.clone();
    let deleted = test.delete_catalog_entry(ws, &made.id, &entry, &other.user);
    exact_not_found(deleted.await);
    exact_not_found(other.delete(&made.id).await);
    let to_admin = (WorkspaceRole::Member, WorkspaceRole::Admin);
    let changed = test.change_workspace_role(ws, &other.user, to_admin, &maker.user);
    changed.await.expect("made an administrator");
    let deleted = other.delete(&made.id).await;
    deleted.expect("an administrator deletes it");
    assert_eq!(test.list_catalogs(ws).await.expect("listed"), []);
}

#[tokio::test]
async fn a_workspace_holds_fifty_catalogs_and_no_more() {
    let test = common::setup().await;
    let maker = Keeper::start(&test, "maker").await;
    for index in 0..50 {
        maker.catalog(&format!("c{index}")).await;
    }
    let refused = maker.make("51").await;
    let is_refused = matches!(refused, Err(StoreError::Refused(_)));
    assert!(is_refused, "{refused:?}");
    let listed = test.list_catalogs(&maker.ws).await.expect("listed");
    let last = listed.last().map(|catalog| catalog.sort_order);
    assert_eq!((listed.len(), last), (50, Some(49)));
}

#[tokio::test]
async fn entries_page_by_day_and_narrow_by_every_filter() {
    let test = common::setup().await;
    let maker = Keeper::start(&test, "maker").await;
    let cafes = maker.catalog("Cafés").await;
    let books = maker.catalog("Books").await;
    let texts = |texts: &[&str]| texts.iter().map(|&text| text.to_owned()).collect();
    let seoul = CatalogEntryDraft {
        tags: texts(&["coffee", "seoul"]),
        region: "Seongsu".to_owned(),
        location: Some(CatalogLocation {
            lat: 37.54,
            lng: 127.05,
        }),
        ..draft("Café Onion", "2026-03-04", Some(9))
    };
    let tokyo = CatalogEntryDraft {
        tags: texts(&["coffee"]),
        one_liner: "NORDIC café in Shibuya".to_owned(),
        ..draft("Fuglen", "2025-11-20", Some(6))
    };
    maker.record(&cafes, &seoul, T0).await;
    maker.record(&cafes, &tokyo, T0 + 1).await;
    maker
        .record(&cafes, &draft("Someday", "", None), T0 + 2)
        .await;
    let book = draft("Pachinko", "2026-01-02", Some(10));
    maker.record(&books, &book, T0 + 3).await;
    let titles = |page: &CatalogEntryPage| {
        let titles = page.entries.iter().map(|entry| entry.title.clone());
        titles.collect::<Vec<_>>()
    };

    let mut filter = CatalogEntryFilter {
        catalog_id: Some(cafes),
        limit: 2,
        ..CatalogEntryFilter::default()
    };
    let first = maker.found(&filter).await;
    assert_eq!(titles(&first), ["Café Onion", "Fuglen"]);
    let cursor: CatalogEntryCursor = first.next_cursor.expect("more").parse().expect("ours");
    filter.after = Some(cursor);
    let second = maker.found(&filter).await;
    assert_eq!(titles(&second), ["Someday"]);
    assert_eq!(second.next_cursor, None);

    let all = || CatalogEntryFilter {
        limit: 50,
        ..CatalogEntryFilter::default()
    };
    let by_words = |words: &[&str]| CatalogEntryFilter {
        words: texts(words),
        ..all()
    };
    let by_rating = CatalogEntryFilter {
        min_rating_half: Some(7),
        ..all()
    };
    let by_tag = CatalogEntryFilter {
        tag: Some("coffee".to_owned()),
        ..all()
    };
    let by_year = CatalogEntryFilter {
        year: Some(2026),
        ..all()
    };
    let placed = CatalogEntryFilter {
        has_location: Some(true),
        ..all()
    };
    for (filter, expected, what) in [
        (by_rating, &["Café Onion", "Pachinko"][..], "rating"),
        (by_tag, &["Café Onion", "Fuglen"], "tag"),
        (by_year, &["Café Onion", "Pachinko"], "year"),
        (placed, &["Café Onion"], "place"),
        (by_words(&["nordic", "café"]), &["Fuglen"], "two words"),
        (
            by_words(&["Cafe\u{301}"]),
            &["Café Onion", "Fuglen"],
            "a word in another normal form",
        ),
        (by_words(&["seongsu"]), &["Café Onion"], "a region"),
    ] {
        assert_eq!(titles(&maker.found(&filter).await), expected, "by {what}");
    }
}

#[tokio::test]
async fn a_change_moves_clears_or_keeps_the_place() {
    let test = common::setup().await;
    let maker = Keeper::start(&test, "maker").await;
    let catalog = maker.catalog("c").await;
    let entry = maker.record(&catalog, &draft("e", "", Some(4)), T0).await;
    let set = LocationChange::Set(CatalogLocation {
        lat: 35.0,
        lng: 139.0,
    });
    let place = Some((35.0, 139.0));
    for (location, rating_half, expected, at) in [
        (set, Some(None), place, T0 + 1),
        (LocationChange::Keep, None, place, T0 + 2),
        (LocationChange::Clear, None, None, T0 + 3),
    ] {
        let change = CatalogEntryChange {
            location,
            rating_half,
            country_code: Some(Some("JP".to_owned())),
            ..CatalogEntryChange::default()
        };
        let (ws, id, user) = (&maker.ws, &entry.entry_id, &maker.user);
        let changed = test.update_catalog_entry(ws, &catalog, id, user, &change, at);
        let changed = changed.await.expect("changed");
        assert_eq!(changed.lat.zip(changed.lng), expected, "{location:?}");
        assert_eq!(changed.lat.is_some(), changed.lng.is_some());
        assert_eq!(changed.rating_half, None);
        assert_eq!(changed.country_code.as_deref(), Some("JP"));
    }
    let listed = test.list_catalogs(&maker.ws).await.expect("listed");
    assert_eq!(listed[0].placed_count, 0, "{listed:?}");
}

#[tokio::test]
async fn the_recap_counts_a_year() {
    let test = common::setup().await;
    let maker = Keeper::start(&test, "maker").await;
    let catalog = maker.catalog("c").await;
    let in_japan = |entry| CatalogEntryDraft {
        country_code: Some("JP".to_owned()),
        ..entry
    };
    let kyoto = CatalogEntryDraft {
        region: "Kyoto".to_owned(),
        location: Some(CatalogLocation {
            lat: 35.0,
            lng: 135.7,
        }),
        ..in_japan(draft("Kyoto", "2026-04-01", Some(10)))
    };
    for (entry, at) in [
        (kyoto, T0),
        (in_japan(draft("Osaka", "2026-04-20", Some(7))), T0 + 1),
        (draft("Paris", "2026-12-24", Some(7)), T0 + 2),
        (draft("Old", "2024-01-01", Some(2)), T0 + 3),
    ] {
        maker.record(&catalog, &entry, at).await;
    }
    let recap = test.catalog_recap(&maker.ws, Some(&catalog), Some(2026));
    let recap = recap.await.expect("recap");
    let counts = (recap.total_count, recap.placed_count, recap.rated_count);
    assert_eq!(counts, (3, 1, 3));
    assert_eq!(recap.average_rating_half, Some(8.0));
    assert_eq!(recap.rating_histogram, [0, 0, 0, 0, 0, 0, 2, 0, 0, 1]);
    assert_eq!(recap.monthly_counts, [0, 0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 1]);
    assert_eq!(recap.top_entries[0].title, "Kyoto");
    let country = &recap.top_countries[0];
    assert_eq!((country.name.as_str(), country.count), ("JP", 2));
    let days = (recap.first_day.as_str(), recap.last_day.as_str());
    assert_eq!(days, ("2026-04-01", "2026-12-24"));
    let all_time = test.catalog_recap(&maker.ws, None, None).await;
    assert_eq!(all_time.expect("recap").total_count, 4);
    let missing = new_id();
    exact_not_found(test.catalog_recap(&maker.ws, Some(&missing), None).await);
}

#[tokio::test]
async fn covers_are_counted_once_and_given_back_on_every_way_out() {
    let test = common::setup().await;
    let maker = Keeper::start(&test, "maker").await;
    let catalog = maker.catalog("c").await;
    let one = maker.entry(&catalog).await;
    let two = maker.entry(&catalog).await;
    let three = maker.entry(&catalog).await;
    let (a, b) = (png(1, 300), png(2, 500));
    let blob_a = one.covered(&test, &a).await;
    holds(&test, &blob_a, Some(1), 300).await;

    // Replaced: the old photo is given back, the new one counted.
    let blob_b = one.covered(&test, &b).await;
    holds(&test, &blob_a, None, 500).await;
    // The same photo again on the same entry changes nothing.
    assert_eq!(one.covered(&test, &b).await, blob_b);
    holds(&test, &blob_b, Some(1), 500).await;
    // The same photo on two more entries: one blob, counted at each.
    for entry in [&two, &three] {
        assert_eq!(entry.covered(&test, &b).await, blob_b);
    }
    holds(&test, &blob_b, Some(3), 1_500).await;

    let (ws, user) = (&maker.ws, &maker.user);
    let removed = test.remove_catalog_cover(ws, &catalog, &one.entry_id, user);
    removed.await.expect("taken off");
    let entry = test.catalog_entry(ws, &catalog, &one.entry_id).await;
    assert!(entry.expect("read").cover.is_none());
    holds(&test, &blob_b, Some(2), 1_000).await;
    let deleted = test.delete_catalog_entry(ws, &catalog, &two.entry_id, user);
    deleted.await.expect("deleted");
    holds(&test, &blob_b, Some(1), 500).await;
    maker.delete(&catalog).await.expect("deleted");
    holds(&test, &blob_b, None, 0).await;
    // The reservation of a cover of nothing is given back.
    exact_not_found(one.cover(&test, &a).await);
    holds(&test, &blob_a, None, 0).await;
}

#[tokio::test]
async fn a_purged_workspace_and_an_erased_space_give_their_covers_back() {
    let test = common::setup().await;
    let admin = Keeper::start(&test, "admin").await;
    let (ws, user) = (&admin.ws, &admin.user);
    let update = "UPDATE organization_members SET role = 'admin'";
    let update = format!("{update} WHERE user_id = '{user}'");
    assert_eq!(run(&test, update).await, 1);
    let entry = admin.entry(&admin.catalog("c").await).await;
    let blob = entry.covered(&test, &png(3, 700)).await;
    holds(&test, &blob, Some(1), 700).await;
    test.trash_workspace(ws, user).await.expect("trashed");
    test.purge_workspace(ws, i64::MAX).await.expect("purged");
    holds(&test, &blob, None, 0).await;

    // The one administrator of an organization is not erased: one who only works in it is.
    let owner = common::user(&test, "owner").await;
    let (own, own_ws) = common::in_own_space(&test, &owner).await;
    let keeper = Keeper::of(&own, &owner, &own_ws);
    let entry = keeper.entry(&keeper.catalog("mine").await).await;
    let blob = entry.covered(&own, &png(4, 900)).await;
    assert_eq!(own.blob_ref_count(&blob).await.expect("read"), Some(1));
    erase(&test, &owner, Erasing::AtOnce, T0 + 1).await;
    let left = format!("SELECT ref_count::text FROM blobs WHERE blob_id = '{blob}'");
    let left = read(&test.system(), left).await;
    assert_eq!(left, [""; 0], "the erased space's cover is given back");
    let path = BlobKey::for_id(&blob);
    let doomed = format!("SELECT state FROM loose_objects WHERE path = '{path}'");
    assert_eq!(read(&test.system(), doomed).await, ["doomed"]);
}

/// Two photos whose digests sort against their blobs: `sha256(first) > sha256(second)`,
/// and `first`, uploaded before `second`, has the lesser blob identifier.
fn inverted_digest_pngs() -> (Vec<u8>, Vec<u8>) {
    let (a, b) = (png(1, 300), png(2, 500));
    if sha256_hex(&a) > sha256_hex(&b) {
        (a, b)
    } else {
        (b, a)
    }
}

#[tokio::test]
async fn cover_replacement_and_catalog_delete_lock_blobs_in_canonical_blob_id_order() {
    let test = common::setup().await;
    let maker = Keeper::start(&test, "maker").await;
    let one = maker.catalog("one").await;
    let two = maker.catalog("two").await;
    let (bytes_a, bytes_b) = inverted_digest_pngs();
    let replaced = maker.entry(&one).await;
    let blob_a = replaced.covered(&test, &bytes_a).await;
    tokio::time::sleep(std::time::Duration::from_millis(2)).await;
    let blob_b = maker.entry(&one).await.covered(&test, &bytes_b).await;
    assert!(blob_a < blob_b, "UUIDv7 order: {blob_a} < {blob_b}");
    assert!(sha256_hex(&bytes_a) > sha256_hex(&bytes_b));
    for (bytes, blob) in [(&bytes_a, &blob_a), (&bytes_b, &blob_b)] {
        let same = maker.entry(&two).await.covered(&test, bytes).await;
        assert_eq!(same, *blob);
    }

    // Hold `blob_b` so that the deletion of the second catalog locks `blob_a` first and
    // blocks on `blob_b`. Cover replacement (`A -> B`) must also lock `blob_a` first
    // (blocking behind the deletion rather than grabbing `blob_b` first and deadlocking
    // 40P01).
    let mut gate = Gate::open(&test).await;
    gate.hold(BLOB, &blob_b).await;
    let deleting = tokio::spawn(async move { maker.delete(&two).await });
    gate.wait_for(1, &deleting).await;
    let (store, size) = (test.store.clone(), content(&bytes_b).1);
    let replacing = tokio::spawn(async move { replaced.cover(&store, &bytes_b).await });
    gate.wait_for(2, &replacing).await;
    gate.let_go().await;
    let deleted = deleting.await.expect("it ends");
    deleted.expect("delete succeeds without 40P01 deadlock");
    let replaced = replacing.await.expect("it ends");
    let replaced = replaced.expect("replace succeeds without 40P01 deadlock");
    assert_eq!(replaced, blob_b);
    holds(&test, &blob_a, None, size * 2).await;
    holds(&test, &blob_b, Some(2), size * 2).await;
}

#[tokio::test]
async fn cover_replacement_settles_reservation_before_org_storage_without_deadlock() {
    let test = common::setup().await;
    let maker = Keeper::start(&test, "maker").await;
    let catalog = maker.catalog("c").await;
    let entry = maker.entry(&catalog).await;
    let (old_bytes, new_bytes) = (png(11, 300), png(12, 500));
    let old_blob = entry.covered(&test, &old_bytes).await;
    let new_blob = maker.entry(&catalog).await.covered(&test, &new_bytes).await;

    // Reserve with `expires_at = T0`, hold `org_storage` so `reap_expired_reservations`
    // deletes `storage_reservations` first and blocks on `org_storage`, then run cover
    // replacement concurrently: it must also lock `storage_reservations` before
    // `org_storage` (failing cleanly with NotFound, never deadlocking 40P01).
    let (digest, size) = content(&new_bytes);
    let reserved = test.reserve_storage(size, CAP, T0).await;
    let reservation = reserved.expect("reservation").id;
    let mut gate = Gate::open(&test).await;
    gate.hold(STORAGE, &test.org_id).await;
    let store = test.store.clone();
    let reaping = tokio::spawn(async move { store.reap_expired_reservations(T0).await });
    gate.wait_for(1, &reaping).await;
    let (store, target) = (test.store.clone(), entry.clone());
    let replacing = tokio::spawn(async move {
        let settle = SettleReservation::new(&reservation, CAP);
        let attach = BlobAttach::CatalogCover(&target);
        let hit = store.commit_short_blob_hit(digest, size, Some(settle), Some(attach));
        hit.await
    });
    gate.wait_for(2, &replacing).await;
    gate.let_go().await;
    let reaped = reaping.await.expect("it ends").expect("reap succeeds");
    assert_eq!(reaped.count, 1);
    // The reaped reservation fails cleanly, never as 40P01.
    exact_not_found(replacing.await.expect("it ends"));
    holds(&test, &old_blob, Some(1), 800).await;

    // A live replacement racing an unrelated expired reservation succeeds with zero drift.
    let expired = test.reserve_storage(128, CAP, T0).await;
    expired.expect("expired");
    let (reaped, replaced) = tokio::join!(
        test.reap_expired_reservations(T0),
        entry.cover(&test, &new_bytes),
    );
    assert_eq!(reaped.expect("reap").count, 1);
    assert_eq!(replaced.expect("live replacement succeeds"), new_blob);
    holds(&test, &new_blob, Some(2), 1_000).await;
    holds(&test, &old_blob, None, 1_000).await;
}
