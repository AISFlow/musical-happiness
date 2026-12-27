//! The references to blobs that an import counts before its transaction
//! (`staged_blob_refs`): the transaction that records a file takes its listing off, and
//! is refused without it; what is still listed is given back once, by the import or past
//! its time by the housekeeping, with its bytes, whatever process lists or releases it.
//! The housekeeping waits for no row another transaction holds, and an organization's
//! erasure takes its listings before its blobs, as the releases do. The commits of blobs
//! and the removal of their organization take turns, the commits together; no other
//! change of the organization waits for them, nor they for it.

use std::ops::Deref;
use std::time::Duration;

use fvoci_model::{
    BlobKey, BlockPatch, BlockType, Container, ContainerKind, ContainerVisibility,
    ContainersAndBlocks, FileRecord, OrgRole, Sha256Digest, new_id,
};
use fvoci_store::{
    BlobAttach, Creator, NewContainers, OrgDeletionAsked, OrgPurger, RemovedOrganization,
    SettleReservation, Store, StoreError, Tenant,
};
use sqlx::PgConnection;
use tokio::task::JoinHandle;

use crate::calls::read;
use crate::common::{self, TestStore};
use crate::lock_gate::look_afresh;
use crate::rows::new_block;

/// The cap of the organization's storage in these tests.
const CAP: i64 = 1_000_000;

/// The blobs of an organization, whose imports begin at `now` and are given a second.
#[derive(Clone)]
struct Blobs {
    store: Store,
    org_id: String,
    now: i64,
    later: i64,
}

impl Deref for Blobs {
    type Target = Store;

    fn deref(&self) -> &Store {
        &self.store
    }
}

impl Blobs {
    async fn start() -> (TestStore, Self) {
        let test = common::setup().await;
        let blobs = Self::of(test.for_org(&test.org_id).expect("org"), &test.org_id);
        (test, blobs)
    }

    fn of(store: Store, org_id: &str) -> Self {
        let now = store.now_millis();
        Self {
            store,
            org_id: org_id.to_owned(),
            now,
            later: now + 1_000,
        }
    }

    /// Commits a blob of `size` bytes as an import stages it, its reference listed for the
    /// file `file_id` until `release_after`, and returns the identifier of the blob it
    /// references: an earlier blob of the same content, `seed`, if there is one.
    async fn try_stage(
        &self,
        file_id: &str,
        (size, seed): (i64, u8),
        release_after: i64,
    ) -> Result<String, StoreError> {
        let blob_id = new_id();
        let expires = self.now + 60_000;
        let reserved = self.reserve_storage(size, CAP, expires).await;
        let reservation = reserved.expect("reserve storage").id;
        let marked = self.mark_writing(&BlobKey::for_id(&blob_id), expires).await;
        marked.expect("mark writing");
        let digest = Sha256Digest::from([seed; 32]);
        let settle = SettleReservation::new(&reservation, CAP);
        let staged = BlobAttach::Staged {
            file_id,
            release_after,
        };
        let committed =
            self.commit_uploaded_blob(&blob_id, digest, size, Some(settle), Some(staged));
        Ok(committed.await?.blob_ref().blob_id.clone())
    }

    /// As [`Blobs::try_stage`], which succeeds.
    async fn stage(&self, file_id: &str, content: (i64, u8), release_after: i64) -> String {
        let staged = self.try_stage(file_id, content, release_after).await;
        staged.expect("the staged blob is committed")
    }

    /// As [`Blobs::try_stage`], under way beside the test.
    fn staging(&self, file_id: &str, content: (i64, u8)) -> JoinHandle<Result<String, StoreError>> {
        let (blobs, file_id) = (self.clone(), file_id.to_owned());
        tokio::spawn(async move { blobs.try_stage(&file_id, content, blobs.later).await })
    }

    /// The files whose references are listed, of every organization.
    async fn listed(&self) -> Vec<String> {
        let listed = "SELECT file_id::text FROM staged_blob_refs ORDER BY 1";
        read(&self.system(), listed).await
    }

    /// Asserts which files' references are listed, and the bytes the organization uses.
    async fn holds(&self, files: &[&str], bytes: i64) {
        let mut files = files.to_vec();
        files.sort_unstable();
        assert_eq!(self.listed().await, files, "the listings");
        let counters = self.org_storage_counters().await.expect("counters");
        assert_eq!(counters.used_bytes, bytes, "the bytes");
    }

    async fn refs(&self, blob_id: &str) -> Option<i64> {
        self.blob_ref_count(blob_id).await.expect("read")
    }

    /// The housekeeping's sweep of the listings that lapsed by `at`, which waits for no
    /// row: how many it gave back, and the objects to delete.
    async fn sweep(&self, at: i64) -> (usize, Vec<String>) {
        let housekeeping = self.system();
        let swept = housekeeping.release_lapsed_staged_blobs(&self.org_id, at);
        let swept = tokio::time::timeout(Duration::from_secs(10), swept).await;
        let (released, mut zeroed) = swept.expect("in time").expect("the sweep ends");
        zeroed.sort();
        (released, zeroed)
    }

    /// What the import itself gives back: the objects to delete.
    async fn release(&self, files: &[String]) -> Vec<String> {
        let released = self.release_staged_blobs(files).await;
        released.expect("released")
    }

    /// Asks to delete the organization named `name` for `admin`, its 30 days over at once:
    /// the housekeeping's purge ([`Blobs::erase`]) then removes it, as it does in a run.
    async fn ask_to_erase(&self, admin: &str, name: &str) {
        let asked = self.ask_org_deletion(admin, name, self.now, self.now).await;
        let is_scheduled = matches!(asked, Ok(OrgDeletionAsked::Scheduled(_)));
        assert!(is_scheduled, "{asked:?}");
    }

    /// The housekeeping's purge of the organization, asked to be deleted: `Some` once it
    /// removed it.
    fn erase(&self) -> JoinHandle<Result<Option<RemovedOrganization>, StoreError>> {
        let (org, now) = (self.clone(), self.now);
        tokio::spawn(async move { org.purge_organization(OrgPurger::Housekeeping, now).await })
    }

    /// Records a new board of the workspace with the file `file_id` of blob `blob_id`, as
    /// an import does: its reference counted already.
    async fn record(
        &self,
        (workspace_id, user_id): (&str, &str),
        (file_id, blob_id, size): (&str, &str, i64),
    ) -> Result<(), StoreError> {
        let board = Container {
            id: new_id(),
            workspace_id: workspace_id.to_owned(),
            visibility: ContainerVisibility::Private,
            kind: ContainerKind::Board,
            title: "Imported".to_owned(),
            ..Container::default()
        };
        let files = [FileRecord {
            id: file_id.to_owned(),
            container_id: board.id.clone(),
            stored_name: format!("{file_id}.bin"),
            name: "photo.bin".to_owned(),
            extension: ".bin".to_owned(),
            size,
            path: BlobKey::for_id(blob_id),
            blob_id: Some(blob_id.to_owned()),
            created_at: self.now,
            created_by: user_id.to_owned(),
            ..FileRecord::default()
        }];
        let mut made = ContainersAndBlocks {
            containers: vec![board],
            blocks: Vec::new(),
        };
        let made = NewContainers::whole(&mut made)
            .recording_committed_blobs(&files)
            .creator(Creator::Nobody);
        let recorded = self.create_containers(made, user_id).await;
        recorded.map(drop).map_err(StoreError::from)
    }

    /// Stages a blob and records a file of it: the blob.
    async fn import(&self, place: (&str, &str), content: (i64, u8)) -> String {
        let file_id = new_id();
        let blob_id = self.stage(&file_id, content, self.later).await;
        let recorded = self.record(place, (&file_id, &blob_id, content.0)).await;
        recorded.expect("the import is recorded");
        blob_id
    }
}

/// The organization "Erased" of a test with its administrator: its blobs, its workspace
/// and the administrator.
async fn administered(test: &TestStore) -> (Blobs, String, String) {
    let admin = common::user(test, "erased-admin").await;
    let unset = test.scoped(Tenant::Unset);
    let (org_id, workspace_id) = common::organization(&unset, "Erased").await;
    let org = test.for_org(&org_id).expect("org");
    let joined = org.add_organization_member(&admin, OrgRole::Admin).await;
    joined.expect("join org");
    (Blobs::of(org, &org_id), workspace_id, admin)
}

/// A connection of the test's own. As a gate it holds rows in a transaction; as a watch,
/// in none of its own, it counts the connections that wait: a transaction reads the list
/// of connections once, and misses those the pool opens after, unless it looks afresh.
pub(crate) struct Gate(PgConnection);

pub(crate) const BLOB: &str = "SELECT 1 FROM blobs WHERE blob_id = $1::uuid FOR UPDATE";
pub(crate) const STORAGE: &str = "SELECT 1 FROM org_storage WHERE org_id = $1::uuid FOR UPDATE";
const LISTING: &str = "SELECT 1 FROM staged_blob_refs WHERE file_id = $1::uuid FOR UPDATE";

impl Gate {
    pub(crate) async fn open(test: &TestStore) -> Self {
        Self(common::connect_past_the_store(&test.database_connection()).await)
    }

    /// Runs the statement with this key.
    async fn run(&mut self, statement: &str, key: &str) -> Result<(), sqlx::Error> {
        let statement = sqlx::query(sqlx::AssertSqlSafe(statement.to_owned()));
        statement.bind(key).execute(&mut self.0).await.map(drop)
    }

    async fn begin(&mut self) {
        let begun = sqlx::query("BEGIN").execute(&mut self.0).await;
        begun.expect("begin");
    }

    /// Begins a transaction that holds the row the statement reads of `key`.
    pub(crate) async fn hold(&mut self, statement: &str, key: &str) {
        self.begin().await;
        self.run(statement, key).await.expect("the row is held");
    }

    pub(crate) async fn let_go(&mut self) {
        let ended = sqlx::query("ROLLBACK").execute(&mut self.0).await;
        ended.expect("rollback");
    }

    async fn count(&mut self, statement: &'static str) -> i64 {
        look_afresh(&mut self.0).await;
        let counted = sqlx::query_scalar(statement).fetch_one(&mut self.0).await;
        counted.expect("the waiting connections are counted")
    }

    /// How many other connections of this test's database wait for a lock.
    async fn waiting(&mut self) -> i64 {
        let waiting = "SELECT count(*) FROM pg_stat_activity WHERE datname = current_database() \
             AND wait_event_type = 'Lock' AND pid <> pg_backend_pid()";
        self.count(waiting).await
    }

    /// Waits until so many connections wait for a lock, the task's the last of them: one
    /// that ends before it waited is a failure.
    pub(crate) async fn wait_for(&mut self, until: i64, task: &JoinHandle<impl Sized>) {
        self.wait_for_or_end(until, task).await;
        assert!(
            !task.is_finished(),
            "it ended and was not the {until}. to wait"
        );
    }

    /// Waits until so many connections wait for a lock, or `done` ended: for what passes a
    /// row that is held (`SKIP LOCKED`).
    async fn wait_for_or_end(&mut self, until: i64, done: &JoinHandle<impl Sized>) {
        let waits = async {
            while self.waiting().await < until && !done.is_finished() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        };
        let waits = tokio::time::timeout(Duration::from_secs(20), waits).await;
        waits.expect("the transaction reaches its wait");
    }

    /// Waits until another connection waits for what this one's transaction holds.
    async fn wait_behind(&mut self) {
        let behind = "SELECT count(*) FROM pg_stat_activity WHERE datname = current_database() \
             AND pg_backend_pid() = ANY (pg_blocking_pids(pid))";
        let waits = async {
            while self.count(behind).await == 0 {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        };
        let waits = tokio::time::timeout(Duration::from_secs(20), waits).await;
        waits.expect("a connection waits for the gate");
    }
}

/// The answer of what was under way beside the test.
async fn ended<T>(task: JoinHandle<T>) -> T {
    task.await.expect("it runs to its end")
}

/// Asserts that the housekeeping's purge removed the organization.
async fn removed(erasure: JoinHandle<Result<Option<RemovedOrganization>, StoreError>>) {
    let erased = ended(erasure).await;
    assert!(matches!(erased, Ok(Some(_))), "{erased:?}");
}

/// A reference no file took is kept, and counted by a recount, until its time; then the
/// housekeeping gives it back once, with its bytes, and the import's own release after
/// it gives back nothing.
#[tokio::test]
async fn a_reference_no_file_took_is_given_back_once_its_time_has_passed() {
    let (test, blobs) = Blobs::start().await;
    let files = [new_id(), new_id()];
    let one = blobs.stage(&files[0], (300, 1), blobs.later).await;
    let other = blobs.stage(&files[1], (300, 2), blobs.later).await;
    blobs.holds(&[&files[0], &files[1]], 600).await;
    let recount = test.system().recompute_all_org_storage().await;
    let recount = recount.expect("recount");
    assert_eq!(recount.total_abs_drift_bytes, 0, "{recount:?}");
    let early = blobs.sweep(blobs.now).await;
    assert_eq!(early, (0, Vec::new()), "kept until its time");
    for blob in [&one, &other] {
        assert_eq!(blobs.refs(blob).await, Some(1));
    }

    let mut paths = vec![BlobKey::for_id(&one), BlobKey::for_id(&other)];
    paths.sort();
    let swept = blobs.sweep(blobs.later).await;
    assert_eq!(swept, (2, paths), "the blobs no reference holds are doomed");
    for blob in [&one, &other] {
        assert_eq!(blobs.refs(blob).await, None);
    }
    blobs.holds(&[], 0).await;
    let again = blobs.sweep(blobs.later).await;
    assert_eq!(again, (0, Vec::new()), "nothing listed");
    assert_eq!(blobs.release(&files).await, [""; 0], "nothing twice");
    blobs.holds(&[], 0).await;
}

/// The transaction that records an imported file takes its reference's listing: neither
/// the housekeeping nor the import's release gives it back after.
#[tokio::test]
async fn a_recorded_file_takes_the_reference_listed_for_it() {
    let (test, blobs) = Blobs::start().await;
    let user = common::user(&test, "importer").await;
    let workspace = common::workspace_of(&test, &[&user]).await;
    let file = new_id();
    let blob = blobs.stage(&file, (400, 1), blobs.later).await;
    let recorded = blobs.record((&workspace, &user), (&file, &blob, 400)).await;
    recorded.expect("the import is recorded");
    blobs.holds(&[], 400).await;
    assert_eq!(blobs.sweep(blobs.later).await, (0, Vec::new()));
    assert_eq!(blobs.release(&[file]).await, [""; 0]);
    assert_eq!(blobs.refs(&blob).await, Some(1));
    blobs.holds(&[], 400).await;
}

/// A file whose reference was given back before its import's transaction is not
/// recorded: the transaction is refused, and makes nothing.
#[tokio::test]
async fn a_file_whose_reference_was_given_back_is_not_recorded() {
    let (test, blobs) = Blobs::start().await;
    let user = common::user(&test, "importer").await;
    let workspace = common::workspace_of(&test, &[&user]).await;
    let file = new_id();
    let blob = blobs.stage(&file, (500, 1), blobs.later).await;
    assert_eq!(blobs.sweep(blobs.later).await.0, 1);
    let refused = blobs.record((&workspace, &user), (&file, &blob, 500)).await;
    let is_given_up = matches!(refused, Err(StoreError::UploadGivenUp(_)));
    assert!(is_given_up, "{refused:?}");
    for made in [
        "SELECT id::text FROM containers WHERE title = 'Imported'",
        "SELECT id::text FROM files",
    ] {
        assert_eq!(read(&test.system(), made).await, [""; 0], "{made}");
    }
    blobs.holds(&[], 0).await;
}

/// Two files of an import with the same bytes reference one blob, each listed: what gives
/// the listings back, the import or the housekeeping, gives back both references and the
/// bytes of both files.
#[tokio::test]
async fn two_files_of_one_blob_give_back_both_references() {
    let (_test, blobs) = Blobs::start().await;
    for by_the_import in [true, false] {
        let files = [new_id(), new_id()];
        let blob = blobs.stage(&files[0], (250, 7), blobs.later).await;
        let again = blobs.stage(&files[1], (250, 7), blobs.later).await;
        assert_eq!(again, blob, "the second file's bytes are the first's blob");
        assert_eq!(blobs.refs(&blob).await, Some(2));
        blobs.holds(&[&files[0], &files[1]], 500).await;
        let zeroed = if by_the_import {
            blobs.release(&files).await
        } else {
            let (taken, zeroed) = blobs.sweep(blobs.later).await;
            assert_eq!(taken, 2);
            zeroed
        };
        let expected = [BlobKey::for_id(&blob)];
        assert_eq!(zeroed, expected, "by the import: {by_the_import}");
        assert_eq!(blobs.refs(&blob).await, None);
        blobs.holds(&[], 0).await;
    }
}

/// An organization purged while one of its lapsed listings is given back, whose blob a
/// live file of the organization shares: the purge takes the listing before the blob,
/// as both releases do, so one waits for the other and neither is a deadlock's victim.
/// The blob is held meanwhile, so that the purge comes to it first and the release
/// after it; the housekeeping's sweep passes the listing the purge holds, and ends
/// before the blob is let go of.
#[tokio::test]
async fn an_erasure_and_a_release_of_a_shared_blob_take_it_in_one_order() {
    for by_the_import in [true, false] {
        let test = common::setup().await;
        let (org, workspace, admin) = administered(&test).await;
        let blob = org.import((&workspace, &admin), (250, 9)).await;
        let lapsed = new_id();
        assert_eq!(org.stage(&lapsed, (250, 9), org.now).await, blob);
        org.ask_to_erase(&admin, "Erased").await;

        let mut gate = Gate::open(&test).await;
        gate.hold(BLOB, &blob).await;
        let erasure = org.erase();
        gate.wait_for(1, &erasure).await;
        let releasing = org.clone();
        let release = tokio::spawn(async move {
            if by_the_import {
                releasing.release(&[lapsed]).await.len()
            } else {
                releasing.sweep(releasing.now).await.0
            }
        });
        gate.wait_for_or_end(2, &release).await;
        let has_ended = release.is_finished();
        assert_eq!(
            has_ended, !by_the_import,
            "the sweep alone waits for no row"
        );
        gate.let_go().await;
        removed(erasure).await;
        assert_eq!(ended(release).await, 0, "by the import: {by_the_import}");
        assert_eq!(org.listed().await, [""; 0]);
    }
}

/// An import's blob committed into an organization under erasure: the commit takes the
/// turn of the organization's blobs before any lock, so it waits for the erasure and is
/// refused once the organization is gone, listing nothing, and the import's release finds
/// nothing to take. The erasure is held at a blob that sorts before the import's, once it has read
/// the listings, and then at the organization's storage, once it holds the import's
/// blob: so that the release comes while it does.
#[tokio::test]
async fn an_import_committing_into_an_organization_under_erasure_waits_and_lists_nothing() {
    let test = common::setup().await;
    let (org, workspace, admin) = administered(&test).await;
    let mut blobs = Vec::new();
    for seed in [8, 9] {
        blobs.push((org.import((&workspace, &admin), (250, seed)).await, seed));
    }
    blobs.sort();
    let (first_blob, later_seed) = (&blobs[0].0, blobs[1].1);
    org.ask_to_erase(&admin, "Erased").await;

    let mut gate = Gate::open(&test).await;
    let mut storage = Gate::open(&test).await;
    gate.hold(BLOB, first_blob).await;
    let erasure = org.erase();
    gate.wait_for(1, &erasure).await;
    let file = new_id();
    let import = org.staging(&file, (250, later_seed));
    gate.wait_for(2, &import).await;
    storage.hold(STORAGE, &org.org_id).await;
    gate.let_go().await;
    storage.wait_behind().await;
    // The import has listed nothing yet: its release waits for neither of the two.
    let released = tokio::time::timeout(Duration::from_secs(10), org.release(&[file])).await;
    assert_eq!(released.expect("it waits for nothing"), [""; 0]);
    assert!(!erasure.is_finished(), "the erasure waits for the storage");
    assert!(!import.is_finished(), "the import waits for the erasure");
    storage.let_go().await;

    removed(erasure).await;
    let imported = ended(import).await;
    let is_refused = matches!(imported, Err(StoreError::NotFound(_)));
    assert!(is_refused, "{imported:?}");
    assert_eq!(org.listed().await, [""; 0]);
}

/// A card of an organization changed while the organization is erased: the change,
/// which refers to the organization as it records the card's line (`FOR KEY SHARE`),
/// ends, and so does the erasure, which waits for the board the change holds. The
/// erasure holds the organization's row `FOR NO KEY UPDATE`: held against every
/// reference (`FOR UPDATE`), it would be a deadlock's victim here. The card is held
/// meanwhile, so that the change holds its board when the erasure comes.
#[tokio::test]
async fn an_erasure_lets_a_change_of_a_card_under_way_end() {
    let test = common::setup().await;
    let (org, workspace, admin) = administered(&test).await;
    let board = &common::create_test_boards(&org, &workspace, &admin, 1).await[0].id;
    let mut card = [new_block(board, "", BlockType::Card)];
    common::insert_blocks(&org, &mut card, &admin).await;
    org.ask_to_erase(&admin, "Erased").await;

    let mut gate = Gate::open(&test).await;
    let block = "SELECT 1 FROM blocks WHERE id = $1::uuid FOR UPDATE";
    gate.hold(block, &card[0].id).await;
    let changing = org.clone();
    let change = tokio::spawn(async move {
        let patch = BlockPatch {
            title: Some("changed".to_owned()),
            ..BlockPatch::default()
        };
        changing.patch_block(&card[0].id, &patch, &admin).await
    });
    gate.wait_for(1, &change).await;
    let erasure = org.erase();
    gate.wait_for(2, &erasure).await;
    gate.let_go().await;
    let changed = ended(change).await;
    assert!(changed.is_ok(), "{changed:?}");
    removed(erasure).await;
}

/// The housekeeping's sweep of an organization's lapsed listings waits for no row
/// another transaction holds: the listing whose blob is held, or that another transaction
/// is taking off, stays listed while the others are given back, and none is while the
/// organization's storage is held. The next sweep gives back what was held.
#[tokio::test]
async fn a_sweep_leaves_what_another_transaction_holds_and_gives_back_the_rest() {
    let (test, blobs) = Blobs::start().await;
    let mut gate = Gate::open(&test).await;
    for statement in [BLOB, LISTING] {
        let (held, free) = (new_id(), new_id());
        let held_blob = blobs.stage(&held, (100, 3), blobs.now).await;
        let free_blob = blobs.stage(&free, (200, 4), blobs.now).await;
        let key = if statement == BLOB { &held_blob } else { &held };
        gate.hold(statement, key).await;
        let swept = blobs.sweep(blobs.now).await;
        assert_eq!(swept, (1, vec![BlobKey::for_id(&free_blob)]), "{statement}");
        blobs.holds(&[&held], 100).await;
        gate.let_go().await;

        gate.hold(STORAGE, &blobs.org_id).await;
        assert_eq!(blobs.sweep(blobs.now).await, (0, Vec::new()));
        blobs.holds(&[&held], 100).await;
        gate.let_go().await;

        let swept = blobs.sweep(blobs.now).await;
        assert_eq!(swept, (1, vec![BlobKey::for_id(&held_blob)]), "{statement}");
        blobs.holds(&[], 0).await;
    }
}

/// The sweep's transaction held open after its read, at the doom of a blob it gives
/// back, whose place another transaction is marking: the listing of a blob it passed,
/// which another transaction holds, is not locked by it, and is taken at once
/// (`NOWAIT`). The blob it gives back, listed by two files, is given back whole and
/// doomed once.
#[tokio::test]
async fn a_sweep_leaves_the_listings_it_passes_unlocked() {
    let (test, blobs) = Blobs::start().await;
    let (held, first, second) = (new_id(), new_id(), new_id());
    let held_blob = blobs.stage(&held, (100, 3), blobs.now).await;
    let free_blob = blobs.stage(&first, (200, 4), blobs.now).await;
    assert_eq!(blobs.stage(&second, (200, 4), blobs.now).await, free_blob);
    let mut gate = Gate::open(&test).await;
    gate.hold(BLOB, &held_blob).await;
    let mut marking = Gate::open(&test).await;
    let free_path = BlobKey::for_id(&free_blob);
    let mark = format!(
        "INSERT INTO loose_objects (org_id, path, state, created_at, retry_at) \
         VALUES ($1::uuid, '{free_path}', 'writing', now(), now())"
    );
    marking.hold(&mark, &blobs.org_id).await;
    let mut watch = Gate::open(&test).await;
    let sweeping = blobs.clone();
    let swept = tokio::spawn(async move { sweeping.sweep(sweeping.now).await });
    // The sweep waits for the mark.
    watch.wait_for(1, &swept).await;
    let taken = watch.run(&format!("{LISTING} NOWAIT"), &held).await;
    taken.expect("the sweep does not hold the listing it passed");
    marking.let_go().await;
    assert_eq!(ended(swept).await, (2, vec![free_path]));
    gate.let_go().await;
    blobs.holds(&[&held], 100).await;
}

/// A thousand listings of a blob another transaction holds come before one of a blob
/// that none does: the sweep passes them, uncounted, in the order of the files, and
/// gives the last one back.
#[tokio::test]
async fn a_sweep_reads_on_past_a_thousand_listings_of_a_held_blob() {
    let (test, blobs) = Blobs::start().await;
    let held_blob = blobs.stage(&new_id(), (100, 3), blobs.now).await;
    let more: Vec<String> = (0..1_000).map(|_| new_id()).collect();
    let last = new_id();
    assert!(more.iter().all(|file| *file < last), "{last}");
    let free_blob = blobs.stage(&last, (200, 4), blobs.now).await;
    let mut gate = Gate::open(&test).await;
    let listings = sqlx::query(
        "INSERT INTO staged_blob_refs (org_id, file_id, blob_id, release_after) \
         SELECT $1::uuid, file::uuid, $2::uuid, now() - interval '1 hour' \
         FROM unnest($3::text[]) AS file",
    );
    let listings = listings.bind(&blobs.org_id).bind(&held_blob).bind(&more);
    let listed = listings.execute(&mut gate.0).await;
    listed.expect("the listings are stored");
    gate.hold(BLOB, &held_blob).await;
    let swept = blobs.sweep(blobs.now).await;
    assert_eq!(swept, (1, vec![BlobKey::for_id(&free_blob)]));
    let left = blobs.listed().await;
    assert_eq!((left.len(), left.contains(&last)), (1_001, false));
    let left: Vec<&str> = left.iter().map(String::as_str).collect();
    blobs.holds(&left, 100).await;
}

/// A blob committed while a purge of a trashed workspace holds the organization's row
/// (`org_admin::hold_organization_row`, `FOR NO KEY UPDATE`), as the changes of its
/// members, teams, diaries and links do too: the commit takes the turn of the
/// organization's blobs, which none of them takes, and waits for none of them. The
/// purge is held at the blob of a file it gives back, after the organization's row.
#[tokio::test]
async fn a_commit_waits_for_no_purge_that_holds_the_organizations_row() {
    let (test, blobs) = Blobs::start().await;
    let admin = common::user(&test, "purging-admin").await;
    let workspace = common::workspace_of(&test, &[&admin]).await;
    let blob = blobs.import((&workspace, &admin), (300, 5)).await;
    let trashed = test.trash_workspace(&workspace, &admin).await;
    trashed.expect("the workspace is trashed");
    let mut gate = Gate::open(&test).await;
    gate.hold(BLOB, &blob).await;
    let mut watch = Gate::open(&test).await;
    let purging = blobs.clone();
    let purge = tokio::spawn(async move { purging.purge_workspace(&workspace, i64::MAX).await });
    watch.wait_for(1, &purge).await;
    let row = "SELECT 1 FROM organizations WHERE id = $1::uuid FOR SHARE NOWAIT";
    let shared = watch.run(row, &blobs.org_id).await;
    let shared = shared.expect_err("the purge holds the organization's row");
    let is_locked = shared
        .as_database_error()
        .is_some_and(|error| error.code().as_deref() == Some("55P03"));
    assert!(is_locked, "{shared}");

    let file = new_id();
    let committing = blobs.stage(&file, (100, 3), blobs.later);
    let committed = tokio::time::timeout(Duration::from_secs(10), committing).await;
    assert!(!purge.is_finished(), "the purge waits for its blob");
    gate.let_go().await;
    assert!(committed.is_ok(), "the commit waits for the purge");
    let purged = ended(purge).await;
    assert!(purged.is_ok(), "{purged:?}");
    assert!(blobs.listed().await.contains(&file));
}

/// Two blobs committed into one organization at once: each takes the turn of its blobs
/// shared, so one that waits for a blob another transaction holds keeps no other commit
/// waiting.
#[tokio::test]
async fn commits_into_one_organization_wait_for_each_other_never() {
    let (test, blobs) = Blobs::start().await;
    let held_blob = blobs.stage(&new_id(), (100, 3), blobs.later).await;
    let mut gate = Gate::open(&test).await;
    gate.hold(BLOB, &held_blob).await;
    let mut watch = Gate::open(&test).await;
    let first = blobs.staging(&new_id(), (100, 3));
    watch.wait_for(1, &first).await;
    let file = new_id();
    let other = blobs.stage(&file, (200, 4), blobs.later);
    let other = tokio::time::timeout(Duration::from_secs(10), other).await;
    assert!(other.is_ok(), "the other commit waits for the first");
    assert!(!first.is_finished(), "the first waits for its blob");
    gate.let_go().await;
    assert_eq!(ended(first).await.expect("committed"), held_blob);
}

/// A removal of an organization asked for while a commit is under way waits for it, and
/// a commit that comes after the removal was asked for waits behind the removal, so that
/// commits that keep coming do not keep it waiting: that later commit then finds the
/// organization gone, and is refused, listing nothing. A shared advisory lock asked for
/// after an exclusive one that waits queues behind it; a row's `FOR SHARE` does not, and
/// passed the removal here.
#[tokio::test]
async fn a_commit_after_a_removal_was_asked_for_waits_behind_it() {
    let test = common::setup().await;
    let (org, _, admin) = administered(&test).await;
    let held_blob = org.stage(&new_id(), (100, 3), org.later).await;
    org.ask_to_erase(&admin, "Erased").await;
    let mut gate = Gate::open(&test).await;
    gate.hold(BLOB, &held_blob).await;
    let mut watch = Gate::open(&test).await;
    let first = org.staging(&new_id(), (100, 3));
    watch.wait_for(1, &first).await;
    let erasure = org.erase();
    watch.wait_for(2, &erasure).await;
    let later = org.staging(&new_id(), (200, 4));
    // It waits behind the removal.
    watch.wait_for(3, &later).await;
    gate.let_go().await;

    assert_eq!(ended(first).await.expect("committed"), held_blob);
    removed(erasure).await;
    let later = ended(later).await;
    assert!(matches!(later, Err(StoreError::NotFound(_))), "{later:?}");
    assert_eq!(org.listed().await, [""; 0]);
}

/// A blob committed through a handle of every organization, which names none whose
/// blobs' turn it could take: refused before it takes any lock or writes anything. The
/// mark of the upload, which a commit takes away first, is held meanwhile, and the
/// refusal waits for it not; the mark is still there after, for the commit through the
/// organization's handle.
#[tokio::test]
async fn a_commit_through_a_handle_of_every_organization_is_refused() {
    let (test, blobs) = Blobs::start().await;
    let (blob_id, file_id) = (new_id(), new_id());
    let path = BlobKey::for_id(&blob_id);
    let expires = blobs.now + 60_000;
    let marked = blobs.mark_writing(&path, expires).await;
    marked.expect("mark writing");
    let digest = Sha256Digest::from([6; 32]);
    let staged = || {
        Some(BlobAttach::Staged {
            file_id: &file_id,
            release_after: expires,
        })
    };
    let mut gate = Gate::open(&test).await;
    let mark = "SELECT 1 FROM loose_objects WHERE path = $1 FOR UPDATE";
    gate.hold(mark, &path).await;
    let every = test.system();
    let refusals = async {
        let uploaded = every.commit_uploaded_blob(&blob_id, digest, 100, None, staged());
        let hit = every.commit_short_blob_hit(digest, 100, None, staged());
        let empty = every.commit_empty_blob(None, staged());
        [
            uploaded.await.map(drop),
            hit.await.map(drop),
            empty.await.map(drop),
        ]
    };
    let refusals = tokio::time::timeout(Duration::from_secs(10), refusals).await;
    gate.let_go().await;
    for refused in refusals.expect("the refusals wait for no row") {
        let is_refused = matches!(refused, Err(StoreError::NoOrganization));
        assert!(is_refused, "{refused:?}");
    }
    assert_eq!(blobs.listed().await, [""; 0]);
    let committed = blobs.commit_uploaded_blob(&blob_id, digest, 100, None, staged());
    let committed = committed.await.expect("the mark is there still");
    assert_eq!(committed.blob_ref().blob_id, blob_id);
    assert_eq!(blobs.listed().await, [file_id]);
}
