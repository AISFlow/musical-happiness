//! Unit tests of the `PUT` aliases and of the locks that go along with a note from the path
//! it was written at to the one it is listed at.

use std::time::{Duration, Instant};

use fvoci_model::dav::DavNodeKind;
use fvoci_webdav::Depth;

use super::aliases::PutAliasKey;
use super::locks_scratch::{
    LockSpec, LockVisibility, VaultKey, VaultLock, VaultRuntime, WriteLockScope,
};

fn key(path: &str) -> VaultKey<'_> {
    VaultKey::new("org", "ws", path)
}

fn lock(rt: &VaultRuntime, path: &str, user_id: &str) -> VaultLock {
    let spec = LockSpec {
        owner_user_id: user_id,
        kind: DavNodeKind::Resource,
        visibility: LockVisibility::Shared,
        depth: Depth::Zero,
        owner_xml: None,
        ttl: Duration::from_hours(2),
    };
    rt.acquire_lock(key(path), spec)
        .expect("nothing else is locked there")
}

/// The path the lock in the way of a write to `path` is on, for a writer without a token.
fn locked_at(rt: &VaultRuntime, path: &str) -> Option<String> {
    rt.check_write_locks(key(path), "writer", WriteLockScope::TargetOnly, &[])
        .err()
        .map(|(at, _kind)| at)
}

#[test]
fn an_alias_lasts_as_long_as_the_lock_taken_by_it() {
    let rt = VaultRuntime::default();
    let put = |block_id: &str| {
        rt.record_put_alias("org", "ws", "board", "user", "New.md", block_id)
            .expect("there is room");
    };
    let alias = PutAliasKey {
        org_id: "org".to_owned(),
        workspace_id: "ws".to_owned(),
        container_id: "board".to_owned(),
        user_id: "user".to_owned(),
        rel_path: "New.md".to_owned(),
    };
    let ends = || {
        let state = rt.state.lock().expect("not poisoned");
        state.put_aliases[&alias].expires_at
    };
    let lock_ends = Instant::now() + Duration::from_hours(2);

    put("card");
    assert!(ends() < lock_ends, "an alias alone is short-lived");
    rt.keep_put_alias(&alias, lock_ends);
    assert_eq!(ends(), lock_ends, "it is kept for the lock");
    put("card");
    assert_eq!(ends(), lock_ends, "the next PUT does not cut it short");
    rt.keep_put_alias(&alias, Instant::now());
    assert_eq!(ends(), lock_ends, "nor does a shorter lock");
    put("another card");
    assert!(ends() < lock_ends, "another note's alias starts anew");
}

#[test]
fn a_lock_moves_for_its_owner_and_never_onto_another() {
    let rt = VaultRuntime::default();
    let held = lock(&rt, "New.md", "owner");
    assert_eq!(rt.move_lock(key("New.md"), "1-New.md", "other"), None);
    assert_eq!(locked_at(&rt, "New.md").as_deref(), Some("New.md"));

    let ends = rt.move_lock(key("New.md"), "1-New.md", "owner");
    assert_eq!(ends, Some(held.expires_at), "the same lock");
    assert_eq!(locked_at(&rt, "New.md"), None);
    assert_eq!(
        locked_at(&rt, "1-New.md").as_deref(),
        Some("1-New.md"),
        "a refusal names where the lock is now"
    );

    let _taken = lock(&rt, "2-New.md", "other");
    assert_eq!(rt.move_lock(key("1-New.md"), "2-New.md", "owner"), None);
    let still_theirs = rt.move_lock(key("2-New.md"), "3-New.md", "other");
    assert!(still_theirs.is_some(), "the lock that was there stays");
    assert_eq!(locked_at(&rt, "1-New.md"), None, "the other is given up");
}
