//! Integration tests for atomic per-organization logical storage reservation (`org_storage`,
//! `storage_reservations`), drift reconciliation, and content-addressed blob deduplication
//! (`blobs` `ref_count` under `SELECT ... FOR UPDATE`).

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use fvoci_model::{BlobKey, FileRecord, Sha256Digest, new_id};
use fvoci_store::{BlobCommitOutcome, StoreError};
use tokio::sync::Barrier;

use crate::common;

fn now_millis() -> i64 {
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock past epoch")
        .as_millis();
    i64::try_from(millis).expect("millis fits in i64")
}

async fn loose_paths(store: &fvoci_store::Store) -> Vec<String> {
    store
        .system()
        .loose_objects()
        .await
        .expect("list loose objects")
        .into_iter()
        .map(|row| row.path)
        .collect()
}

fn staged_file_record(
    container_id: &str,
    stored_name: &str,
    size: i64,
    path: String,
    user_id: &str,
) -> FileRecord {
    let ext = stored_name
        .rfind('.')
        .map_or(".bin", |idx| &stored_name[idx..]);
    FileRecord {
        id: new_id(),
        container_id: container_id.to_owned(),
        stored_name: stored_name.to_owned(),
        name: stored_name.to_owned(),
        extension: ext.to_owned(),
        size,
        path,
        created_at: now_millis(),
        created_by: user_id.to_owned(),
        ..FileRecord::default()
    }
}

async fn commit_test_file_blob(
    store: &fvoci_store::Store,
    container_id: &str,
    stored_name: &str,
    digest: Sha256Digest,
    size: i64,
    cap: i64,
    user_id: &str,
) -> (String, String) {
    let expires = now_millis() + 60_000;
    let blob_id = new_id();
    let path = BlobKey::for_id(&blob_id);
    let res = store
        .reserve_storage(size, cap, expires)
        .await
        .expect("reserve storage");
    store
        .mark_writing(&path, expires)
        .await
        .expect("mark writing");
    let file = staged_file_record(container_id, stored_name, size, path.clone(), user_id);
    store
        .commit_uploaded_blob(
            &blob_id,
            digest,
            size,
            Some(fvoci_store::SettleReservation::new(&res.id, cap)),
            Some(fvoci_store::BlobAttach::File {
                file: &file,
                complete_upload: None,
            }),
        )
        .await
        .expect("commit uploaded blob");
    (blob_id, path)
}

/// Two connections racing for the last room in `org_storage` serialize on the conditional
/// `UPDATE`: strictly one wins and the loser receives `StoreError::StorageFull`.
#[tokio::test]
async fn two_connections_racing_for_last_quota_room_allow_only_one() {
    let test = common::setup().await;
    let store = &test.store;
    let user_id = common::user(store, "race-user").await;
    let ws = common::workspace(store).await;
    let board = &common::create_test_boards(store, &ws, &user_id, 1).await[0];

    // Seed 400 committed logical bytes so only 600 bytes remain under cap = 1000.
    let existing = FileRecord {
        id: new_id(),
        container_id: board.id.clone(),
        stored_name: "seed.bin".to_owned(),
        path: format!("blobs/{}", new_id()),
        name: "seed.bin".to_owned(),
        extension: ".bin".to_owned(),
        size: 400,
        created_at: now_millis(),
        created_by: user_id.clone(),
        ..FileRecord::default()
    };
    store.save_file_record(&existing).await.unwrap();
    let initial = store.org_storage_counters().await.unwrap();
    assert_eq!((initial.used_bytes, initial.reserved_bytes), (400, 0));

    let barrier = Arc::new(Barrier::new(2));
    let expires = now_millis() + 60_000;
    let mut handles = Vec::new();
    for _ in 0..2 {
        let s = store.clone();
        let b = Arc::clone(&barrier);
        handles.push(tokio::spawn(async move {
            b.wait().await;
            s.reserve_storage(500, 1_000, expires).await
        }));
    }
    let mut winners = Vec::new();
    let mut full_errors = 0_usize;
    for handle in handles {
        match handle.await.unwrap() {
            Ok(res) => winners.push(res),
            Err(StoreError::StorageFull { limit }) => {
                assert_eq!(limit, 1_000);
                full_errors += 1;
            }
            Err(other) => panic!("unexpected error in quota race: {other:?}"),
        }
    }
    assert_eq!(winners.len(), 1, "strictly one racing reservation must win");
    assert_eq!(
        full_errors, 1,
        "strictly one racing reservation must fail with StorageFull"
    );

    let during = store.org_storage_counters().await.unwrap();
    assert_eq!((during.used_bytes, during.reserved_bytes), (400, 500));

    // Settle converts 500 reserved into 450 actual used bytes.
    store
        .settle_storage_reservation(&winners[0].id, 450, 1_000)
        .await
        .unwrap();
    let settled = store.org_storage_counters().await.unwrap();
    assert_eq!((settled.used_bytes, settled.reserved_bytes), (850, 0));

    // Reserve remaining 150, then release idempotently twice.
    let tail = store.reserve_storage(150, 1_000, expires).await.unwrap();
    assert_eq!(
        store.org_storage_counters().await.unwrap().reserved_bytes,
        150
    );
    assert!(store.release_storage_reservation(&tail.id).await.unwrap());
    assert!(!store.release_storage_reservation(&tail.id).await.unwrap());
    assert_eq!(
        store.org_storage_counters().await.unwrap().reserved_bytes,
        0
    );

    test.teardown().await;
}

/// Concurrent identical blob uploads serialize cleanly under `blobs` (`org_id`, `sha256`):
/// one inserts, the others increment `ref_count` and doom their duplicate UUID objects;
/// purging their containers down to zero references deletes the `blobs` row and dooms the
/// canonical key.
#[tokio::test]
async fn concurrent_identical_blob_commits_and_ref_count_zero_deletion() {
    let test = common::setup().await;
    let store = &test.store;
    let user_id = common::user(store, "dedup-user").await;
    let ws = common::workspace(store).await;
    let boards = common::create_test_boards(store, &ws, &user_id, 4).await;
    let digest = Sha256Digest::from([0xAB; 32]);
    let size = 12_345_i64;
    let cap = 10_000_000_i64;
    let expires = now_millis() + 60_000;

    let barrier = Arc::new(Barrier::new(4));
    let mut handles = Vec::new();
    for (idx, board) in boards.iter().enumerate() {
        let s = store.clone();
        let b = Arc::clone(&barrier);
        let board_id = board.id.clone();
        let uid = user_id.clone();
        handles.push(tokio::spawn(async move {
            let res = s.reserve_storage(size, cap, expires).await.unwrap();
            let blob_id = new_id();
            let path = BlobKey::for_id(&blob_id);
            s.mark_writing(&path, expires).await.unwrap();
            let file = staged_file_record(&board_id, &format!("dup-{idx}.bin"), size, path, &uid);
            b.wait().await;
            let attach = fvoci_store::BlobAttach::File {
                file: &file,
                complete_upload: None,
            };
            s.commit_uploaded_blob(
                &blob_id,
                digest,
                size,
                Some(fvoci_store::SettleReservation::new(&res.id, cap)),
                Some(attach),
            )
            .await
            .unwrap()
        }));
    }

    let mut inserted = 0_usize;
    let mut deduplicated = Vec::new();
    let mut canonical_id = None;
    for handle in handles {
        let outcome = handle.await.unwrap();
        let blob = outcome.blob_ref().clone();
        match &canonical_id {
            None => canonical_id = Some(blob.blob_id),
            Some(expected) => assert_eq!(&blob.blob_id, expected, "all share one canonical blob"),
        }
        match outcome {
            BlobCommitOutcome::Inserted(_) => inserted += 1,
            BlobCommitOutcome::Deduplicated { discard_path, .. } => deduplicated.push(discard_path),
        }
    }
    assert_eq!(inserted, 1, "exactly one racer inserts the canonical blob");
    assert_eq!(
        deduplicated.len(),
        3,
        "other three racers deduplicate onto it"
    );

    // Logical bytes reflect 4 references (not 1 physical copy).
    let counters = store.org_storage_counters().await.unwrap();
    assert_eq!(
        (counters.used_bytes, counters.reserved_bytes),
        (size * 4, 0)
    );

    // All three duplicate UUID paths are doomed in loose_objects.
    let loose = loose_paths(store).await;
    for dup in &deduplicated {
        assert!(
            loose.contains(dup),
            "duplicate {dup} doomed in loose_objects"
        );
    }

    // Purging 3 of 4 containers keeps the canonical blob alive; the 4th dooms it.
    let cid = canonical_id.unwrap();
    let canonical_path = BlobKey::for_id(&cid);
    assert_eq!(store.blob_ref_count(&cid).await.unwrap(), Some(4));
    for (idx, board) in boards.iter().take(3).enumerate() {
        store.delete_container(&board.id, &user_id).await.unwrap();
        store.system().purge_trash(i64::MAX).await.unwrap();
        assert_eq!(
            store.blob_ref_count(&cid).await.unwrap(),
            Some(3 - i64::try_from(idx).unwrap()),
            "ref_count still > 0"
        );
        assert!(!loose_paths(store).await.contains(&canonical_path));
    }
    store
        .delete_container(&boards[3].id, &user_id)
        .await
        .unwrap();
    store.system().purge_trash(i64::MAX).await.unwrap();
    assert_eq!(store.blob_ref_count(&cid).await.unwrap(), None);
    assert!(
        loose_paths(store).await.contains(&canonical_path),
        "hitting ref_count 0 dooms canonical blob path"
    );
    assert_eq!(store.org_storage_counters().await.unwrap().used_bytes, 0);

    test.teardown().await;
}

/// Housekeeping drift reconciliation recomputes `org_storage` from source tables, repairs
/// injected drift, and reports exact deltas (then reports zero drift on the next pass).
#[tokio::test]
async fn recompute_all_org_storage_fixes_injected_drift_and_reports_delta() {
    let test = common::setup().await;
    let store = &test.store;
    let user_id = common::user(store, "drift-user").await;
    let ws = common::workspace(store).await;
    let board = &common::create_test_boards(store, &ws, &user_id, 1).await[0];

    let file = FileRecord {
        id: new_id(),
        container_id: board.id.clone(),
        stored_name: "f.bin".to_owned(),
        path: format!("blobs/{}", new_id()),
        name: "f.bin".to_owned(),
        extension: ".bin".to_owned(),
        size: 1_234,
        created_at: now_millis(),
        created_by: user_id,
        ..FileRecord::default()
    };
    store.save_file_record(&file).await.unwrap();
    let _res = store
        .reserve_storage(567, 100_000, now_millis() + 60_000)
        .await
        .unwrap();

    // Inject deliberate drift into org_storage.
    store
        .system()
        .execute_unchecked("UPDATE org_storage SET used_bytes = 999999, reserved_bytes = 888888")
        .await
        .unwrap();

    let report = store.system().recompute_all_org_storage().await.unwrap();
    assert!(report.orgs_fixed >= 1, "drift must be repaired: {report:?}");
    assert!(
        report.total_abs_drift_bytes > 0,
        "drift bytes reported: {report:?}"
    );

    let fixed = store.org_storage_counters().await.unwrap();
    assert_eq!((fixed.used_bytes, fixed.reserved_bytes), (1_234, 567));

    let clean = store.system().recompute_all_org_storage().await.unwrap();
    assert_eq!(clean.orgs_fixed, 0, "second pass has zero drift: {clean:?}");
    assert_eq!(clean.total_abs_drift_bytes, 0);

    test.teardown().await;
}

/// Reaping expired reservations deletes past-due rows and returns their reserved bytes
/// while leaving active reservations intact.
#[tokio::test]
async fn reap_expired_reservations_returns_bytes_to_org_storage() {
    let test = common::setup().await;
    let store = &test.store;
    let now = now_millis();

    let _expired = store
        .reserve_storage(300, 10_000, now - 5_000)
        .await
        .unwrap();
    let _live = store
        .reserve_storage(200, 10_000, now + 60_000)
        .await
        .unwrap();
    assert_eq!(
        store.org_storage_counters().await.unwrap().reserved_bytes,
        500
    );

    let reaped = store.system().reap_expired_reservations(now).await.unwrap();
    assert_eq!((reaped.count, reaped.bytes), (1, 300));
    assert_eq!(
        store.org_storage_counters().await.unwrap().reserved_bytes,
        200
    );

    test.teardown().await;
}

/// Committing a blob with an attached `files` row whose container is missing rolls back
/// the entire transaction atomically (no orphan blob row, no settled quota, reservation
/// remains untouched for release).
#[tokio::test]
async fn commit_uploaded_blob_with_missing_container_rolls_back_atomically() {
    let test = common::setup().await;
    let store = &test.store;
    let cap = 100_000_i64;
    let size = 4_096_i64;
    let expires = now_millis() + 60_000;
    let res = store.reserve_storage(size, cap, expires).await.unwrap();
    let blob_id = new_id();
    let path = BlobKey::for_id(&blob_id);
    store.mark_writing(&path, expires).await.unwrap();
    let missing_file = FileRecord {
        id: new_id(),
        container_id: new_id(),
        stored_name: "missing.bin".to_owned(),
        name: "missing.bin".to_owned(),
        extension: ".bin".to_owned(),
        size,
        path: path.clone(),
        created_at: now_millis(),
        ..FileRecord::default()
    };
    let err = store
        .commit_uploaded_blob(
            &blob_id,
            Sha256Digest::from([0xCD; 32]),
            size,
            Some(fvoci_store::SettleReservation::new(&res.id, cap)),
            Some(fvoci_store::BlobAttach::File {
                file: &missing_file,
                complete_upload: None,
            }),
        )
        .await
        .expect_err("missing container must fail commit");
    assert!(err.is_not_found(), "expected NotFound, got {err:?}");
    assert_eq!(
        store.blob_ref_count(&blob_id).await.unwrap(),
        None,
        "blob row rolled back with files insert"
    );
    let counters = store.org_storage_counters().await.unwrap();
    assert_eq!(
        (counters.used_bytes, counters.reserved_bytes),
        (0, size),
        "reservation stays untouched until caller releases it"
    );
    assert!(
        store.release_storage_reservation(&res.id).await.unwrap(),
        "caller can still release the reservation"
    );
    test.teardown().await;
}

/// If housekeeping dooms a slow upload's `writing` mark before `commit_uploaded_blob` runs,
/// the commit fails with `StoreError::UploadGivenUp` rather than registering a blob row whose
/// object GC is about to delete.
#[tokio::test]
async fn commit_uploaded_blob_fails_when_writing_mark_was_doomed() {
    let test = common::setup().await;
    let store = &test.store;
    let cap = 100_000_i64;
    let size = 1_024_i64;
    let now = now_millis();
    let res = store
        .reserve_storage(size, cap, now + 60_000)
        .await
        .unwrap();
    let blob_id = new_id();
    let path = BlobKey::for_id(&blob_id);
    store.mark_writing(&path, now - 1_000).await.unwrap();
    assert_eq!(store.system().doom_stale_writing(now).await.unwrap(), 1);
    let err = store
        .commit_uploaded_blob(
            &blob_id,
            Sha256Digest::from([0xEF; 32]),
            size,
            Some(fvoci_store::SettleReservation::new(&res.id, cap)),
            None,
        )
        .await
        .expect_err("doomed writing mark must refuse commit");
    assert!(
        matches!(err, StoreError::UploadGivenUp(_)),
        "expected UploadGivenUp, got {err:?}"
    );
    assert_eq!(store.blob_ref_count(&blob_id).await.unwrap(), None);
    assert_eq!(store.org_storage_counters().await.unwrap().used_bytes, 0);
    assert!(store.release_storage_reservation(&res.id).await.unwrap());
    test.teardown().await;
}

/// `Store::save_file_record` rejects blob-backed records so callers cannot bypass
/// `blobs.ref_count` accounting.
#[tokio::test]
async fn save_file_record_rejects_blob_backed_file() {
    let test = common::setup().await;
    let store = &test.store;
    let user_id = common::user(store, "blob-guard-user").await;
    let ws = common::workspace(store).await;
    let board = &common::create_test_boards(store, &ws, &user_id, 1).await[0];
    let blob_id = new_id();
    let record = FileRecord {
        id: new_id(),
        container_id: board.id.clone(),
        stored_name: "bad.bin".to_owned(),
        path: BlobKey::for_id(&blob_id),
        name: "bad.bin".to_owned(),
        extension: ".bin".to_owned(),
        size: 16,
        created_at: now_millis(),
        created_by: user_id,
        blob_id: Some(blob_id),
        ..FileRecord::default()
    };
    let err = store
        .save_file_record(&record)
        .await
        .expect_err("blob-backed save_file_record must fail");
    assert!(
        matches!(err, StoreError::InvalidInput(_)),
        "expected InvalidInput, got {err:?}"
    );
    test.teardown().await;
}

/// Concurrent `add_file_version` writes on two boards sharing the same `blobs` row must not
/// deadlock on `FOR KEY SHARE` -> `FOR UPDATE` upgrades.
#[tokio::test]
async fn concurrent_file_versions_sharing_blob_do_not_deadlock() {
    let test = common::setup().await;
    let store = &test.store;
    let user_id = common::user(store, "ver-race-user").await;
    let ws = common::workspace(store).await;
    let boards = common::create_test_boards(store, &ws, &user_id, 2).await;
    let size = 64_i64;
    let cap = 1_000_000_i64;
    let expires = now_millis() + 60_000;

    let res = store.reserve_storage(size, cap, expires).await.unwrap();
    let shared_blob = new_id();
    let shared_path = BlobKey::for_id(&shared_blob);
    store.mark_writing(&shared_path, expires).await.unwrap();
    let base_file = FileRecord {
        id: new_id(),
        container_id: boards[0].id.clone(),
        stored_name: "doc.txt".to_owned(),
        name: "doc.txt".to_owned(),
        extension: ".txt".to_owned(),
        size,
        path: shared_path.clone(),
        created_at: now_millis(),
        created_by: user_id.clone(),
        ..FileRecord::default()
    };
    store
        .commit_uploaded_blob(
            &shared_blob,
            Sha256Digest::from([0x42; 32]),
            size,
            Some(fvoci_store::SettleReservation::new(&res.id, cap)),
            Some(fvoci_store::BlobAttach::File {
                file: &base_file,
                complete_upload: None,
            }),
        )
        .await
        .unwrap();
    // Attach the same shared blob to board[1]'s doc.txt as well.
    let base_file_b = FileRecord {
        id: new_id(),
        container_id: boards[1].id.clone(),
        blob_id: Some(shared_blob.clone()),
        ..base_file.clone()
    };
    assert!(store.record_written_file(&base_file_b).await.unwrap());

    for round in 1_i64..=8 {
        let up_a = format!("up-a-{round}.txt");
        let up_b = format!("up-b-{round}.txt");
        for (board_idx, stored_name) in [(0, &up_a), (1, &up_b)] {
            let staged = FileRecord {
                id: new_id(),
                container_id: boards[board_idx].id.clone(),
                stored_name: stored_name.clone(),
                name: stored_name.clone(),
                extension: ".txt".to_owned(),
                size,
                path: shared_path.clone(),
                created_at: now_millis(),
                created_by: user_id.clone(),
                blob_id: Some(shared_blob.clone()),
                ..FileRecord::default()
            };
            assert!(store.record_written_file(&staged).await.unwrap());
        }
        let barrier = Arc::new(Barrier::new(2));
        let mut tasks = Vec::new();
        for (board_id, upload_name) in [(boards[0].id.clone(), up_a), (boards[1].id.clone(), up_b)]
        {
            let s = store.clone();
            let u = user_id.clone();
            let b = Arc::clone(&barrier);
            tasks.push(tokio::spawn(async move {
                b.wait().await;
                s.add_file_version(&board_id, "doc.txt", round, &upload_name, &u)
                    .await
                    .expect("concurrent shared-blob version write must not deadlock")
            }));
        }
        for task in tasks {
            let added = task.await.unwrap();
            assert!(
                matches!(added, fvoci_store::VersionAdded::Written(_)),
                "expected Written, got {added:?}"
            );
        }
    }
    // Each of the 2 boards has 1 head `files` row + 9 `file_versions` rows (v1..=v9) = 20 refs.
    assert_eq!(store.blob_ref_count(&shared_blob).await.unwrap(), Some(20));
    test.teardown().await;
}

/// `restore_file_version` settles an active storage reservation atomically inside the commit
/// transaction, subtracting pruned version bytes in the same transaction and leaving the
/// reservation untouched on a stale base.
#[tokio::test]
async fn restore_file_version_settles_reservation_and_pruned_bytes_atomically() {
    let test = common::setup().await;
    let store = &test.store;
    store.set_file_versions_kept(2);
    let user_id = common::user(store, "restore-settle-user").await;
    let ws = common::workspace(store).await;
    let board = &common::create_test_boards(store, &ws, &user_id, 1).await[0];
    let cap = 10_000_i64;
    let expires = now_millis() + 60_000;

    let (v1_blob, v1_path) = commit_test_file_blob(
        store,
        &board.id,
        "notes.txt",
        Sha256Digest::from([0x11; 32]),
        500,
        cap,
        &user_id,
    )
    .await;
    let _ = commit_test_file_blob(
        store,
        &board.id,
        "upload-v2.txt",
        Sha256Digest::from([0x22; 32]),
        1_200,
        cap,
        &user_id,
    )
    .await;
    let added = store
        .add_file_version(&board.id, "notes.txt", 1, "upload-v2.txt", &user_id)
        .await
        .unwrap();
    assert!(matches!(added, fvoci_store::VersionAdded::Written(_)));
    assert_eq!(
        store.org_storage_counters().await.unwrap(),
        fvoci_store::OrgStorageCounters {
            used_bytes: 1_700,
            reserved_bytes: 0,
        }
    );

    let res = store.reserve_storage(500, cap, expires).await.unwrap();
    let settle = Some(fvoci_store::SettleReservation::new(&res.id, cap));
    let copy = fvoci_store::RestoredCopy {
        from: 1,
        path: &v1_path,
        by: &user_id,
        search_text: None,
        blob_id: Some(&v1_blob),
    };
    let stale = store
        .restore_file_version(&board.id, "notes.txt", 1, copy, settle)
        .await
        .unwrap();
    assert!(matches!(
        stale,
        fvoci_store::VersionRestored::Stale { current: 2 }
    ));
    assert_eq!(
        store.org_storage_counters().await.unwrap(),
        fvoci_store::OrgStorageCounters {
            used_bytes: 1_700,
            reserved_bytes: 500,
        }
    );

    // Matching base settles the reservation and prunes v1 (500 B), leaving v2 (1200) + v3 (500).
    let restored = store
        .restore_file_version(&board.id, "notes.txt", 2, copy, settle)
        .await
        .unwrap();
    assert!(matches!(restored, fvoci_store::VersionRestored::Written(v) if v.version == 3));
    assert_eq!(
        store.org_storage_counters().await.unwrap(),
        fvoci_store::OrgStorageCounters {
            used_bytes: 1_700,
            reserved_bytes: 0,
        }
    );
    assert!(!store.release_storage_reservation(&res.id).await.unwrap());
    let drift = store.system().recompute_all_org_storage().await.unwrap();
    assert_eq!(drift.orgs_fixed, 0, "expected 0 drift: {drift:?}");
    test.teardown().await;
}

/// A blob committed with its reservation held counts as reserved, never as used without
/// a file: a recount of the counters from the rows before its file is written finds no
/// drift, nor one after the transaction that writes the file settles the reservation.
/// Giving the blob up releases the reservation and the reference once, however often it
/// is asked, and not at all once the file settled it.
#[tokio::test]
async fn a_held_blob_counts_as_reserved_until_its_file_settles_it() {
    let test = common::setup().await;
    let store = &test.store;
    let user_id = common::user(store, "held-user").await;
    let ws = common::workspace(store).await;
    let board = &common::create_test_boards(store, &ws, &user_id, 1).await[0];
    let (cap, size) = (100_000_i64, 2_048_i64);
    let hold = async |seed: u8| {
        let expires = now_millis() + 60_000;
        let res = store.reserve_storage(size, cap, expires).await.unwrap();
        let blob_id = new_id();
        let path = BlobKey::for_id(&blob_id);
        store.mark_writing(&path, expires).await.unwrap();
        let digest = Sha256Digest::from([seed; 32]);
        let committed = store.commit_uploaded_blob(&blob_id, digest, size, None, None);
        (res.id, committed.await.unwrap().blob_ref().clone())
    };
    let counted = async || {
        let drift = store.recompute_all_org_storage().await.unwrap();
        assert_eq!(drift.orgs_fixed, 0, "the counters were right: {drift:?}");
        let counters = store.org_storage_counters().await.unwrap();
        (counters.used_bytes, counters.reserved_bytes)
    };

    let (reservation, blob) = hold(0x51).await;
    assert_eq!(counted().await, (0, size), "held, not used");
    let mut file = staged_file_record(&board.id, "export.csv", size, blob.path(), &user_id);
    file.blob_id = Some(blob.blob_id.clone());
    let settle = fvoci_store::SettleReservation::new(&reservation, cap);
    let exported = store
        .commit_exported_card_file(&ws, &board.id, &file, &user_id, settle)
        .await
        .unwrap();
    assert_eq!(exported.attachment.parent_id, exported.card.id);
    assert_eq!(counted().await, (size, 0), "used with its file");
    let after_settled = store.release_held_blob(&blob.blob_id, &reservation).await;
    assert!(after_settled.unwrap().is_empty(), "settled already");
    assert_eq!(store.blob_ref_count(&blob.blob_id).await.unwrap(), Some(1));

    let (reservation, blob) = hold(0x52).await;
    assert_eq!(counted().await, (size, size));
    let doomed = store.release_held_blob(&blob.blob_id, &reservation).await;
    assert_eq!(doomed.unwrap(), vec![blob.path()], "its last reference");
    let again = store.release_held_blob(&blob.blob_id, &reservation).await;
    assert!(again.unwrap().is_empty(), "released once");
    assert_eq!(store.blob_ref_count(&blob.blob_id).await.unwrap(), None);
    assert_eq!(counted().await, (size, 0));
}
