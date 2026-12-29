//! What a handle of the store does of itself: the handles of the same database that reach
//! other rows, what the database answers of itself, and the connections and transactions
//! every call of the crate runs in, which begin by saying whose rows they reach.

use std::{sync::Arc, time::Duration};

use sqlx::Connection as _;
use sqlx::postgres::Postgres;

use super::db::Scope;
use super::observe::Watch;
use super::{
    Access, ByAgent, LOG_TARGET, Observer, Store, StoreError, Tenant, board_automations,
    body_versions, clock, db, revisions, schema, visibility,
};

/// How long the read of [`Store::check_ready`] may run on PostgreSQL: less than the two
/// seconds the server's readiness check waits, so that the read ends by itself soon
/// after its caller gives it up, if not before, and does not keep its connection.
const READY_STATEMENT_TIMEOUT: Duration = Duration::from_millis(1500);

impl Store {
    /// Returns the store's shared monotonic [`Clock`](super::Clock).
    #[must_use]
    pub fn clock(&self) -> &clock::Clock {
        &self.inner.clock
    }

    /// Returns the current monotonic timestamp in milliseconds since the Unix epoch.
    #[must_use]
    pub fn now_millis(&self) -> i64 {
        self.inner.clock.now_millis()
    }

    /// Tells `observer` about every call of this store and of every handle to the same
    /// database, from now on: how long it took, whether it wrote, how it ended, and how
    /// long it waited for a connection. A store has one observer; if it has one already,
    /// that one stays and `false` is returned.
    #[must_use]
    pub fn observe(&self, observer: Box<dyn Observer>) -> bool {
        self.inner.observer.set(observer).is_ok()
    }

    /// A call of `access` watched, if there is an observer.
    pub(crate) fn watch(&self, access: Access) -> Option<Watch<'_>> {
        Watch::start(self.inner.observer.get().map(Box::as_ref), access)
    }

    /// A handle to the same database that reaches the rows of `tenant`.
    #[must_use]
    pub fn scoped(&self, tenant: Tenant) -> Self {
        Self {
            inner: Arc::clone(&self.inner),
            tenant,
            noting: self.noting,
            agent: self.agent.clone(),
        }
    }

    /// A handle to the same database whose writes are an agent's, through a personal
    /// API token of the user who writes: the updates of a body it logs are the token's
    /// ([`Store::append_body_updates`]), and whom its writes of blocks name is told of
    /// them as the agent's doing, its user as well where the token asks for that.
    #[must_use]
    pub fn by_agent(&self, agent: ByAgent<'_>) -> Self {
        Self {
            agent: Some(Arc::new(body_versions::AgentOfHandle::of(agent))),
            ..self.clone()
        }
    }

    /// A handle to the same database whose writes of blocks note nothing to tell
    /// anybody, as their writer asked (`disableNotify`): what is written was said
    /// before, a copy or a change taken back or made again. Such writes also do not
    /// trigger board automations. Who writes a card, a page or a comment watches it all
    /// the same, as any writer does; nobody else comes to.
    #[must_use]
    pub fn quietly(&self) -> Self {
        Self {
            noting: db::Noting::Quietly,
            ..self.clone()
        }
    }

    /// A handle to the same database that reaches the rows of one organization.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidId`] if the text is not an identifier.
    pub fn for_org(&self, org_id: &str) -> Result<Self, StoreError> {
        Ok(self.scoped(Tenant::org(org_id)?))
    }

    /// Whose rows this handle reaches.
    pub fn tenant(&self) -> Tenant {
        self.tenant
    }

    /// Returns the version string the database reports about itself.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    pub async fn db_version(&self) -> Result<String, StoreError> {
        self.with_conn(async |scope| {
            let sql = scope.sql("SELECT current_setting('server_version')");
            Ok(scope.first(sql).await?.unwrap_or_default())
        })
        .await
    }

    /// Reads one row of the sessions at most, to see that the database answers and holds
    /// the table every signed-in request reads: one connection, one read of the sessions
    /// after setting its statement timeout. A database that answers but has lost this
    /// server's tables is not one it can serve from; the schema as a whole is not
    /// compared. The statement gives up after one and a half seconds, also while it waits for a lock on the table
    /// (a `VACUUM FULL`, a migration): a check its caller gave up does not keep its
    /// connection from the pool until the lock goes.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if no connection comes or a statement fails.
    pub async fn check_ready(&self) -> Result<(), StoreError> {
        self.with_conn(async |scope| {
            // For this transaction only; a plain SELECT, so the call stays a read.
            let mut sql = scope.sql("SELECT set_config('statement_timeout', ");
            sql.bind(format!("{}ms", READY_STATEMENT_TIMEOUT.as_millis()))
                .push(", true)");
            scope.fetch_optional(sql).await?;
            let sql = scope.sql("SELECT 1 FROM sessions LIMIT 1");
            scope.fetch_optional(sql).await.map(|_| ())
        })
        .await
    }

    /// The role the store connects as and the schema it works in, for what a server
    /// says of them.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if they cannot be read.
    pub async fn role_and_schema(&self) -> Result<(String, String), StoreError> {
        schema::whereabouts(self).await
    }

    /// The name of the role the store connects as, if the wall between organizations
    /// does not hold it: a superuser, or a role with `BYPASSRLS`, passes every
    /// row-level security policy. `None` for a role the wall holds.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    pub async fn role_past_the_wall(&self) -> Result<Option<String>, StoreError> {
        self.with_conn(async |scope| {
            let sql = scope.sql(
                "SELECT rolname::text FROM pg_roles \
                 WHERE rolname = current_user AND (rolsuper OR rolbypassrls)",
            );
            scope.first(sql).await
        })
        .await
    }

    /// Closes every connection. Operations started afterwards fail.
    pub async fn close(&self) {
        self.inner.pool.close().await;
    }

    /// Runs a read-only `operation` on one connection. Single-statement writes use
    /// [`Store::with_write_conn`], which the observer is told as writes.
    ///
    /// It runs in a transaction, as [`Store::transaction`] does: only a transaction
    /// carries whose rows it reaches
    /// ([`Tenant`]) without leaving that on the connection. An operation that only read
    /// (every statement a plain `SELECT`) does not wait for its transaction to end: it
    /// is rolled back, which for a read is what a commit is.
    pub(crate) async fn with_conn<T>(
        &self,
        operation: impl AsyncFnOnce(&mut Scope<'_>) -> Result<T, StoreError>,
    ) -> Result<T, StoreError> {
        let watch = self.watch(Access::Read);
        let visibility = self.inner.visibility.writing(self.tenant);
        let auth = self.inner.revisions.writing(self.tenant.org_uuid());
        let (result, access) = self
            .on_conn(watch.as_ref(), &visibility, &auth, operation)
            .await;
        drop(visibility);
        drop(auth);
        if let Some(watch) = watch {
            watch.finish(access, &result);
        }
        result
    }

    /// Runs a single-statement write on a connection from the pool.
    pub(crate) async fn with_write_conn<T>(
        &self,
        operation: impl AsyncFnOnce(&mut Scope<'_>) -> Result<T, StoreError>,
    ) -> Result<T, StoreError> {
        let watch = self.watch(Access::Write);
        let visibility = self.inner.visibility.writing(self.tenant);
        let auth = self.inner.revisions.writing(self.tenant.org_uuid());
        let (result, access) = self
            .on_conn(watch.as_ref(), &visibility, &auth, operation)
            .await;
        drop(visibility);
        drop(auth);
        if let Some(watch) = watch {
            watch.finish(access, &result);
        }
        result
    }

    /// The work of [`Store::with_conn`], and whether a statement wrote.
    async fn on_conn<T>(
        &self,
        watch: Option<&Watch<'_>>,
        visibility: &visibility::Writing<'_>,
        auth: &revisions::Writing<'_>,
        operation: impl AsyncFnOnce(&mut Scope<'_>) -> Result<T, StoreError>,
    ) -> (Result<T, StoreError>, Access) {
        let mut conn = match Watch::acquire(watch, &self.inner.pool).await {
            Ok(conn) => conn,
            Err(error) => return (Err(error.into()), Access::Read),
        };
        let mut tx = match conn.begin_with(self.tenant.begin_on_postgres()).await {
            Ok(tx) => tx,
            Err(error) => return (Err(error.into()), Access::Read),
        };
        let mut scope = self
            .scope(&mut tx, visibility, auth)
            .reporting_writes_to(watch.map(Watch::writes));
        let result = operation(&mut scope).await;
        let access = Access::of(&scope);
        if access == Access::Write {
            (finish(result, tx, visibility, auth).await, access)
        } else {
            // Nothing to keep or to undo, so nothing to wait for. The dropped transaction
            // is rolled back with the check the pool makes of every connection it takes
            // back, in the one message that check is, behind the caller: the connection
            // is back as soon as it would be were a read no transaction.
            drop(tx);
            (result, access)
        }
    }

    /// A scope of this handle on `conn`, the same for a transaction and a lone
    /// connection: the store's clock, the bound of its analysis for the search, whom the
    /// handle's writes of blocks tell and whose writes they are, and `visibility`/`auth`,
    /// which they move.
    fn scope<'c>(
        &'c self,
        conn: &'c mut sqlx::PgConnection,
        visibility: &'c visibility::Writing<'c>,
        auth: &'c revisions::Writing<'c>,
    ) -> Scope<'c> {
        Scope::new(conn, self.tenant, self.versions_kept())
            .with_clock(&self.inner.clock)
            .bounded_by_plans(&self.inner.entitlements_on)
            .noting(self.noting)
            .acting(self.agent.clone())
            .automating(self.inner.automation_gate.get().copied())
            .tracking_visibility(visibility)
            .tracking_revisions(auth)
    }

    /// Runs `operation` in a transaction, committing if it succeeds and rolling back if
    /// it fails.
    pub(crate) async fn transaction<T>(
        &self,
        operation: impl AsyncFnOnce(&mut Scope<'_>) -> Result<T, StoreError>,
    ) -> Result<T, StoreError> {
        let watch = self.watch(Access::Write);
        let visibility = self.inner.visibility.writing(self.tenant);
        let auth = self.inner.revisions.writing(self.tenant.org_uuid());
        let result = self
            .in_transaction(watch.as_ref(), &visibility, &auth, operation)
            .await;
        drop(visibility);
        drop(auth);
        if let Some(watch) = watch {
            watch.finish(Access::Write, &result);
        }
        result
    }

    /// The work of [`Store::transaction`].
    async fn in_transaction<T>(
        &self,
        watch: Option<&Watch<'_>>,
        visibility: &visibility::Writing<'_>,
        auth: &revisions::Writing<'_>,
        operation: impl AsyncFnOnce(&mut Scope<'_>) -> Result<T, StoreError>,
    ) -> Result<T, StoreError> {
        let mut conn = Watch::acquire(watch, &self.inner.pool).await?;
        let mut tx = conn.begin_with(self.tenant.begin_on_postgres()).await?;
        let mut scope = self.scope(&mut tx, visibility, auth);
        let result = match operation(&mut scope).await {
            // What a write left to its automations runs in its transaction, whatever
            // the write: one that answers with what they changed settled them itself.
            Ok(value) => board_automations::settle_left(&mut scope)
                .await
                .map(|()| value),
            Err(error) => Err(error),
        };
        drop(scope);
        finish(result, tx, visibility, auth).await
    }
}

/// Commits `tx` if the operation succeeded and rolls it back otherwise.
async fn finish<T>(
    result: Result<T, StoreError>,
    tx: sqlx::Transaction<'_, Postgres>,
    visibility: &visibility::Writing<'_>,
    auth: &revisions::Writing<'_>,
) -> Result<T, StoreError> {
    match result {
        Ok(value) => {
            tx.commit().await.map_err(StoreError::from_commit)?;
            visibility.settled();
            auth.settled();
            Ok(value)
        }
        Err(error) => {
            if let Err(rollback_error) = tx.rollback().await {
                // The operation's own error says why it failed; the rollback's is
                // logged with it, and leaves the write unsettled.
                tracing::error!(target: LOG_TARGET, error = %rollback_error, cause = %error, "transaction rollback failed");
                return Err(error);
            }
            visibility.settled();
            auth.settled();
            Err(error)
        }
    }
}
