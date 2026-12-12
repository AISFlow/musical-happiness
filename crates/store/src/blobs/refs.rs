//! Reference counts of blobs changed under the locks of their rows: taken once, in the
//! order of the blobs, and settled together, so that a transaction that both adds and
//! takes references never holds two blob rows out of order.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use fvoci_model::BlobKey;

use crate::db::{Id, LockRank, RowLock, Scope};
use crate::error::StoreError;
use crate::loose_objects;

/// The most blobs [`lock_blobs_in_tx`] names in one statement: a statement binds at most
/// 65,535 parameters (a workspace purged for good may hold more blobs).
const LOCK_BATCH: usize = 10_000;

/// Locks the deduplicated sorted set of `blob_ids` under `LockRank::Blob` (`FOR UPDATE`),
/// in batches of [`LOCK_BATCH`] in that order, returning `(blob_id, org_id, ref_count,
/// size)` for every row found. Held before `INSERT`/`UPDATE` on tables with foreign keys
/// to `blobs`, it keeps `FOR KEY SHARE` -> `FOR UPDATE` upgrades from deadlocking.
pub(crate) async fn lock_blobs_in_tx(
    scope: &mut Scope<'_>,
    blob_ids: &[&str],
) -> Result<Vec<(String, String, i64, i64)>, StoreError> {
    lock_rows(scope, blob_ids, Held::WaitedFor).await
}

/// Locks the rows of the blobs of `blob_ids` that no other transaction holds, as
/// [`lock_blobs_in_tx`] locks them all, and returns them as it does: it waits for none.
pub(crate) async fn lock_free_blobs_in_tx(
    scope: &mut Scope<'_>,
    blob_ids: &[&str],
) -> Result<Vec<(String, String, i64, i64)>, StoreError> {
    lock_rows(scope, blob_ids, Held::Skipped).await
}

/// What [`lock_rows`] does with a row another transaction holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Held {
    WaitedFor,
    Skipped,
}

async fn lock_rows(
    scope: &mut Scope<'_>,
    blob_ids: &[&str],
    held: Held,
) -> Result<Vec<(String, String, i64, i64)>, StoreError> {
    let unique: Vec<&str> = blob_ids
        .iter()
        .copied()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let mut locked = Vec::new();
    for batch in unique.chunks(LOCK_BATCH) {
        let mut lock =
            scope.sql("SELECT blob_id, org_id, ref_count, size FROM blobs WHERE blob_id IN (");
        let clause = match held {
            Held::Skipped => scope.skipping_held(RowLock::Update),
            Held::WaitedFor => {
                scope.rows_lock(LockRank::Blob, batch.iter().copied(), RowLock::Update)
            }
        };
        lock.bind_list(batch.iter().map(|id| Id(id)))
            .push(") ORDER BY blob_id")
            .push_lock(clause);
        for row in scope.fetch_all(lock).await? {
            locked.push((row.id(0)?, row.id(1)?, row.int(2)?, row.int(3)?));
        }
    }
    Ok(locked)
}

/// Applies signed `ref_count` deltas to rows already locked by [`lock_blobs_in_tx`].
///
/// Deletes and dooms any non-empty blob whose `ref_count` reaches `0`, returning the zeroed
/// `blobs/{blob_id}` paths, or `Ok(None)` if any blob with a positive net delta was not
/// present in `locked`.
pub(crate) async fn apply_locked_deltas_in_tx(
    scope: &mut Scope<'_>,
    locked: &[(String, String, i64, i64)],
    deltas: &[(String, Option<String>, i64)],
) -> Result<Option<Vec<String>>, StoreError> {
    // Summed once by blob, and by blob and organization for those that name one.
    let mut net: BTreeMap<&str, i64> = BTreeMap::new();
    let mut of_org: BTreeMap<(&str, Option<&str>), i64> = BTreeMap::new();
    for (blob_id, org, delta) in deltas {
        *net.entry(blob_id.as_str()).or_default() += *delta;
        *of_org
            .entry((blob_id.as_str(), org.as_deref()))
            .or_default() += *delta;
    }
    if !all_positive_locked(&net, locked) {
        return Ok(None);
    }
    let mut zeroed_paths = Vec::new();
    let mut doomed = Vec::new();
    for (blob_id, row_org, cur_ref, size) in locked {
        let any_org = of_org.get(&(blob_id.as_str(), None)).copied();
        let this_org = of_org.get(&(blob_id.as_str(), Some(row_org.as_str())));
        let delta = any_org.unwrap_or(0) + this_org.copied().unwrap_or(0);
        if delta == 0 {
            continue;
        }
        let next_ref = cur_ref.saturating_add(delta).max(0);
        if next_ref == 0 {
            let mut del = scope.sql("DELETE FROM blobs WHERE blob_id = ");
            del.bind(Id(blob_id))
                .push_bind(" AND org_id = ", Id(row_org));
            scope.execute(del).await?;
            if *size > 0 {
                let path = BlobKey::for_id(blob_id);
                let org_for_doom = loose_objects::org_column(scope).map(|_| row_org.clone());
                doomed.push((path.clone(), org_for_doom));
                zeroed_paths.push(path);
            }
        } else {
            let mut upd = scope.sql("UPDATE blobs SET ref_count = ");
            upd.bind(next_ref)
                .push_bind(" WHERE blob_id = ", Id(blob_id))
                .push_bind(" AND org_id = ", Id(row_org));
            scope.execute(upd).await?;
        }
    }
    loose_objects::doom(scope, &doomed).await?;
    Ok(Some(zeroed_paths))
}

/// Decrements `ref_count` for each `(blob_id, optional_org_id)` under deterministic
/// `ORDER BY blob_id FOR UPDATE` locking.
///
/// Any blob whose `ref_count` reaches `0` is deleted from `blobs` and recorded in
/// `loose_objects` (`doomed`) in the same transaction. Returns the `blobs/{blob_id}` paths
/// that reached `0` so callers can delete them from storage right after commit.
pub(crate) async fn dec_refs_in_tx(
    scope: &mut Scope<'_>,
    refs: &[(String, Option<String>)],
) -> Result<Vec<String>, StoreError> {
    if refs.is_empty() {
        return Ok(Vec::new());
    }
    let deltas: Vec<(String, Option<String>, i64)> = refs
        .iter()
        .map(|(id, org)| (id.clone(), org.clone(), -1))
        .collect();
    let ids: Vec<&str> = refs.iter().map(|(id, _)| id.as_str()).collect();
    let locked = lock_blobs_in_tx(scope, &ids).await?;
    Ok(apply_locked_deltas_in_tx(scope, &locked, &deltas)
        .await?
        .unwrap_or_default())
}

/// Applies signed `ref_count` deltas (`+inc` / `-dec`) across multiple blobs in one
/// sorted `ORDER BY blob_id FOR UPDATE` lock acquisition, preventing `(Blob, id)` rank
/// inversions when a transaction both increments new blobs and decrements old/pruned ones.
///
/// Returns `Ok(false)` if any blob with a positive net delta does not exist.
pub(crate) async fn adjust_refs_in_tx(
    scope: &mut Scope<'_>,
    deltas: &[(String, Option<String>, i64)],
) -> Result<bool, StoreError> {
    if deltas.is_empty() {
        return Ok(true);
    }
    let ids: Vec<&str> = deltas.iter().map(|(id, _, _)| id.as_str()).collect();
    let locked = lock_blobs_in_tx(scope, &ids).await?;
    Ok(apply_locked_deltas_in_tx(scope, &locked, deltas)
        .await?
        .is_some())
}

/// Decrements/increments blob references under `FOR UPDATE` and returns the object paths
/// (`blobs/{blob_id}`) whose `ref_count` dropped to `0` (already doomed in `loose_objects`).
pub(crate) async fn adjust_refs_returning_zeroed_in_tx(
    scope: &mut Scope<'_>,
    deltas: &[(String, Option<String>, i64)],
) -> Result<Vec<String>, StoreError> {
    if deltas.is_empty() {
        return Ok(Vec::new());
    }
    let ids: Vec<&str> = deltas.iter().map(|(id, _, _)| id.as_str()).collect();
    let locked = lock_blobs_in_tx(scope, &ids).await?;
    Ok(apply_locked_deltas_in_tx(scope, &locked, deltas)
        .await?
        .unwrap_or_default())
}

fn all_positive_locked(net: &BTreeMap<&str, i64>, locked: &[(String, String, i64, i64)]) -> bool {
    let locked_ids: HashSet<&str> = locked
        .iter()
        .map(|(blob_id, _, _, _)| blob_id.as_str())
        .collect();
    !net.iter()
        .any(|(&id, &d)| d > 0 && !locked_ids.contains(id))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn positive_delta_requires_locked_row_and_stays_linear_at_copy_cap() {
        let cap: usize = 100_000;
        let ids: Vec<String> = (0..cap)
            .map(|i| format!("01900000-0000-7000-8000-{i:012x}"))
            .collect();
        let locked: Vec<(String, String, i64, i64)> = ids
            .iter()
            .map(|id| (id.clone(), String::new(), 1, 1))
            .collect();
        let mut net: BTreeMap<&str, i64> = ids.iter().map(|id| (id.as_str(), 1)).collect();
        assert!(all_positive_locked(&net, &locked));

        net.insert("01900000-0000-7000-8000-ffffffffffff", -1);
        assert!(all_positive_locked(&net, &locked));

        net.insert("01900000-0000-7000-8000-eeeeeeeeeeee", 1);
        assert!(!all_positive_locked(&net, &locked));
    }
}
