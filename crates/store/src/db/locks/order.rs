//! Debug-build verification that row locks are acquired in ascending [`LockRank`] order.

#[cfg(debug_assertions)]
use super::{LockRank, RowLock};

/// The lock a pass of `rank` goes under, for the ranks a transaction takes again after deeper
/// locks: the rows of several organizations under the turn of several links, in any order,
/// since the turn lets one such transaction through at a time; and the workspaces of an
/// organization under its row, one pass a workspace in their keys' order, with what it holds.
#[cfg(debug_assertions)]
const fn pass_under(rank: LockRank) -> Option<LockRank> {
    match rank {
        LockRank::Organization => Some(LockRank::LinkTurn),
        LockRank::Workspace => Some(LockRank::Organization),
        _ => None,
    }
}

/// A lock a transaction took, as the check of their order records it.
#[cfg(debug_assertions)]
#[derive(Debug)]
pub(in super::super) struct TakenLock {
    pub(super) rank: LockRank,
    pub(super) key: String,
    pub(super) lock: RowLock,
}

#[cfg(debug_assertions)]
impl TakenLock {
    /// The rank, key and strength of the lock.
    #[cfg(test)]
    pub(in super::super) fn parts(&self) -> (LockRank, &str, RowLock) {
        (self.rank, &self.key, self.lock)
    }
}

/// Records the lock of `key` at `rank`, asserting that it comes after what `locks` holds: a deeper
/// rank than the last lock, or the same rank and a greater key (any key for
/// [`LockRank::WorkspaceMembers`]). A new pass ([`pass_under`]) is checked against the previous
/// pass under the same lock, and nothing recorded is forgotten: what each pass takes is checked
/// within it, and a lock that is not a new pass against the last. Nothing is a new pass once
/// [`LockRank::Users`] is held. A lock held already is taken again as [`strengthen`] says.
#[cfg(debug_assertions)]
pub(in super::super) fn push_checked_lock(
    locks: &mut Vec<TakenLock>,
    rank: LockRank,
    key: &str,
    lock: RowLock,
) {
    if let Some(at) = locks
        .iter()
        .position(|taken| taken.rank == rank && taken.key == key)
    {
        strengthen(locks, at, lock);
        return;
    }
    let taken = TakenLock {
        rank,
        key: key.to_owned(),
        lock,
    };
    let holds_users = locks.iter().any(|taken| taken.rank >= LockRank::Users);
    if !holds_users
        && let Some(under) = pass_under(rank)
        && let Some(start) = locks.iter().rposition(|taken| taken.rank == under)
    {
        if rank == LockRank::Organization {
            locks.push(taken);
            return;
        }
        if let Some(previous) = locks[start + 1..]
            .iter()
            .rev()
            .find(|taken| taken.rank == rank)
        {
            debug_assert!(
                previous.key.as_str() < key,
                "out-of-order {rank:?} pass: after ({rank:?}, {:?}), acquiring ({rank:?}, {key:?}); all={locks:?}",
                previous.key,
            );
            locks.push(taken);
            return;
        }
    }
    if let Some(last) = locks.last() {
        debug_assert!(
            rank > last.rank
                || (rank == last.rank
                    && (rank == LockRank::WorkspaceMembers || last.key.as_str() < key)),
            "lock rank violation: holding ({:?}, {:?}), acquiring ({rank:?}, {key:?}); all={locks:?}",
            last.rank,
            last.key,
        );
    }
    locks.push(taken);
}

/// Takes the lock `locks[at]` again as `lock`. One no stronger than it waits for
/// nobody. A stronger one waits for whoever holds the row more weakly, as a new lock of
/// the row would: so nothing taken since may come after it in the order, a deeper rank
/// or a greater key of its own (any key for [`LockRank::WorkspaceMembers`]).
#[cfg(debug_assertions)]
fn strengthen(locks: &mut [TakenLock], at: usize, lock: RowLock) {
    let held = &locks[at];
    if lock.strength() <= held.lock.strength() {
        return;
    }
    let since = locks[at + 1..].iter().find(|later| {
        later.rank > held.rank
            || (later.rank == held.rank
                && held.rank != LockRank::WorkspaceMembers
                && later.key > held.key)
    });
    debug_assert!(
        since.is_none(),
        "lock strength upgrade violation: holding ({:?}, {:?}) as {:?} and since then {since:?}, acquiring it as {lock:?}; all={locks:?}",
        held.rank,
        held.key,
        held.lock,
    );
    locks[at].lock = lock;
}
