//! What a WebDAV write was checked against before its transaction, checked again inside
//! it (RFC 4918 §6.4, §7, §10.4).
//!
//! The request's `If`, `If-Match` and lock checks run before the write, as the protocol
//! orders them. Between them and the write's transaction another client may lock the
//! place, change it, or move it, into another tree too: the guard carries what the write
//! may go on with, and the store checks it again under the lock of the tree, which every
//! lock and every write of the tree takes.

use super::DavLockRecord;

/// The principal of a write, the lock tokens it submitted, and the places it changes.
/// One with no place checks nothing.
#[derive(Debug, Clone, Copy, Default)]
pub struct DavWriteGuard<'a> {
    /// The account that writes: a token counts for the account that took its lock only.
    pub user_id: &'a str,
    /// The lock tokens the request submitted (`If`), as their UUIDs.
    pub tokens: &'a [String],
    /// The places the write changes.
    pub targets: &'a [DavGuardTarget<'a>],
    /// The time locks are unexpired at (ms since Unix epoch).
    pub now: i64,
}

/// How far below a place the locks reach that a write of it must hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DavGuardReach {
    /// None: the write reads the place and changes nothing of it (`COPY`'s source, the
    /// node a lock is taken on), which must still be there.
    Presence,
    /// The place, and the collection whose member it is when the write adds or takes
    /// one (`Depth: 0` locks of the parent block too).
    Place,
    /// As [`Self::Place`], and every lock below it (`DELETE`, `MOVE`, an overwrite).
    Subtree,
}

/// One place a write changes: a member `name` of the collection `parent_id`, or a root.
#[derive(Debug, Clone, Copy)]
pub struct DavGuardTarget<'a> {
    /// The root of the tree the request was let write the place in: the place must still
    /// be in that tree.
    pub root_id: &'a str,
    /// The node the write acts on, which must still be the member there (`DELETE`,
    /// `PROPPATCH`, `MOVE`'s and `COPY`'s source, the node a lock is taken on), or the
    /// root; `None` for a write that takes whatever is there (`PUT`, a destination).
    pub node_id: Option<&'a str>,
    /// The collection the place is a member of; `None` for a root (`node_id` names it).
    pub parent_id: Option<&'a str>,
    /// The member's name in its parent (empty for a root).
    pub name: &'a str,
    /// Whether the write takes a member of the parent or adds one (a write to a place
    /// found free always adds one).
    pub membership: bool,
    /// How far below the place locks block.
    pub reach: DavGuardReach,
    /// The `ETag` the request's conditions held for, if it had any (`If-Match`,
    /// `If-None-Match`, an `ETag` in `If`): `Some(None)` for a place they found free. The
    /// place must still be as they found it.
    pub seen_etag: Option<Option<&'a str>>,
}

/// Why the store did not write what a guard let through before the transaction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DavRefusal {
    /// A lock whose token the request did not submit, or not its own, holds the place:
    /// `node_id` is the node the lock is on.
    Locked {
        /// The node the blocking lock is on.
        node_id: String,
    },
    /// The place is no longer as the request's conditions found it.
    PreconditionFailed,
}

/// The node of the first lock in `locks` that `tokens` do not satisfy for `user_id`
/// (RFC 4918 §6.1, §6.4, §7.6), grouped by the node a lock is on: an exclusive lock
/// needs its own token, and a node's shared locks any one of theirs. A token counts
/// only when the account that presents it took the lock.
#[must_use]
pub fn first_unsatisfied_lock<'a>(
    locks: &'a [DavLockRecord],
    tokens: &[String],
    user_id: &str,
) -> Option<&'a str> {
    let held = |lock: &DavLockRecord| lock.owner_user_id == user_id && tokens.contains(&lock.token);
    let mut nodes: Vec<&str> = locks.iter().map(|lock| lock.node_id.as_str()).collect();
    nodes.sort_unstable();
    nodes.dedup();
    nodes.into_iter().find(|node| {
        let on_node = || locks.iter().filter(|lock| lock.node_id == *node);
        if on_node().any(|lock| lock.scope == "exclusive") {
            !on_node().all(held)
        } else {
            !on_node().any(held)
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lock(token: &str, node: &str, owner: &str, scope: &str) -> DavLockRecord {
        DavLockRecord {
            token: token.to_owned(),
            node_id: node.to_owned(),
            owner_user_id: owner.to_owned(),
            scope: scope.to_owned(),
            depth: "0".to_owned(),
            owner_xml: None,
            timeout_secs: 60,
            created_at: 0,
            expires_at: 1,
        }
    }

    #[test]
    fn a_token_counts_for_the_account_that_took_its_lock_only() {
        let locks = [lock("t1", "n", "alice", "exclusive")];
        let tokens = ["t1".to_owned()];
        assert_eq!(first_unsatisfied_lock(&locks, &tokens, "alice"), None);
        assert_eq!(first_unsatisfied_lock(&locks, &tokens, "bob"), Some("n"));
        assert_eq!(first_unsatisfied_lock(&locks, &[], "alice"), Some("n"));
    }

    #[test]
    fn one_shared_lock_of_a_node_is_enough_and_every_node_is_asked() {
        let locks = [
            lock("s1", "a", "alice", "shared"),
            lock("s2", "a", "bob", "shared"),
            lock("x", "b", "bob", "exclusive"),
        ];
        let alice = ["s1".to_owned()];
        assert_eq!(first_unsatisfied_lock(&locks[..2], &alice, "alice"), None);
        assert_eq!(first_unsatisfied_lock(&locks, &alice, "alice"), Some("b"));
        let bob = ["s2".to_owned(), "x".to_owned()];
        assert_eq!(first_unsatisfied_lock(&locks, &bob, "bob"), None);
    }
}
