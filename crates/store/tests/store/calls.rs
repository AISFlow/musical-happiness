//! What many tests say of the store, in a line each. A failure names the line of the test.

use std::fmt::Debug;
use std::panic::Location;
use std::time::Duration;

use fvoci_model::Capability;
use fvoci_store::{OverPlan, Store, StoreError};

/// Asserts that the store answered that there is no such thing.
#[track_caller]
pub(crate) fn not_found<T: Debug>(answer: Result<T, StoreError>) {
    let error = answer.expect_err("there is no such thing");
    assert!(error.is_not_found(), "refused, but as {error:?}");
}

/// Asserts that the store named what there is not, and did not only read no row.
#[track_caller]
pub(crate) fn exact_not_found<T: Debug>(answer: Result<T, StoreError>) {
    let error = answer.expect_err("there is no such thing");
    assert!(matches!(error, StoreError::NotFound(_)), "got {error:?}");
}

/// Asserts that the plan of the organization has not the capability. What an answer holds
/// that should have been refused is not printed: it may be a secret.
#[track_caller]
pub(crate) fn over_plan<T>(answer: Result<T, StoreError>, wanted: Capability, what: &str) {
    match answer {
        Err(StoreError::OverPlan(OverPlan::Limit(over))) => assert_eq!(over, wanted, "{what}"),
        Err(error) => panic!("{what}: refused, but as {error:?}"),
        Ok(_) => panic!("{what}: the plan has no {wanted:?}"),
    }
}

/// The texts that a statement of the test's own selects.
#[track_caller]
pub(crate) fn read(store: &Store, sql: impl Into<String>) -> impl Future<Output = Vec<String>> {
    let (at, sql) = (Location::caller(), sql.into());
    async move {
        let texts = store.texts_unchecked(&sql).await;
        texts.unwrap_or_else(|error| panic!("{at}: the rows are not read: {error}"))
    }
}

/// Runs a statement of the test's own and says how many rows it changed.
#[track_caller]
pub(crate) fn run(store: &Store, sql: impl Into<String>) -> impl Future<Output = u64> {
    let (at, sql) = (Location::caller(), sql.into());
    async move {
        let changed = store.execute_unchecked(&sql).await;
        changed.unwrap_or_else(|error| panic!("{at}: the statement is refused: {error}"))
    }
}

/// Waits until a transaction of the test's database waits for a lock.
pub(crate) async fn waits_for_a_lock(store: &Store) {
    let waiting = "SELECT count(*)::text FROM pg_stat_activity \
                   WHERE datname = current_database() AND wait_event_type = 'Lock'";
    for _ in 0..1000 {
        if read(store, waiting).await != ["0"] {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("nothing waits for a lock");
}
