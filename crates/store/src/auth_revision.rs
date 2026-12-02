//! Transactional revisions for authentication credentials and container metadata.
//!
//! [`AuthRevision`] tracks every write to `sessions`, `api_tokens`, `api_token_workspaces`,
//! and `users`, kept strictly separate from per-organization [`crate::visibility`] so
//! session touches and profile updates never invalidate organization authorization caches.
//! [`ContainerRevision`] tracks container metadata writes (excluding `next_card_number`
//! increments when cards are created) so cached container payloads stay exact alongside
//! per-organization visibility revisions.
//!
//! Each write increments its epoch before executing SQL and holds an active-writer barrier
//! until commit or rollback finishes. An abandoned write whose future drops before commit
//! or rollback leaves the epoch uncacheable for [`crate::visibility::settle_after`].

use std::sync::RwLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use tokio::sync::watch;

use crate::Store;
use crate::visibility::{SETTLE, VERSION_WAIT};

/// A committed revision of global authentication data (`sessions`, `api_tokens`,
/// `api_token_workspaces`, and `users`), and whether reads at it may be cached.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AuthRevision {
    revision: u64,
    cacheable: bool,
}

impl AuthRevision {
    /// Returns `false` after an abandoned authentication write until the settle window
    /// elapses, or if an active writer outlasts the wait bound.
    #[must_use]
    pub fn cacheable(self) -> bool {
        self.cacheable
    }
}

/// A committed revision of container metadata rows (`containers` writes other than
/// `next_card_number` increments), and whether cached container payloads remain reusable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContainerRevision {
    revision: u64,
    cacheable: bool,
}

impl ContainerRevision {
    /// Returns `false` after an abandoned container write until the settle window elapses,
    /// or if an active writer outlasts the wait bound.
    #[must_use]
    pub fn cacheable(self) -> bool {
        self.cacheable
    }
}

#[derive(Debug, Default, Clone, Copy)]
struct Count {
    revision: u64,
    writers: usize,
    unsettled_until: Option<Instant>,
}

impl Count {
    fn start(&mut self) {
        self.writers += 1;
        self.revision = self.revision.wrapping_add(1);
    }

    fn end(&mut self, unsettled_until: Option<Instant>) {
        self.writers = self.writers.saturating_sub(1);
        self.revision = self.revision.wrapping_add(1);
        if unsettled_until.is_some() {
            self.unsettled_until = unsettled_until;
        }
    }

    fn settled(self) -> bool {
        self.unsettled_until
            .is_none_or(|until| Instant::now() >= until)
    }
}

/// One writer-barrier revision counter with abandoned-write settle tracking.
#[derive(Debug)]
struct Epoch {
    state: RwLock<Count>,
    changed: watch::Sender<u64>,
}

impl Default for Epoch {
    fn default() -> Self {
        Self {
            state: RwLock::default(),
            changed: watch::channel(0).0,
        }
    }
}

impl Epoch {
    fn start(&self) {
        self.state.write().expect("epoch write lock").start();
        self.notify();
    }

    /// Ends one writer if the lock is unpoisoned (safe to call from `Drop`).
    fn try_end(&self, unsettled: Option<Instant>) {
        if let Ok(mut count) = self.state.write() {
            count.end(unsettled);
        }
        self.notify();
    }

    fn notify(&self) {
        self.changed
            .send_modify(|step| *step = step.wrapping_add(1));
    }

    fn snapshot_if_idle(&self) -> Option<(u64, bool)> {
        let count = self.state.read().expect("epoch read lock");
        (count.writers == 0).then(|| (count.revision, count.settled()))
    }

    fn current_uncacheable(&self) -> (u64, bool) {
        let count = self.state.read().expect("epoch read lock");
        (count.revision, false)
    }

    async fn version_within(&self, max_wait: Duration) -> (u64, bool) {
        if let Some(settled) = self.snapshot_if_idle() {
            return settled;
        }
        let mut changes = self.changed.subscribe();
        let deadline = tokio::time::Instant::now() + max_wait;
        loop {
            if let Some(settled) = self.snapshot_if_idle() {
                return settled;
            }
            if tokio::time::timeout_at(deadline, changes.changed())
                .await
                .is_err()
            {
                return self.current_uncacheable();
            }
        }
    }
}

/// Store-level tracker holding the independent authentication and container-metadata
/// epochs.
#[derive(Debug)]
pub(crate) struct AuthRevisions {
    auth: Epoch,
    containers: Epoch,
    settle: Duration,
}

impl Default for AuthRevisions {
    fn default() -> Self {
        Self::settling_for(SETTLE)
    }
}

impl AuthRevisions {
    pub(crate) fn settling_for(settle: Duration) -> Self {
        Self {
            auth: Epoch::default(),
            containers: Epoch::default(),
            settle,
        }
    }

    pub(crate) fn writing(&self) -> Writing<'_> {
        Writing {
            revisions: self,
            auth_started: AtomicBool::new(false),
            containers_started: AtomicBool::new(false),
            finished: AtomicBool::new(false),
        }
    }

    pub(crate) async fn auth_revision(&self) -> AuthRevision {
        let (revision, cacheable) = self.auth.version_within(VERSION_WAIT).await;
        AuthRevision {
            revision,
            cacheable,
        }
    }

    pub(crate) async fn container_revision(&self) -> ContainerRevision {
        let (revision, cacheable) = self.containers.version_within(VERSION_WAIT).await;
        ContainerRevision {
            revision,
            cacheable,
        }
    }
}

/// Guard spanning a connection or transaction, matching [`crate::visibility::Writing`].
#[derive(Debug)]
pub(crate) struct Writing<'a> {
    revisions: &'a AuthRevisions,
    auth_started: AtomicBool,
    containers_started: AtomicBool,
    finished: AtomicBool,
}

impl Writing<'_> {
    /// Inspects a writing SQL statement before it runs and arms any affected epoch barrier.
    pub(crate) fn statement(&self, text: &str) {
        if !self.auth_started.load(Ordering::Relaxed) && writes_auth_table(text) {
            self.revisions.auth.start();
            self.auth_started.store(true, Ordering::Relaxed);
        }
        if !self.containers_started.load(Ordering::Relaxed) && writes_container_metadata(text) {
            self.revisions.containers.start();
            self.containers_started.store(true, Ordering::Relaxed);
        }
    }

    /// Marks the transaction as cleanly committed or rolled back before `Drop`.
    pub(crate) fn settled(&self) {
        self.finished.store(true, Ordering::Relaxed);
    }
}

impl Drop for Writing<'_> {
    fn drop(&mut self) {
        let auth = *self.auth_started.get_mut();
        let containers = *self.containers_started.get_mut();
        if !auth && !containers {
            return;
        }
        let unsettled = (!*self.finished.get_mut()).then(|| Instant::now() + self.revisions.settle);
        if auth {
            self.revisions.auth.try_end(unsettled);
        }
        if containers {
            self.revisions.containers.try_end(unsettled);
        }
    }
}

impl Store {
    /// Returns the committed authentication revision after active auth writers finish.
    ///
    /// Cached session, personal API token, and workspace-access reads remain valid only
    /// while [`AuthRevision::cacheable`] is `true` and the revision is unchanged.
    pub async fn auth_revision(&self) -> AuthRevision {
        self.inner.auth_revision.auth_revision().await
    }

    /// Returns the committed container-metadata revision after active container writers
    /// finish.
    ///
    /// Cached container payloads remain valid only while [`ContainerRevision::cacheable`]
    /// is `true` and the revision is unchanged alongside [`Store::visibility_version`].
    pub async fn container_revision(&self) -> ContainerRevision {
        self.inner.auth_revision.container_revision().await
    }

    /// Starts and abandons a real transaction writing `sessions` so integration tests can
    /// verify the `!cacheable()` safety fallback without mocking.
    ///
    /// # Panics
    ///
    /// Panics if the abandoned test write completes unexpectedly instead of remaining
    /// pending until dropped.
    #[cfg(feature = "test-util")]
    pub async fn abandon_auth_write_for_test(&self) {
        let reached = tokio::sync::Notify::new();
        let mut writing = Box::pin(self.transaction(async |scope| {
            let sql = scope.sql("UPDATE sessions SET last_used_at = last_used_at WHERE 1 = 0");
            scope.execute(sql).await?;
            reached.notify_one();
            std::future::pending::<Result<(), crate::StoreError>>().await
        }));
        tokio::select! {
            result = &mut writing => panic!("abandoned auth test write must stay pending: {result:?}"),
            () = reached.notified() => {}
        }
        drop(writing);
    }

    /// Starts and abandons a real transaction writing `organizations` so integration tests
    /// can verify the `!cacheable()` safety fallback on visibility revisions.
    ///
    /// # Panics
    ///
    /// Panics if the abandoned test write completes unexpectedly instead of remaining
    /// pending until dropped.
    #[cfg(feature = "test-util")]
    pub async fn abandon_visibility_write_for_test(&self) {
        let reached = tokio::sync::Notify::new();
        let mut writing = Box::pin(self.transaction(async |scope| {
            let sql = scope.sql("UPDATE organizations SET name = name WHERE 1 = 0");
            scope.execute(sql).await?;
            reached.notify_one();
            std::future::pending::<Result<(), crate::StoreError>>().await
        }));
        tokio::select! {
            result = &mut writing => panic!("abandoned visibility test write must stay pending: {result:?}"),
            () = reached.notified() => {}
        }
        drop(writing);
    }
}

/// Tokenizes SQL while keeping quoted schema-qualified identifiers (`"public"."sessions"`)
/// intact as a single token before extracting the unqualified table name.
fn sql_ident_tokens(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '.' && c != '"')
        .map(|token| token.trim_matches('.'))
        .filter(|token| !token.is_empty())
}

/// Unqualified, unquoted table identifier of a SQL token.
fn bare_unquoted_table(token: &str) -> &str {
    token.rsplit('.').next().unwrap_or(token).trim_matches('"')
}

/// Whether `text` writes (`UPDATE`, `INTO`, `DELETE FROM`, or `TRUNCATE`) any table in
/// `targets`, including inside CTEs and multi-statement strings.
fn writes_tables(text: &str, targets: &[&str]) -> bool {
    let words: Vec<&str> = sql_ident_tokens(text).collect();
    let matches_target = |raw: &str| {
        let table = bare_unquoted_table(raw);
        targets.iter().any(|name| table.eq_ignore_ascii_case(name))
    };
    let mut truncating = false;
    for (at, &verb) in words.iter().enumerate() {
        let bare = bare_unquoted_table(verb);
        if bare.eq_ignore_ascii_case("truncate") {
            truncating = true;
            continue;
        }
        if truncating && matches_target(verb) {
            return true;
        }
        let deletes = bare.eq_ignore_ascii_case("from")
            && at > 0
            && bare_unquoted_table(words[at - 1]).eq_ignore_ascii_case("delete");
        let writes =
            bare.eq_ignore_ascii_case("update") || bare.eq_ignore_ascii_case("into") || deletes;
        if !writes {
            continue;
        }
        let mut target_at = at + 1;
        if words
            .get(target_at)
            .is_some_and(|w| bare_unquoted_table(w).eq_ignore_ascii_case("only"))
        {
            target_at += 1;
        }
        if words.get(target_at).is_some_and(|raw| matches_target(raw)) {
            return true;
        }
    }
    false
}

/// Whether a write statement targets any global authentication table (`sessions`,
/// `api_tokens`, `api_token_workspaces`, or `users`).
fn writes_auth_table(text: &str) -> bool {
    const AUTH_TABLES: [&str; 4] = ["sessions", "api_tokens", "api_token_workspaces", "users"];
    writes_tables(text, &AUTH_TABLES)
}

/// Whether a write statement mutates `containers` beyond a lone `next_card_number`
/// counter update (which is not part of `fvoci_model::Container`).
fn writes_container_metadata(text: &str) -> bool {
    if !writes_tables(text, &["containers"]) {
        return false;
    }
    !is_only_next_card_number_update(text)
}

/// Recognizes single-statement `UPDATE containers SET next_card_number = ... WHERE ...`
/// without any additional assigned columns.
fn is_only_next_card_number_update(text: &str) -> bool {
    if text.contains(';') {
        return false;
    }
    let mut words = sql_ident_tokens(text);
    let prefix_ok = matches!(
        (words.next(), words.next(), words.next(), words.next()),
        (Some(update), Some(table), Some(set), Some(col))
            if update.eq_ignore_ascii_case("update")
                && bare_unquoted_table(table).eq_ignore_ascii_case("containers")
                && set.eq_ignore_ascii_case("set")
                && bare_unquoted_table(col).eq_ignore_ascii_case("next_card_number")
    );
    if !prefix_ok {
        return false;
    }
    let mut seen_set = false;
    for part in text.split_whitespace() {
        let lower = part.to_ascii_lowercase();
        if !seen_set {
            if lower == "set" {
                seen_set = true;
            }
            continue;
        }
        if lower == "where" || lower == "returning" {
            break;
        }
        if part.contains(',') {
            return false;
        }
    }
    seen_set
}

const _: () = {
    const fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<AuthRevision>();
    assert_send_sync::<ContainerRevision>();
    assert_send_sync::<AuthRevisions>();
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auth_classifier_detects_all_auth_writes_and_ignores_reads_and_block_writes() {
        for sql in [
            "DELETE FROM sessions WHERE id = $1",
            "UPDATE sessions SET last_used_at = $1 WHERE id = $2",
            "UPDATE public.\"sessions\" SET token_hash = $1 WHERE id = $2",
            "INSERT INTO api_tokens (id) VALUES ($1)",
            "UPDATE api_tokens SET revoked_at = $1 WHERE id = $2",
            "DELETE FROM api_token_workspaces WHERE token_id = $1",
            "UPDATE users SET processing_suspended_at = $1 WHERE id = $2",
            "DELETE FROM ONLY public.users WHERE id = $1",
            "WITH gone AS (DELETE FROM sessions RETURNING id) SELECT id FROM gone",
            "TRUNCATE TABLE sessions",
        ] {
            assert!(writes_auth_table(sql), "must detect auth write: {sql}");
        }
        for sql in [
            "INSERT INTO blocks (id, container_id) VALUES ($1, $2)",
            "INSERT INTO notification_outbox (org_id) SELECT u.id FROM users AS u",
            "UPDATE containers SET title = $1 WHERE id = $2",
            "DELETE FROM container_members WHERE container_id = $1 AND user_id = $2",
            "UPDATE body_docs SET agent_token_name = NULL WHERE agent_token_id IN (SELECT id FROM api_tokens WHERE user_id = $1)",
        ] {
            assert!(!writes_auth_table(sql), "must ignore non-auth write: {sql}");
        }
    }

    #[test]
    fn container_classifier_ignores_next_card_number_but_catches_metadata_updates() {
        assert!(!writes_container_metadata(
            "UPDATE containers SET next_card_number = next_card_number + 1 WHERE id = $1 RETURNING next_card_number - 1"
        ));
        assert!(writes_container_metadata(
            "UPDATE containers SET title = $1 WHERE id = $2"
        ));
        assert!(writes_container_metadata(
            "UPDATE containers SET next_card_number = 1, title = 'x' WHERE id = $1"
        ));
        assert!(writes_container_metadata(
            "UPDATE containers SET next_card_number = 1 WHERE id = $1; UPDATE containers SET title = 'x'"
        ));
        assert!(writes_container_metadata(
            "DELETE FROM containers WHERE id = $1"
        ));
        assert!(!writes_container_metadata(
            "UPDATE blocks SET title = $1 WHERE id = $2"
        ));
    }

    #[tokio::test]
    async fn active_auth_writer_blocks_revision_until_commit_or_rollback() {
        let revisions = std::sync::Arc::new(AuthRevisions::default());
        let before = revisions.auth_revision().await;
        assert!(before.cacheable(), "initial revision is cacheable");

        let writing = revisions.writing();
        writing.statement("DELETE FROM sessions WHERE id = $1");

        // While writer is active, version_within times out and returns uncacheable.
        let (rev_during, cacheable_during) = revisions
            .auth
            .version_within(Duration::from_millis(20))
            .await;
        assert!(
            !cacheable_during,
            "timeout while writer active is uncacheable"
        );
        assert_ne!(rev_during, before.revision, "revision moved on start");

        // A concurrent reader waiting on auth_revision() wakes immediately once settled.
        let waiter = tokio::spawn({
            let revisions = std::sync::Arc::clone(&revisions);
            async move { revisions.auth_revision().await }
        });
        tokio::task::yield_now().await;
        writing.settled();
        drop(writing);

        let after = tokio::time::timeout(Duration::from_secs(1), waiter)
            .await
            .expect("reader wakes after writer ends")
            .expect("reader task succeeds");
        assert!(after.cacheable(), "settled write stays cacheable");
        assert_ne!(after, before, "committed auth write moves revision");
    }

    #[tokio::test]
    async fn abandoned_auth_write_disables_caching_until_settle_window_elapses() {
        let revisions = AuthRevisions::settling_for(Duration::from_millis(40));
        let writing = revisions.writing();
        writing.statement("UPDATE users SET processing_suspended_at = $1");
        drop(writing);

        let unsettled = revisions.auth_revision().await;
        assert!(
            !unsettled.cacheable(),
            "abandoned auth write marks revision uncacheable"
        );
        // Unrelated container revision remains cacheable.
        assert!(
            revisions.container_revision().await.cacheable(),
            "container epoch stays independent of auth abandonment"
        );

        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(
            revisions.auth_revision().await.cacheable(),
            "auth revision becomes cacheable again after settle window"
        );
    }

    #[tokio::test]
    async fn store_abandoned_transaction_unsettles_auth_revision_only() {
        use crate::testing::TestDatabase;
        let directory = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/auth-revision-tests");
        let database = TestDatabase::create(&directory).await;
        let store = Store::connect(database.db_type(), database.database_connection())
            .await
            .expect("test store");
        let vis_before = store.visibility_version().await;
        let auth_before = store.auth_revision().await;
        assert!(vis_before.cacheable(), "visibility starts cacheable");
        assert!(auth_before.cacheable(), "auth starts cacheable");

        store.abandon_auth_write_for_test().await;

        let auth_after = store.auth_revision().await;
        assert!(!auth_after.cacheable(), "abandoned write unsettles auth");
        assert_ne!(
            auth_after, auth_before,
            "abandoned write moves auth revision"
        );
        assert_eq!(
            store.visibility_version().await,
            vis_before,
            "session write never disturbs visibility revision"
        );

        store.close().await;
        database.remove().await;
    }

    #[tokio::test]
    async fn auth_revision_settle_scales_with_sqlite_busy_timeout() {
        let directory = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/auth-revision-tests")
            .join(fvoci_model::new_id());
        std::fs::create_dir_all(&directory).expect("test dir");
        let path = directory.join("settle.db");
        let store = Store::open(
            crate::DbType::Sqlite,
            &format!("{}?busy_timeout_ms=120000", path.display()),
        )
        .await
        .expect("store opened");
        assert_eq!(
            store.inner.auth_revision.settle,
            Duration::from_secs(240),
            "auth settle scales with 2x busy_timeout"
        );
        store.close().await;
        std::fs::remove_dir_all(&directory).expect("cleanup");
    }
}
