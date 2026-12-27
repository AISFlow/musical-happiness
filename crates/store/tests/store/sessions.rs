//! Sessions: found by the digest of their token, ended by disuse, by their end time, and
//! with the password they were opened under.

use std::ops::Deref;
use std::sync::Arc;
use std::time::Duration;

use fvoci_model::{Session, new_id};
use fvoci_store::testing::time_sql;
use fvoci_store::{EndedSessionScope, PasswordSet, Store, StoreError};
use sqlx::Connection as _;
use tokio::sync::Barrier;

use crate::calls::run;
use crate::common::{self, TestStore};

/// A time in milliseconds that the tests count from.
const T0: i64 = 1_800_000_000_000;

/// A session of the user that was made at [`T0`] and ends, whatever its use, at `T0 +
/// 1000`.
fn session_of(user_id: &str) -> Session {
    Session {
        id: new_id(),
        user_id: user_id.to_owned(),
        created_at: T0,
        last_used_at: T0,
        expires_at: T0 + 1000,
        user_agent: "a browser".to_owned(),
        ..Session::default()
    }
}

/// The password hash of a user made by [`common::user`]: none.
const NO_HASH: &str = "";

/// A store and its sessions.
struct Sessions(TestStore);

impl Deref for Sessions {
    type Target = TestStore;

    fn deref(&self) -> &TestStore {
        &self.0
    }
}

impl Sessions {
    /// The store, with a user named `alice`.
    async fn start() -> (Self, String) {
        let test = common::setup().await;
        let alice = common::user(&test, "alice").await;
        (Self(test), alice)
    }

    /// Opens the session under the digest after this password hash was seen: whether it
    /// is stored.
    async fn opens(&self, session: &Session, digest: &str, seen: &str) -> bool {
        let stored = self.create_session(session, digest, seen).await;
        stored.expect("an opening is answered")
    }

    /// Opens the session of a user whose password hash is still [`NO_HASH`].
    async fn open(&self, session: &Session, digest: &str) {
        let is_stored = self.opens(session, digest, NO_HASH).await;
        assert!(is_stored, "the password hash is the one seen");
    }

    /// Whether the store has a valid session under the digest at `now`, counting as idle
    /// what was not used after `idle_since`.
    async fn is_valid(&self, digest: &str, now: i64, idle_since: i64) -> bool {
        match self.get_session(digest, now, idle_since).await {
            Ok(_) => true,
            Err(StoreError::NoRows) => false,
            Err(other) => panic!("looking a session up failed: {other:?}"),
        }
    }

    /// Whether the session is valid the moment after [`T0`].
    async fn has(&self, digest: &str) -> bool {
        self.is_valid(digest, T0 + 1, T0 - 1).await
    }

    /// The session under the digest, however long ago it was used.
    async fn found(&self, digest: &str) -> Session {
        let found = self.get_session(digest, T0 + 1, i64::MIN).await;
        found.expect("the session is found by its digest")
    }

    async fn touch(&self, session: &Session, at: i64) {
        let touched = self.touch_session(&session.id, at).await;
        touched.expect("the use is recorded");
    }

    /// Sets the time of the last use, also back.
    async fn set_last_used(&self, session: &Session, at: i64) {
        let set = self.set_session_last_used(&session.id, at).await;
        set.expect("the time of the last use is set");
    }

    /// Deactivates the user, or activates them again.
    async fn deactivate(&self, user_id: &str, at: Option<i64>) {
        let at = at.map_or_else(|| "NULL".to_owned(), time_sql);
        let update = format!("UPDATE users SET deleted_at = {at} WHERE id = '{user_id}'");
        let changed = run(&self.system(), update).await;
        assert_eq!(changed, 1, "one user is changed");
    }

    /// Sets the password of the user with that name: the user.
    async fn reset(&self, name: &str, hash: &str) -> String {
        let PasswordSet { user_id, .. } = self
            .reset_user_password(name, hash)
            .await
            .expect("the password is set");
        user_id
    }

    /// Asserts that the user's password hash is this one, without printing either.
    async fn has_hash(&self, user_id: &str, hash: &str) {
        let user = self.get_user_by_id(user_id).await;
        let is_stored = user.expect("the user is read").password_hash == hash;
        assert!(is_stored, "the hash is the one that was set");
    }

    /// The sessions a clean-up deletes, sorted.
    async fn cleaned(&self, now: i64, idle_since: i64) -> Vec<String> {
        let cleaned = self.clean_up_sessions(now, idle_since).await;
        let mut ids = match cleaned.expect("the clean-up runs").into_scope() {
            EndedSessionScope::Sessions(ids) => ids,
            EndedSessionScope::None => Vec::new(),
            other => panic!("unexpected scope: {other:?}"),
        };
        ids.sort();
        ids
    }
}

/// A session is created, read back and deleted, more than once.
#[tokio::test]
async fn create_and_get_and_delete_session() {
    let (sessions, alice) = Sessions::start().await;
    let session = session_of(&alice);
    sessions.open(&session, "digest").await;
    assert!(sessions.has("digest").await);
    assert_eq!(sessions.found("digest").await, session, "as it was stored");
    let missing = sessions.get_session("another-digest", T0 + 1, T0 - 1).await;
    let missing = missing.expect_err("no session has that digest");
    assert!(matches!(missing, StoreError::NoRows), "got {missing:?}");
    assert!(missing.is_not_found(), "which counts as not found");
    for id in [&session.id, &session.id, &new_id()] {
        let deleted = sessions.delete_session(id, &alice).await;
        let _ = deleted.expect("deleting succeeds, if only nothing");
        assert!(!sessions.has("digest").await, "a deleted session is gone");
    }
}

/// A session is stored under what the caller gives as the digest, and a digest names
/// one session, as an identifier does.
#[tokio::test]
async fn a_session_is_found_by_its_digest_and_two_cannot_share_one() {
    let (sessions, alice) = Sessions::start().await;
    let first = session_of(&alice);
    sessions.open(&first, "digest-one").await;
    let same_digest = (&session_of(&alice), "digest-one", "digest");
    let same_id = (&first, "digest-two", "identifier");
    for (session, digest, what) in [same_digest, same_id] {
        let refused = sessions.create_session(session, digest, NO_HASH).await;
        let is_refused = matches!(refused, Err(StoreError::Database(_)));
        assert!(is_refused, "a second session of one {what}");
    }
    sessions.open(&session_of(&alice), "digest-two").await;
}

/// A session that has no user, text for one or a user who does not exist is not stored:
/// nobody has the password hash that was seen. A session whose own identifier is text
/// that is none is refused as such.
#[tokio::test]
async fn a_session_needs_identifiers() {
    let (sessions, alice) = Sessions::start().await;
    for user in [String::new(), "nobody".to_owned(), new_id()] {
        let is_stored = sessions.opens(&session_of(&user), "digest", NO_HASH).await;
        assert!(!is_stored, "{user:?} is no user");
        assert!(!sessions.has("digest").await, "{user:?}: nothing is found");
    }
    let session = Session {
        id: "no-identifier".to_owned(),
        ..session_of(&alice)
    };
    let refused = sessions.create_session(&session, "digest", NO_HASH).await;
    assert!(
        matches!(&refused, Err(StoreError::InvalidId(refused)) if refused == "no-identifier"),
        "got {refused:?}"
    );
    assert!(!sessions.has("digest").await, "nothing is found");
}

/// A session ends when it was not used after the idle limit, and at its end time
/// whatever its use. Using it moves the first and never the second.
#[tokio::test]
async fn a_session_ends_by_disuse_and_at_its_end_time() {
    let (sessions, alice) = Sessions::start().await;
    let session = session_of(&alice);
    sessions.open(&session, "digest").await;
    for (used, now, idle_since, is_valid, what) in [
        (T0, T0 + 1, T0 - 1, true, "in use"),
        (T0, T0 + 1, T0, false, "not used after the limit"),
        (T0, T0 + 1, T0 + 5, false, "idle"),
        (T0 + 10, T0 + 11, T0 + 5, true, "in use again"),
        // The end time is the end, however recently the session was used.
        (
            T0 + 999,
            T0 + 999,
            T0 + 900,
            true,
            "the moment before the end",
        ),
        (T0 + 999, T0 + 1000, T0 + 900, false, "at its end time"),
        (T0 + 999, T0 + 5000, T0 + 900, false, "after its end time"),
    ] {
        sessions.touch(&session, used).await;
        let found = sessions.is_valid("digest", now, idle_since).await;
        assert_eq!(found, is_valid, "{what}");
        let expected = Session {
            last_used_at: used,
            ..session.clone()
        };
        let stored = sessions.found("digest").await;
        assert_eq!(stored, expected, "{what}: its use alone has moved");
    }
    // Recording the use of a session that is not there changes nothing.
    sessions.touch(&session_of(&alice), T0).await;
}

/// A session of a user who is deactivated has ended, whatever its times; it is valid
/// again if the user is active again. Another user's session is not touched.
#[tokio::test]
async fn a_session_of_a_deactivated_user_is_not_found() {
    let (sessions, alice) = Sessions::start().await;
    let staying = common::user(&sessions, "staying").await;
    sessions.open(&session_of(&alice), "leaving").await;
    sessions.open(&session_of(&staying), "staying").await;
    for (at, is_valid) in [(None, true), (Some(T0), false), (None, true)] {
        sessions.deactivate(&alice, at).await;
        assert_eq!(sessions.has("leaving").await, is_valid, "ended: {at:?}");
        assert!(sessions.has("staying").await, "the other user's own");
    }
}

/// The clean-up deletes exactly the sessions that have ended: the idle ones and the
/// ones past their end time.
#[tokio::test]
async fn clean_up_deletes_the_sessions_that_have_ended() {
    let (sessions, alice) = Sessions::start().await;
    let idle = Session {
        last_used_at: T0 - 500,
        created_at: T0 - 500,
        ..session_of(&alice)
    };
    let past_its_end = Session {
        expires_at: T0 + 50,
        ..session_of(&alice)
    };
    sessions.open(&session_of(&alice), "live").await;
    sessions.open(&idle, "idle").await;
    sessions.open(&past_its_end, "past").await;

    let (now, idle_since) = (T0 + 100, T0 - 100);
    let mut ended = [idle.id, past_its_end.id];
    ended.sort();
    assert_eq!(sessions.cleaned(now, idle_since).await, ended);
    // Gone, not only refused: with limits that would accept them they are not found.
    assert!(sessions.is_valid("live", now, idle_since).await);
    assert!(!sessions.is_valid("idle", now, T0 - 1000).await);
    assert!(!sessions.is_valid("past", T0, idle_since).await);
    let again = sessions.clean_up_sessions(now, idle_since).await;
    let again = again.expect("the clean-up runs again").into_scope();
    assert_eq!(again, EndedSessionScope::None, "nothing is left to delete");
}

/// A password set by name ends the sessions of that user, and only theirs, together
/// with the password change.
#[tokio::test]
async fn reset_user_password_deletes_the_sessions_of_that_user_only() {
    let (sessions, alice) = Sessions::start().await;
    let bob = common::user(&sessions, "bob").await;
    for (user, digest) in [(&alice, "alice-1"), (&alice, "alice-2"), (&bob, "bob-1")] {
        sessions.open(&session_of(user), digest).await;
    }
    assert_eq!(sessions.reset("alice", "new-hash").await, alice);
    assert!(!sessions.has("alice-1").await, "the first ended");
    assert!(!sessions.has("alice-2").await, "the second ended");
    assert!(sessions.has("bob-1").await, "another user's session stays");
    sessions.has_hash(&alice, "new-hash").await;

    // No such user: nothing changes.
    let refused = sessions.reset_user_password("nobody", "hash").await;
    assert!(matches!(refused, Err(StoreError::UserNotFound(_))));
    assert!(sessions.has("bob-1").await, "untouched");
}

/// A password a user changes themselves ends their other sessions and keeps the one it
/// was changed through, under its new token.
#[tokio::test]
async fn change_user_password_keeps_one_session_and_ends_the_others() {
    let (sessions, alice) = Sessions::start().await;
    let bob = common::user(&sessions, "bob").await;
    let kept = session_of(&alice);
    sessions.open(&kept, "alice-here").await;
    for (user, digest) in [
        (&alice, "alice-phone"),
        (&alice, "alice-old"),
        (&bob, "bob"),
    ] {
        sessions.open(&session_of(user), digest).await;
    }
    // A user who is not there has no hash to replace: nothing is changed, and no
    // session is touched.
    for (user, next, is_changed) in [(&alice, "alice-anew", true), (&new_id(), "unused", false)] {
        let changed = sessions.change_user_password(user, NO_HASH, "new-hash", &kept.id, next);
        let changed = changed.await.expect("a change is answered");
        assert_eq!(changed.is_some(), is_changed);
        for (row, (digest, is_valid)) in (0..).zip([
            ("alice-anew", true),
            ("alice-here", false),
            ("alice-phone", false),
            ("alice-old", false),
            ("bob", true),
            ("unused", false),
        ]) {
            let found = sessions.has(digest).await;
            assert_eq!(found, is_valid, "changed: {is_changed}, session {row}");
        }
        let kept_now = sessions.found("alice-anew").await.id;
        assert_eq!(kept_now, kept.id, "changed: {is_changed}, the same session");
        sessions.has_hash(&alice, "new-hash").await;
    }
}

/// A hash is replaced by a newer one of the same password only while it is still the
/// stored one, and sessions stay.
#[tokio::test]
async fn replace_password_hash_replaces_the_hash_it_was_made_from() {
    let (sessions, alice) = Sessions::start().await;
    sessions.reset("alice", "old-hash").await;
    let session = session_of(&alice);
    assert!(sessions.opens(&session, "alice", "old-hash").await);
    for (user, new_hash, is_replaced, what) in [
        (
            &alice,
            "current-hash",
            true,
            "the stored hash is the one named",
        ),
        (&alice, "another-hash", false, "it changed in the meantime"),
        (&new_id(), "another-hash", false, "no such user"),
    ] {
        let replaced = sessions.replace_password_hash(user, "old-hash", new_hash);
        assert_eq!(replaced.await.expect("asked"), is_replaced, "{what}");
    }
    sessions.has_hash(&alice, "current-hash").await;
    assert!(sessions.has("alice").await, "the password did not change");
}

/// A session is stored only while the password hash of its user is the one the password
/// was checked against. With another hash nothing is stored, and the answer says so.
#[tokio::test]
async fn create_session_with_a_hash_that_is_not_the_users_stores_nothing() {
    let (sessions, alice) = Sessions::start().await;
    sessions.reset("alice", "current-hash").await;
    let session = session_of(&alice);
    for seen in ["stale-hash", NO_HASH, "CURRENT-HASH", "current-hash "] {
        let is_stored = sessions.opens(&session, "digest", seen).await;
        assert!(!is_stored, "{seen:?} is not the user's hash");
        assert!(!sessions.has("digest").await, "{seen:?}: nothing is found");
    }
    // The same session under the same digest is stored with the hash that is the
    // user's: none of the refused calls left a row with its identifier or its digest.
    assert!(sessions.opens(&session, "digest", "current-hash").await);
    assert_eq!(sessions.found("digest").await, session, "as it was given");
}

/// A user who is deactivated gets no new session, whatever hash was seen.
#[tokio::test]
async fn create_session_for_a_deactivated_user_stores_nothing() {
    let (sessions, alice) = Sessions::start().await;
    sessions.deactivate(&alice, Some(T0)).await;
    let session = session_of(&alice);
    let is_stored = sessions.opens(&session, "digest", NO_HASH).await;
    assert!(!is_stored, "the user is deactivated");
    // Active again, the user gets the same session: the refused call stored nothing.
    sessions.deactivate(&alice, None).await;
    assert!(!sessions.has("digest").await, "nothing waits for the user");
    sessions.open(&session, "digest").await;
}

/// A password is set anew while a session is opened with the old one. Whichever comes
/// first, no session that was opened with the old password is there afterwards: it was
/// refused, or the reset ended it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_session_opened_with_the_old_password_does_not_outlive_a_reset() {
    const ROUNDS: usize = 100;
    /// Starts the call at the moment the other of the two is started as well.
    fn at_once<T: Send + 'static>(
        start: &Arc<Barrier>,
        call: impl Future<Output = Result<T, StoreError>> + Send + 'static,
    ) -> tokio::task::JoinHandle<Result<T, StoreError>> {
        let start = Arc::clone(start);
        tokio::spawn(async move {
            start.wait().await;
            call.await
        })
    }

    let (sessions, alice) = Sessions::start().await;
    let mut old_hash = NO_HASH.to_owned();
    for round in 0..ROUNDS {
        let new_hash = format!("hash-{round}");
        let digest = format!("digest-{round}");
        let start = Arc::new(Barrier::new(2));
        let store: Store = sessions.store.clone();
        let (session, under, seen) = (session_of(&alice), digest.clone(), old_hash);
        let opening = at_once(&start, async move {
            store.create_session(&session, &under, &seen).await
        });
        let (store, hash) = (sessions.store.clone(), new_hash.clone());
        let resetting = at_once(&start, async move {
            store.reset_user_password("alice", &hash).await
        });
        let opened = opening.await.expect("the task runs to its end");
        let is_stored = opened.expect("the opening is answered");
        let reset = resetting.await.expect("the task runs to its end");
        let _ = reset.expect("the password is set");
        assert!(
            !sessions.has(&digest).await,
            "round {round}: a session opened with the old password (stored: {is_stored}) is \
             there after the reset"
        );
        old_hash = new_hash;
    }
    // No session of any round is left under any digest: a clean-up that would take
    // every session finds none.
    let left = sessions.clean_up_sessions(i64::MAX, i64::MAX).await;
    let left = left.expect("the clean-up runs").into_scope();
    assert_eq!(left, EndedSessionScope::None);
}

/// The time a session was last used only moves forward: an older use, or the same one
/// again, changes nothing. A test may set it to anything, also back.
#[tokio::test]
async fn touch_session_does_not_move_the_time_backwards() {
    let (sessions, alice) = Sessions::start().await;
    let session = session_of(&alice);
    sessions.open(&session, "digest").await;
    for (now, expected, what) in [
        (T0 + 50, T0 + 50, "a later use is recorded"),
        (T0 + 20, T0 + 50, "an older use changes nothing"),
        (T0 - 20, T0 + 50, "nor does one from before the session"),
        (T0 + 50, T0 + 50, "nor the same use again"),
        (T0 + 51, T0 + 51, "the next later use is recorded"),
    ] {
        sessions.touch(&session, now).await;
        assert_eq!(
            sessions.found("digest").await.last_used_at,
            expected,
            "{what}"
        );
    }
    sessions.set_last_used(&session, T0 + 5).await;
    assert_eq!(sessions.found("digest").await.last_used_at, T0 + 5);
    sessions.touch(&session, T0 + 10).await;
    assert_eq!(sessions.found("digest").await.last_used_at, T0 + 10);
}

/// A time no database holds is refused before either is asked, by a read and by a write
/// alike: the answer names the time, and nothing is changed.
#[tokio::test]
async fn a_time_no_database_holds_is_refused_by_a_read_and_a_write() {
    let (sessions, alice) = Sessions::start().await;
    let session = session_of(&alice);
    sessions.open(&session, "digest").await;
    let at = i64::MAX - 1;
    let read = sessions.get_session("digest", at, T0 - 1).await.map(drop);
    let write = sessions.touch_session(&session.id, at).await.map(drop);
    for (answer, what) in [(read, "a read"), (write, "a write")] {
        let is_refused =
            matches!(answer, Err(StoreError::TimeOutOfRange(refused)) if refused == at);
        assert!(is_refused, "{what}: {answer:?}");
    }
    assert_eq!(
        sessions.found("digest").await,
        session,
        "nothing is changed"
    );
}

/// The clean-up says which sessions it deleted: their identifiers, each once, and no
/// session that it left. A session that ends at this very moment has ended.
#[tokio::test]
async fn clean_up_returns_the_identifiers_of_the_sessions_it_deleted() {
    let (sessions, alice) = Sessions::start().await;
    let bob = common::user(&sessions, "bob").await;
    let (now, idle_since) = (T0 + 100, T0 + 40);
    // The name of each session is its digest; `last_used_at` is set after it is stored.
    let later = T0 + 1000;
    let cases = [
        ("in-use", &alice, T0 + 90, later, false),
        ("used-at-the-limit", &alice, idle_since, later, true),
        ("used-after-the-limit", &alice, idle_since + 1, later, false),
        ("ends-now", &alice, T0 + 90, now, true),
        ("ends-next", &alice, T0 + 90, now + 1, false),
        ("idle-and-ended", &alice, T0, T0 + 50, true),
        ("of-another-user-idle", &bob, T0 + 10, later, true),
        ("of-another-user-in-use", &bob, T0 + 90, later, false),
    ];
    let mut ended = Vec::new();
    for (digest, user_id, last_used_at, expires_at, has_ended) in cases {
        let session = Session {
            expires_at,
            ..session_of(user_id)
        };
        sessions.open(&session, digest).await;
        sessions.set_last_used(&session, last_used_at).await;
        if has_ended {
            ended.push(session.id);
        }
    }
    ended.sort();
    assert_eq!(sessions.cleaned(now, idle_since).await, ended);
    // What it named is gone and what it did not name is there, under limits that would
    // accept every session.
    for (row, (digest, _, _, _, has_ended)) in (0..).zip(cases) {
        let found = sessions.is_valid(digest, i64::MIN, i64::MIN).await;
        assert_eq!(found, !has_ended, "session {row} of the cases");
    }
}

/// The sessions counted live are those `get_session` would find: not ended by disuse or
/// at their end time, and of a user who is not deactivated.
#[tokio::test]
async fn the_live_sessions_are_those_that_would_be_found() {
    let (sessions, alice) = Sessions::start().await;
    let leaving = common::user(&sessions, "leaving").await;
    let live = async |now: i64, idle_since: i64| {
        let counted = sessions.count_live_sessions(now, idle_since).await;
        counted.expect("counted")
    };
    assert_eq!(live(T0 + 1, T0 - 1).await, 0);
    let used_later = session_of(&alice);
    sessions.open(&session_of(&alice), "digest-1").await;
    sessions.open(&used_later, "digest-2").await;
    sessions.open(&session_of(&leaving), "digest-3").await;
    sessions.touch(&used_later, T0 + 100).await;
    for (now, idle_since, expected, what) in [
        (T0 + 1, T0 - 1, 3, "all in use"),
        (T0 + 101, T0 + 50, 1, "one used after the limit"),
        (T0 + 1000, T0 - 1, 0, "all at their end time"),
        (T0 + 999, T0 - 1, 3, "the moment before"),
        (T0 + 1, T0, 1, "used at the limit is idle"),
    ] {
        assert_eq!(live(now, idle_since).await, expected, "{what}");
    }
    // As get_session has it.
    assert!(!sessions.is_valid("digest-1", T0 + 1, T0).await);
    assert!(sessions.is_valid("digest-2", T0 + 1, T0).await);
    sessions.deactivate(&leaving, Some(T0)).await;
    assert_eq!(live(T0 + 1, T0 - 1).await, 2, "not of a deactivated user");
}

/// The readiness check reads the sessions; it gives up by itself behind a
/// lock on the table, before the server's two seconds, and its connection comes back.
#[tokio::test]
async fn a_readiness_check_behind_a_lock_on_the_sessions_gives_up_by_itself() {
    let test = common::setup().await;
    test.check_ready().await.expect("ready without a lock");
    let mut holder = common::connect_past_the_store(&test.database_connection()).await;
    let mut lock = holder.begin().await.expect("the test's transaction");
    let locked = sqlx::raw_sql("LOCK TABLE sessions IN ACCESS EXCLUSIVE MODE");
    let locked = locked.execute(&mut *lock).await;
    locked.expect("the table lock is held");
    let checked = tokio::time::timeout(Duration::from_secs(2), test.check_ready()).await;
    assert!(
        matches!(checked, Ok(Err(StoreError::Database(_)))),
        "the statement gave up by itself: {checked:?}"
    );
    lock.rollback().await.expect("the table lock is let go");
    holder.close().await.expect("the connection closes");
    let ready = test.check_ready().await;
    ready.expect("ready once the lock is gone");
}
