//! The references to blobs that an import counts before its transaction
//! (`staged_blob_refs`): the transaction that records a file takes its listing off, and
//! is refused without it; what is still listed is given back once, by the import or past
//! its time by the housekeeping, with its bytes, whatever process lists or releases it.
//! The housekeeping waits for no row another transaction holds, and an organization's
//! erasure takes its listings before its blobs, as the releases do. The commits of blobs
//! and the removal of their organization take turns, the commits together; no other
//! change of the organization waits for them, nor they for it.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use fvoci_model::{
    BlobKey, Block, BlockPatch, BlockType, Container, ContainerKind, ContainerVisibility,
    ContainersAndBlocks, FileRecord, OrgRole, Sha256Digest, new_id,
};
use fvoci_store::{
    BlobAttach, Creator, NewContainers, OrgDeletionAsked, OrgPurger, SettleReservation, Store,
    StoreError, Tenant,
};
use sqlx::PgConnection;
use tokio::task::JoinHandle;

use crate::common;
use crate::lock_gate::look_afresh;

/// The cap of the organization's storage in these tests.
const CAP: i64 = 1_000_000;

fn now_millis() -> i64 {
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock past epoch")
        .as_millis();
    i64::try_from(millis).expect("millis fits in i64")
}

/// Commits a blob of `size` bytes as an import stages it, its reference listed for the
/// file `file_id` until `release_after`, and returns the identifier of the blob it
/// references: an earlier blob of the same content, `seed`, if there is one.
async fn stage(
    store: &Store,
    file_id: &str,
    (size, seed): (i64, u8),
    release_after: i64,
) -> String {
    try_stage(store, file_id, (size, seed), release_after)
        .await
        .expect("the staged blob is committed")
}

/// As [`stage`], with the commit's error.
async fn try_stage(
    store: &Store,
    file_id: &str,
    (size, seed): (i64, u8),
    release_after: i64,
) -> Result<String, StoreError> {
    let blob_id = new_id();
    let path = BlobKey::for_id(&blob_id);
    let expires = now_millis() + 60_000;
    let reservation = store
        .reserve_storage(size, CAP, expires)
        .await
        .expect("reserve storage");
    store
        .mark_writing(&path, expires)
        .await
        .expect("mark writing");
    let digest = Sha256Digest::from([seed; 32]);
    let outcome = store
        .commit_uploaded_blob(
            &blob_id,
            digest,
            size,
            Some(SettleReservation::new(&reservation.id, CAP)),
            Some(BlobAttach::Staged {
                file_id,
                release_after,
            }),
        )
        .await?;
    Ok(outcome.blob_ref().blob_id.clone())
}

/// The files whose references are listed, of every organization.
async fn listed(store: &Store) -> Vec<String> {
    store
        .system()
        .texts_unchecked("SELECT file_id::text FROM staged_blob_refs ORDER BY 1")
        .await
        .expect("the listings are read")
}

/// Asks to delete the organization of `org`, named `name`, for `admin`, its 30 days over
/// at once: the housekeeping's purge ([`erase`]) then removes it, as it does in a run.
async fn ask_to_erase(org: &Store, admin: &str, name: &str, now: i64) {
    let asked = org.ask_org_deletion(admin, name, now, now).await;
    assert!(
        matches!(asked, Ok(OrgDeletionAsked::Scheduled(_))),
        "{asked:?}"
    );
}

/// The housekeeping's purge of the organization of `org`, asked to be deleted
/// ([`ask_to_erase`]), at `now`: `Some` once it removed it.
fn erase(
    org: &Store,
    now: i64,
) -> JoinHandle<Result<Option<fvoci_store::RemovedOrganization>, StoreError>> {
    let org = org.clone();
    tokio::spawn(async move { org.purge_organization(OrgPurger::Housekeeping, now).await })
}

async fn used_bytes(store: &Store) -> i64 {
    let counters = store.org_storage_counters().await.expect("counters");
    counters.used_bytes
}

/// A new board of `workspace_id` with the file `file_id` of blob `blob_id`, as an import
/// records it: its reference counted already.
async fn record_imported(
    store: &Store,
    workspace_id: &str,
    user_id: &str,
    (file_id, blob_id, size): (&str, &str, i64),
) -> Result<String, StoreError> {
    let board = Container {
        id: new_id(),
        workspace_id: workspace_id.to_owned(),
        visibility: ContainerVisibility::Private,
        kind: ContainerKind::Board,
        title: "Imported".to_owned(),
        ..Container::default()
    };
    let file = FileRecord {
        id: file_id.to_owned(),
        container_id: board.id.clone(),
        stored_name: format!("{file_id}.bin"),
        name: "photo.bin".to_owned(),
        extension: ".bin".to_owned(),
        size,
        path: BlobKey::for_id(blob_id),
        blob_id: Some(blob_id.to_owned()),
        created_at: now_millis(),
        created_by: user_id.to_owned(),
        ..FileRecord::default()
    };
    let board_id = board.id.clone();
    let mut made = ContainersAndBlocks {
        containers: vec![board],
        blocks: Vec::new(),
    };
    let files = [file];
    store
        .create_containers(
            NewContainers::whole(&mut made)
                .recording_committed_blobs(&files)
                .creator(Creator::Nobody),
            user_id,
        )
        .await
        .map_err(StoreError::from)?;
    Ok(board_id)
}

/// A reference no file took is kept, and counted by a recount, until its time; then the
/// housekeeping gives it back once, with its bytes, and the import's own release after
/// it gives back nothing.
#[tokio::test]
async fn a_reference_no_file_took_is_given_back_once_its_time_has_passed() {
    let test = common::setup().await;
    let now = now_millis();
    let files = [new_id(), new_id()];
    let mut blobs = Vec::new();
    for (file_id, seed) in files.iter().zip(1..) {
        blobs.push(stage(&test, file_id, (300, seed), now + 1_000).await);
    }
    let mut sorted = files.to_vec();
    sorted.sort();
    assert_eq!(listed(&test).await, sorted);
    assert_eq!(used_bytes(&test).await, 600);

    let report = test
        .system()
        .recompute_all_org_storage()
        .await
        .expect("recount");
    assert_eq!(report.total_abs_drift_bytes, 0, "{report:?}");
    let housekeeping = test.system();
    let early = housekeeping
        .release_lapsed_staged_blobs(&test.org_id, now)
        .await
        .expect("early");
    assert_eq!(early, (0, Vec::new()), "kept until its time");
    for blob_id in &blobs {
        assert_eq!(test.blob_ref_count(blob_id).await.expect("read"), Some(1));
    }

    let (released, zeroed) = housekeeping
        .release_lapsed_staged_blobs(&test.org_id, now + 1_000)
        .await
        .expect("released");
    assert_eq!(released, 2);
    let mut paths: Vec<String> = blobs.iter().map(|id| BlobKey::for_id(id)).collect();
    paths.sort();
    let mut zeroed = zeroed;
    zeroed.sort();
    assert_eq!(zeroed, paths, "the blobs no reference holds are doomed");
    for blob_id in &blobs {
        assert_eq!(test.blob_ref_count(blob_id).await.expect("read"), None);
    }
    assert_eq!(listed(&test).await, Vec::<String>::new());
    assert_eq!(used_bytes(&test).await, 0);

    let again = housekeeping
        .release_lapsed_staged_blobs(&test.org_id, now + 1_000)
        .await;
    assert_eq!(again.expect("nothing listed"), (0, Vec::new()));
    let by_the_import = test.release_staged_blobs(&files).await.expect("released");
    assert_eq!(
        by_the_import,
        Vec::<String>::new(),
        "nothing given back twice"
    );
    assert_eq!(used_bytes(&test).await, 0);
    test.teardown().await;
}

/// The transaction that records an imported file takes its reference's listing: neither
/// the housekeeping nor the import's release gives it back after.
#[tokio::test]
async fn a_recorded_file_takes_the_reference_listed_for_it() {
    let test = common::setup().await;
    let user_id = common::user(&test, "importer").await;
    let workspace_id = common::workspace_of(&test, &[user_id.as_str()]).await;
    let now = now_millis();
    let file_id = new_id();
    let blob_id = stage(&test, &file_id, (400, 1), now + 1_000).await;

    record_imported(&test, &workspace_id, &user_id, (&file_id, &blob_id, 400))
        .await
        .expect("the import is recorded");
    assert_eq!(listed(&test).await, Vec::<String>::new());

    let swept = test
        .system()
        .release_lapsed_staged_blobs(&test.org_id, now + 1_000)
        .await;
    assert_eq!(swept.expect("swept"), (0, Vec::new()));
    let released = test
        .release_staged_blobs(&[file_id])
        .await
        .expect("released");
    assert_eq!(released, Vec::<String>::new());
    assert_eq!(test.blob_ref_count(&blob_id).await.expect("read"), Some(1));
    assert_eq!(used_bytes(&test).await, 400);
    test.teardown().await;
}

/// A file whose reference was given back before its import's transaction is not
/// recorded: the transaction is refused, and makes nothing.
#[tokio::test]
async fn a_file_whose_reference_was_given_back_is_not_recorded() {
    let test = common::setup().await;
    let user_id = common::user(&test, "importer").await;
    let workspace_id = common::workspace_of(&test, &[user_id.as_str()]).await;
    let now = now_millis();
    let file_id = new_id();
    let blob_id = stage(&test, &file_id, (500, 1), now + 1_000).await;
    let swept = test
        .system()
        .release_lapsed_staged_blobs(&test.org_id, now + 1_000)
        .await;
    assert_eq!(swept.expect("swept").0, 1);

    let refused = record_imported(&test, &workspace_id, &user_id, (&file_id, &blob_id, 500)).await;
    assert!(
        matches!(refused, Err(StoreError::UploadGivenUp(_))),
        "{refused:?}"
    );
    let boards = test
        .system()
        .texts_unchecked("SELECT id::text FROM containers WHERE title = 'Imported'")
        .await
        .expect("the boards are read");
    assert_eq!(boards, Vec::<String>::new(), "nothing is made");
    let files = test
        .system()
        .texts_unchecked("SELECT id::text FROM files")
        .await
        .expect("the files are read");
    assert_eq!(files, Vec::<String>::new());
    assert_eq!(used_bytes(&test).await, 0);
    test.teardown().await;
}

/// Two files of an import with the same bytes reference one blob, each listed: what gives
/// the listings back, the import or the housekeeping, gives back both references and the
/// bytes of both files.
#[tokio::test]
async fn two_files_of_one_blob_give_back_both_references() {
    let test = common::setup().await;
    let now = now_millis();
    for by_the_import in [true, false] {
        let files = [new_id(), new_id()];
        let blob_id = stage(&test, &files[0], (250, 7), now + 1_000).await;
        let again = stage(&test, &files[1], (250, 7), now + 1_000).await;
        assert_eq!(
            again, blob_id,
            "the second file's bytes are the first's blob"
        );
        assert_eq!(test.blob_ref_count(&blob_id).await.expect("read"), Some(2));
        assert_eq!(used_bytes(&test).await, 500);

        let zeroed = if by_the_import {
            test.release_staged_blobs(&files).await.expect("released")
        } else {
            let swept = test
                .system()
                .release_lapsed_staged_blobs(&test.org_id, now + 1_000)
                .await;
            let (taken, zeroed) = swept.expect("swept");
            assert_eq!(taken, 2);
            zeroed
        };
        assert_eq!(
            zeroed,
            [BlobKey::for_id(&blob_id)],
            "by the import: {by_the_import}"
        );
        assert_eq!(test.blob_ref_count(&blob_id).await.expect("read"), None);
        assert_eq!(used_bytes(&test).await, 0);
        assert_eq!(listed(&test).await, Vec::<String>::new());
    }
    test.teardown().await;
}

/// How many of this test's database's connections, other than `gate`, wait for a lock.
/// `gate` may be in the transaction that holds the lock: it looks afresh each time.
async fn waiting(gate: &mut PgConnection) -> i64 {
    look_afresh(&mut *gate).await;
    sqlx::query_scalar(
        "SELECT count(*) FROM pg_stat_activity WHERE datname = current_database() \
         AND wait_event_type = 'Lock' AND pid <> pg_backend_pid()",
    )
    .fetch_one(gate)
    .await
    .expect("the waiting connections are counted")
}

/// Waits until `until` holds of the count of [`waiting`] connections, or `done` ended.
async fn wait_for(gate: &mut PgConnection, until: i64, done: &JoinHandle<impl Sized>) {
    tokio::time::timeout(Duration::from_secs(20), async {
        while waiting(gate).await < until && !done.is_finished() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the transaction reaches its wait");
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
        let admin = common::user(&test, "erased-admin").await;
        let (org_id, workspace_id) =
            common::organization(&test.scoped(Tenant::Unset), "Erased").await;
        let org = test.for_org(&org_id).expect("org");
        org.add_organization_member(&admin, OrgRole::Admin)
            .await
            .expect("join org");
        let now = now_millis();
        let (live, lapsed) = (new_id(), new_id());
        let blob_id = stage(&org, &live, (250, 9), now + 1_000).await;
        record_imported(&org, &workspace_id, &admin, (&live, &blob_id, 250))
            .await
            .expect("the live file is recorded");
        assert_eq!(stage(&org, &lapsed, (250, 9), now).await, blob_id);
        let asked = org.ask_org_deletion(&admin, "Erased", now, now).await;
        assert!(
            matches!(asked, Ok(OrgDeletionAsked::Scheduled(_))),
            "{asked:?}"
        );

        let mut gate = common::connect_past_the_store(&test.database_connection()).await;
        sqlx::query("BEGIN")
            .execute(&mut gate)
            .await
            .expect("begin");
        sqlx::query("SELECT 1 FROM blobs WHERE blob_id = $1::uuid FOR UPDATE")
            .bind(&blob_id)
            .execute(&mut gate)
            .await
            .expect("the blob is held");
        let for_erasure = org.clone();
        let erasure = tokio::spawn(async move {
            for_erasure
                .purge_organization(OrgPurger::Housekeeping, now)
                .await
        });
        wait_for(&mut gate, 1, &erasure).await;
        let for_release = org.clone();
        let release = tokio::spawn(async move {
            if by_the_import {
                let released = for_release.release_staged_blobs(&[lapsed]).await;
                released.map(|zeroed| zeroed.len())
            } else {
                let swept = for_release
                    .system()
                    .release_lapsed_staged_blobs(&org_id, now)
                    .await;
                swept.map(|(taken, _)| taken)
            }
        });
        wait_for(&mut gate, 2, &release).await;
        assert!(
            by_the_import || release.is_finished(),
            "the sweep waits for no row"
        );
        sqlx::query("ROLLBACK")
            .execute(&mut gate)
            .await
            .expect("rollback");

        let erased = erasure.await.expect("the erasure ends");
        assert!(
            matches!(erased, Ok(Some(_))),
            "by the import: {by_the_import}: {erased:?}"
        );
        let released = release.await.expect("the release ends");
        assert!(
            matches!(released, Ok(0)),
            "by the import: {by_the_import}: {released:?}"
        );
        assert_eq!(listed(&test).await, Vec::<String>::new());
        test.teardown().await;
    }
}

/// Begins a transaction on `conn` that holds the row `statement` reads of `key`.
async fn hold(conn: &mut PgConnection, statement: &str, key: &str) {
    sqlx::query("BEGIN")
        .execute(&mut *conn)
        .await
        .expect("begin");
    sqlx::query(sqlx::AssertSqlSafe(statement.to_owned()))
        .bind(key)
        .execute(&mut *conn)
        .await
        .expect("the row is held");
}

async fn let_go(conn: &mut PgConnection) {
    sqlx::query("ROLLBACK")
        .execute(conn)
        .await
        .expect("rollback");
}

/// Waits until another connection waits for what `gate`'s transaction holds, looking
/// afresh each time from inside it.
async fn wait_behind(gate: &mut PgConnection) {
    let statement = "SELECT count(*) FROM pg_stat_activity WHERE datname = current_database() \
         AND pg_backend_pid() = ANY (pg_blocking_pids(pid))";
    tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            look_afresh(&mut *gate).await;
            let behind: i64 = sqlx::query_scalar(statement)
                .fetch_one(&mut *gate)
                .await
                .expect("the waiting connections are read");
            if behind > 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("a connection waits for the gate");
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
    let admin = common::user(&test, "erased-admin").await;
    let (org_id, workspace_id) = common::organization(&test.scoped(Tenant::Unset), "Erased").await;
    let org = test.for_org(&org_id).expect("org");
    org.add_organization_member(&admin, OrgRole::Admin)
        .await
        .expect("join org");
    let now = now_millis();
    let mut blobs = Vec::new();
    for seed in [8, 9] {
        let file_id = new_id();
        let blob_id = stage(&org, &file_id, (250, seed), now + 1_000).await;
        record_imported(&org, &workspace_id, &admin, (&file_id, &blob_id, 250))
            .await
            .expect("the live file is recorded");
        blobs.push((blob_id, seed));
    }
    blobs.sort();
    let (first_blob, later_seed) = (blobs[0].0.clone(), blobs[1].1);
    ask_to_erase(&org, &admin, "Erased", now).await;

    let mut gate = common::connect_past_the_store(&test.database_connection()).await;
    let mut storage = common::connect_past_the_store(&test.database_connection()).await;
    let blob = "SELECT 1 FROM blobs WHERE blob_id = $1::uuid FOR UPDATE";
    hold(&mut gate, blob, &first_blob).await;
    let erasure = erase(&org, now);
    wait_for(&mut gate, 1, &erasure).await;
    let file_id = new_id();
    let (for_import, file) = (org.clone(), file_id.clone());
    let import =
        tokio::spawn(
            async move { try_stage(&for_import, &file, (250, later_seed), now + 1_000).await },
        );
    wait_for(&mut gate, 2, &import).await;
    let org_storage = "SELECT 1 FROM org_storage WHERE org_id = $1::uuid FOR UPDATE";
    hold(&mut storage, org_storage, &org_id).await;
    let_go(&mut gate).await;
    wait_behind(&mut storage).await;
    let before = waiting(&mut storage).await;
    let for_release = org.clone();
    let release = tokio::spawn(async move { for_release.release_staged_blobs(&[file_id]).await });
    wait_for(&mut storage, before + 1, &release).await;
    let_go(&mut storage).await;

    let erased = erasure.await.expect("the erasure ends");
    assert!(matches!(erased, Ok(Some(_))), "{erased:?}");
    let released = release.await.expect("the release ends");
    assert_eq!(released.expect("the release"), Vec::<String>::new());
    let imported = import.await.expect("the import ends");
    assert!(
        matches!(imported, Err(StoreError::NotFound(_))),
        "{imported:?}"
    );
    assert_eq!(listed(&test).await, Vec::<String>::new());
    test.teardown().await;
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
    let admin = common::user(&test, "erased-admin").await;
    let (org_id, workspace_id) = common::organization(&test.scoped(Tenant::Unset), "Erased").await;
    let org = test.for_org(&org_id).expect("org");
    org.add_organization_member(&admin, OrgRole::Admin)
        .await
        .expect("join org");
    let mut board = Container {
        id: new_id(),
        workspace_id,
        visibility: ContainerVisibility::Open,
        title: "board".to_owned(),
        ..Container::default()
    };
    org.insert_container(&mut board, &admin)
        .await
        .expect("the board is stored");
    let mut card = Block {
        id: new_id(),
        container_id: board.id.clone(),
        block_type: BlockType::Card,
        title: "card".to_owned(),
        ..Block::default()
    };
    org.insert_block(&mut card, &admin)
        .await
        .expect("the card is stored");
    let now = now_millis();
    ask_to_erase(&org, &admin, "Erased", now).await;

    let mut gate = common::connect_past_the_store(&test.database_connection()).await;
    let block = "SELECT 1 FROM blocks WHERE id = $1::uuid FOR UPDATE";
    hold(&mut gate, block, &card.id).await;
    let (for_change, card_id, changer) = (org.clone(), card.id.clone(), admin.clone());
    let change = tokio::spawn(async move {
        let patch = BlockPatch {
            title: Some("changed".to_owned()),
            ..BlockPatch::default()
        };
        for_change.patch_block(&card_id, &patch, &changer).await
    });
    wait_for(&mut gate, 1, &change).await;
    let erasure = erase(&org, now);
    wait_for(&mut gate, 2, &erasure).await;
    let_go(&mut gate).await;

    let patched = change.await.expect("the change ends");
    assert!(patched.is_ok(), "{patched:?}");
    let erased = erasure.await.expect("the erasure ends");
    assert!(matches!(erased, Ok(Some(_))), "{erased:?}");
    test.teardown().await;
}

/// Sweeps the lapsed listings of the organization `org_id` at `now`, and fails if the
/// sweep waits for a row.
async fn sweep(store: &Store, org_id: &str, now: i64) -> (usize, Vec<String>) {
    let housekeeping = store.system();
    let swept = housekeeping.release_lapsed_staged_blobs(org_id, now);
    tokio::time::timeout(Duration::from_secs(10), swept)
        .await
        .expect("the sweep waits for no row")
        .expect("the sweep ends")
}

/// The housekeeping's sweep of an organization's lapsed listings waits for no row
/// another transaction holds: the listing whose blob is held stays listed while the
/// others are given back, and none is while the organization's storage is held. The
/// next sweep gives back what was held.
#[tokio::test]
async fn a_sweep_leaves_what_another_transaction_holds_and_gives_back_the_rest() {
    let test = common::setup().await;
    let now = now_millis();
    let (held, free) = (new_id(), new_id());
    let held_blob = stage(&test, &held, (100, 3), now).await;
    let free_blob = stage(&test, &free, (200, 4), now).await;
    let mut gate = common::connect_past_the_store(&test.database_connection()).await;
    let lock = async |gate: &mut PgConnection, statement: &str, key: &str| {
        sqlx::query("BEGIN")
            .execute(&mut *gate)
            .await
            .expect("begin");
        sqlx::query(sqlx::AssertSqlSafe(statement.to_owned()))
            .bind(key)
            .execute(&mut *gate)
            .await
            .expect("the row is held");
    };

    lock(
        &mut gate,
        "SELECT 1 FROM blobs WHERE blob_id = $1::uuid FOR UPDATE",
        &held_blob,
    )
    .await;
    let swept = sweep(&test, &test.org_id, now).await;
    assert_eq!(swept, (1, vec![BlobKey::for_id(&free_blob)]));
    assert_eq!(listed(&test).await, std::slice::from_ref(&held));
    assert_eq!(used_bytes(&test).await, 100);
    sqlx::query("ROLLBACK")
        .execute(&mut gate)
        .await
        .expect("rollback");

    let storage = "SELECT 1 FROM org_storage WHERE org_id = $1::uuid FOR UPDATE";
    lock(&mut gate, storage, &test.org_id).await;
    assert_eq!(sweep(&test, &test.org_id, now).await, (0, Vec::new()));
    assert_eq!(listed(&test).await, std::slice::from_ref(&held));
    sqlx::query("ROLLBACK")
        .execute(&mut gate)
        .await
        .expect("rollback");

    let swept = sweep(&test, &test.org_id, now).await;
    assert_eq!(swept, (1, vec![BlobKey::for_id(&held_blob)]));
    assert_eq!(listed(&test).await, Vec::<String>::new());
    assert_eq!(used_bytes(&test).await, 0);
    test.teardown().await;
}

/// A listing another transaction is taking off: the sweep passes it, and gives back the
/// rest at once; the next one gives it back once it is let go of.
#[tokio::test]
async fn a_sweep_passes_a_listing_another_transaction_holds() {
    let test = common::setup().await;
    let now = now_millis();
    let (held, free) = (new_id(), new_id());
    let held_blob = stage(&test, &held, (100, 3), now).await;
    let free_blob = stage(&test, &free, (200, 4), now).await;
    let mut gate = common::connect_past_the_store(&test.database_connection()).await;
    let listing = "SELECT 1 FROM staged_blob_refs WHERE file_id = $1::uuid FOR UPDATE";
    hold(&mut gate, listing, &held).await;
    let swept = sweep(&test, &test.org_id, now).await;
    assert_eq!(swept, (1, vec![BlobKey::for_id(&free_blob)]));
    assert_eq!(listed(&test).await, std::slice::from_ref(&held));
    let_go(&mut gate).await;

    let swept = sweep(&test, &test.org_id, now).await;
    assert_eq!(swept, (1, vec![BlobKey::for_id(&held_blob)]));
    assert_eq!(listed(&test).await, Vec::<String>::new());
    assert_eq!(used_bytes(&test).await, 0);
    test.teardown().await;
}

/// The sweep's transaction held open after its read, at the doom of a blob it gives
/// back, whose place another transaction is marking: the listing of a blob it passed,
/// which another transaction holds, is not locked by it, and is taken at once
/// (`NOWAIT`). The blob it gives back, listed by two files, is given back whole and
/// doomed once.
#[tokio::test]
async fn a_sweep_leaves_the_listings_it_passes_unlocked() {
    let test = common::setup().await;
    let now = now_millis();
    let (held, first, second) = (new_id(), new_id(), new_id());
    let held_blob = stage(&test, &held, (100, 3), now).await;
    let free_blob = stage(&test, &first, (200, 4), now).await;
    assert_eq!(stage(&test, &second, (200, 4), now).await, free_blob);
    let mut gate = common::connect_past_the_store(&test.database_connection()).await;
    hold(&mut gate, BLOB, &held_blob).await;
    let mut marking = common::connect_past_the_store(&test.database_connection()).await;
    let mark = "INSERT INTO loose_objects (org_id, path, state, created_at, retry_at) \
         VALUES ($1::uuid, $2, 'writing', now(), now())";
    sqlx::query("BEGIN")
        .execute(&mut marking)
        .await
        .expect("begin");
    sqlx::query(mark)
        .bind(&test.org_id)
        .bind(BlobKey::for_id(&free_blob))
        .execute(&mut marking)
        .await
        .expect("the place is marked");
    let mut watch = watcher(&test).await;
    let housekeeping = test.system();
    let org_id = test.org_id.clone();
    let swept =
        tokio::spawn(async move { housekeeping.release_lapsed_staged_blobs(&org_id, now).await });
    wait_for(&mut watch, 1, &swept).await;
    assert!(!swept.is_finished(), "the sweep waits for the mark");
    let listing = "SELECT 1 FROM staged_blob_refs WHERE file_id = $1::uuid FOR UPDATE NOWAIT";
    let taken = sqlx::query(listing).bind(&held).execute(&mut watch).await;
    assert!(
        taken.is_ok(),
        "the sweep holds the listing it passed: {taken:?}"
    );
    let_go(&mut marking).await;

    let swept = swept.await.expect("the sweep ends");
    assert_eq!(
        swept.expect("the sweep"),
        (2, vec![BlobKey::for_id(&free_blob)])
    );
    let_go(&mut gate).await;
    assert_eq!(listed(&test).await, [held]);
    assert_eq!(used_bytes(&test).await, 100);
    test.teardown().await;
}

/// A thousand listings of a blob another transaction holds come before one of a blob
/// that none does: the sweep passes them, uncounted, in the order of the files, and
/// gives the last one back.
#[tokio::test]
async fn a_sweep_reads_on_past_a_thousand_listings_of_a_held_blob() {
    let test = common::setup().await;
    let now = now_millis();
    let held_blob = stage(&test, &new_id(), (100, 3), now).await;
    let mut more: Vec<String> = (0..1_000).map(|_| new_id()).collect();
    more.sort();
    let last = new_id();
    assert!(more.iter().all(|file| *file < last), "{last}");
    let free_blob = stage(&test, &last, (200, 4), now).await;
    let mut gate = common::connect_past_the_store(&test.database_connection()).await;
    sqlx::query(
        "INSERT INTO staged_blob_refs (org_id, file_id, blob_id, release_after) \
         SELECT $1::uuid, file::uuid, $2::uuid, now() - interval '1 hour' \
         FROM unnest($3::text[]) AS file",
    )
    .bind(&test.org_id)
    .bind(&held_blob)
    .bind(&more)
    .execute(&mut gate)
    .await
    .expect("the listings are stored");
    let blob = "SELECT 1 FROM blobs WHERE blob_id = $1::uuid FOR UPDATE";
    hold(&mut gate, blob, &held_blob).await;

    let swept = sweep(&test, &test.org_id, now).await;
    assert_eq!(swept, (1, vec![BlobKey::for_id(&free_blob)]));
    assert_eq!(listed(&test).await.len(), 1_001);
    assert_eq!(used_bytes(&test).await, 100);
    let_go(&mut gate).await;
    test.teardown().await;
}

const BLOB: &str = "SELECT 1 FROM blobs WHERE blob_id = $1::uuid FOR UPDATE";

/// A connection that counts the waiting ones ([`wait_for`]) in no transaction of its
/// own: a transaction reads the list of connections once, and misses those the pool
/// opens after.
async fn watcher(test: &common::TestStore) -> PgConnection {
    common::connect_past_the_store(&test.database_connection()).await
}

/// A new organization with an administrator: its handle, its identifier, its first
/// workspace's and the administrator's.
async fn administered(test: &common::TestStore, name: &str) -> (Store, String, String, String) {
    let admin = common::user(test, &format!("{name}-admin")).await;
    let (org_id, workspace_id) = common::organization(&test.scoped(Tenant::Unset), name).await;
    let org = test.for_org(&org_id).expect("org");
    org.add_organization_member(&admin, OrgRole::Admin)
        .await
        .expect("join org");
    (org, org_id, workspace_id, admin)
}

/// A blob committed while a purge of a trashed workspace holds the organization's row
/// (`org_admin::hold_organization_row`, `FOR NO KEY UPDATE`), as the changes of its
/// members, teams, diaries and links do too: the commit takes the turn of the
/// organization's blobs, which none of them takes, and waits for none of them. The
/// purge is held at the blob of a file it gives back, after the organization's row.
#[tokio::test]
async fn a_commit_waits_for_no_purge_that_holds_the_organizations_row() {
    let test = common::setup().await;
    let admin = common::user(&test, "purging-admin").await;
    let workspace_id = common::workspace_of(&test, &[admin.as_str()]).await;
    let now = now_millis();
    let file_id = new_id();
    let blob_id = stage(&test, &file_id, (300, 5), now + 1_000).await;
    record_imported(&test, &workspace_id, &admin, (&file_id, &blob_id, 300))
        .await
        .expect("the file is recorded");
    test.trash_workspace(&workspace_id, &admin)
        .await
        .expect("the workspace is trashed");
    let mut gate = common::connect_past_the_store(&test.database_connection()).await;
    hold(&mut gate, BLOB, &blob_id).await;
    let mut watch = watcher(&test).await;
    let for_purge = test.for_org(&test.org_id).expect("org");
    let purge =
        tokio::spawn(async move { for_purge.purge_workspace(&workspace_id, i64::MAX).await });
    wait_for(&mut watch, 1, &purge).await;
    let org_row = "SELECT 1 FROM organizations WHERE id = $1::uuid FOR SHARE NOWAIT";
    let shared = sqlx::query(org_row)
        .bind(&test.org_id)
        .execute(&mut watch)
        .await
        .expect_err("the purge holds the organization's row");
    let code = shared
        .as_database_error()
        .and_then(sqlx::error::DatabaseError::code);
    assert_eq!(code.as_deref(), Some("55P03"), "{shared}");

    let committed_file = new_id();
    let committing = stage(&test, &committed_file, (100, 3), now + 1_000);
    let committed = tokio::time::timeout(Duration::from_secs(10), committing).await;
    assert!(!purge.is_finished(), "the purge waits for its blob");
    let_go(&mut gate).await;
    assert!(committed.is_ok(), "the commit waits for the purge");
    let purged = purge.await.expect("the purge ends");
    assert!(purged.is_ok(), "{purged:?}");
    assert!(listed(&test).await.contains(&committed_file));
    test.teardown().await;
}

/// Two blobs committed into one organization at once: each takes the turn of its blobs
/// shared, so one that waits for a blob another transaction holds keeps no other commit
/// waiting.
#[tokio::test]
async fn commits_into_one_organization_wait_for_each_other_never() {
    let test = common::setup().await;
    let now = now_millis();
    let held_blob = stage(&test, &new_id(), (100, 3), now + 1_000).await;
    let mut gate = common::connect_past_the_store(&test.database_connection()).await;
    hold(&mut gate, BLOB, &held_blob).await;
    let mut watch = watcher(&test).await;
    let (store, file) = (test.for_org(&test.org_id).expect("org"), new_id());
    let waiting_commit =
        tokio::spawn(async move { try_stage(&store, &file, (100, 3), now + 1_000).await });
    wait_for(&mut watch, 1, &waiting_commit).await;
    let other_file = new_id();
    let other = stage(&test, &other_file, (200, 4), now + 1_000);
    let other = tokio::time::timeout(Duration::from_secs(10), other).await;
    assert!(other.is_ok(), "the other commit waits for the first");
    assert!(
        !waiting_commit.is_finished(),
        "the first waits for its blob"
    );
    let_go(&mut gate).await;
    let first = waiting_commit.await.expect("the first commit ends");
    assert_eq!(first.expect("the first commit"), held_blob);
    test.teardown().await;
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
    let (org, _, _, admin) = administered(&test, "removed").await;
    let now = now_millis();
    let held_blob = stage(&org, &new_id(), (100, 3), now + 1_000).await;
    ask_to_erase(&org, &admin, "removed", now).await;
    let mut gate = common::connect_past_the_store(&test.database_connection()).await;
    hold(&mut gate, BLOB, &held_blob).await;
    let mut watch = watcher(&test).await;
    let (for_first, file) = (org.clone(), new_id());
    let first =
        tokio::spawn(async move { try_stage(&for_first, &file, (100, 3), now + 1_000).await });
    wait_for(&mut watch, 1, &first).await;
    let erasure = erase(&org, now);
    wait_for(&mut watch, 2, &erasure).await;
    let (for_later, file) = (org.clone(), new_id());
    let later =
        tokio::spawn(async move { try_stage(&for_later, &file, (200, 4), now + 1_000).await });
    wait_for(&mut watch, 3, &later).await;
    assert!(
        !later.is_finished(),
        "the later commit waits behind the removal"
    );
    let_go(&mut gate).await;

    let first = first.await.expect("the first commit ends");
    assert_eq!(first.expect("the first commit"), held_blob);
    let erased = erasure.await.expect("the erasure ends");
    assert!(matches!(erased, Ok(Some(_))), "{erased:?}");
    let later = later.await.expect("the later commit ends");
    assert!(matches!(later, Err(StoreError::NotFound(_))), "{later:?}");
    assert_eq!(listed(&test).await, Vec::<String>::new());
    test.teardown().await;
}

/// A blob committed through a handle of every organization, which names none whose
/// blobs' turn it could take: refused before it takes any lock or writes anything. The
/// mark of the upload, which a commit takes away first, is held meanwhile, and the
/// refusal waits for it not; the mark is still there after, for the commit through the
/// organization's handle.
#[tokio::test]
async fn a_commit_through_a_handle_of_every_organization_is_refused() {
    let test = common::setup().await;
    let (blob_id, file_id) = (new_id(), new_id());
    let path = BlobKey::for_id(&blob_id);
    let expires = now_millis() + 60_000;
    test.mark_writing(&path, expires)
        .await
        .expect("mark writing");
    let digest = Sha256Digest::from([6; 32]);
    let staged = || BlobAttach::Staged {
        file_id: &file_id,
        release_after: expires,
    };
    let mut gate = common::connect_past_the_store(&test.database_connection()).await;
    let mark = "SELECT 1 FROM loose_objects WHERE path = $1 FOR UPDATE";
    hold(&mut gate, mark, &path).await;
    let every = test.system();
    let refusals = async {
        let uploaded = every.commit_uploaded_blob(&blob_id, digest, 100, None, Some(staged()));
        let hit = every.commit_short_blob_hit(digest, 100, None, Some(staged()));
        let empty = every.commit_empty_blob(None, Some(staged()));
        (
            uploaded.await.map(|_| ()),
            hit.await.map(|_| ()),
            empty.await.map(|_| ()),
        )
    };
    let refusals = tokio::time::timeout(Duration::from_secs(10), refusals)
        .await
        .expect("the refusals wait for no row");
    let_go(&mut gate).await;
    for refused in [refusals.0, refusals.1, refusals.2] {
        assert!(
            matches!(refused, Err(StoreError::NoOrganization)),
            "{refused:?}"
        );
    }
    assert_eq!(listed(&test).await, Vec::<String>::new());
    let committed = test
        .commit_uploaded_blob(&blob_id, digest, 100, None, Some(staged()))
        .await
        .expect("the mark is there, and the commit through the organization's handle goes");
    assert_eq!(committed.blob_ref().blob_id, blob_id);
    assert_eq!(listed(&test).await, [file_id]);
    test.teardown().await;
}
