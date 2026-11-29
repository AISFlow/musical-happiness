//! What a [`Scope`] holds besides its connection: its clock, the organization it
//! reaches and the wall around it, whom its writes note, how many versions it keeps,
//! and the statements it starts.

use std::sync::atomic::{AtomicBool, Ordering};

#[cfg(debug_assertions)]
use super::locks;
use super::{
    ConnRef, Dialect, IntoSql, LockRank, Noting, Param, RowLock, Scope, Sql, SqlFragment,
    VersionsKept, is_sql_ident,
};
use crate::Tenant;
use crate::clock::Clock;
use crate::error::StoreError;

impl<'c> Scope<'c> {
    pub(crate) fn new(conn: ConnRef<'c>, tenant: Tenant, versions_kept: VersionsKept) -> Self {
        Self {
            conn,
            tenant,
            wall_open: matches!(tenant, Tenant::System),
            clock: None,
            wrote: false,
            writes: None,
            visibility: None,
            versions_kept,
            search_outbox: None,
            noting: Noting::Named,
            agent: None,
            #[cfg(debug_assertions)]
            locks: Vec::new(),
        }
    }

    /// Records a lock acquisition at `(rank, key)`, as strong as `lock`, and asserts
    /// global lock ordering in debug and test builds.
    pub(crate) fn record_lock(&mut self, rank: LockRank, key: &str, lock: RowLock) {
        #[cfg(debug_assertions)]
        locks::push_checked_lock(&mut self.locks, rank, key, lock);
        #[cfg(not(debug_assertions))]
        let _ = (rank, key, lock);
    }

    /// Attaches the owning store's monotonic [`Clock`] to this scope.
    pub(crate) fn with_clock(self, clock: &'c Clock) -> Self {
        Self {
            clock: Some(clock),
            ..self
        }
    }

    /// Current monotonic time in milliseconds since the Unix epoch.
    pub(crate) fn now_millis(&self) -> i64 {
        self.clock
            .map_or_else(crate::clock::system_millis, Clock::now_millis)
    }

    pub(crate) fn is_wall_open(&self) -> bool {
        self.wall_open
    }

    pub(crate) fn open_wall(&mut self) {
        self.wall_open = true;
    }

    pub(crate) fn close_wall(&mut self) {
        self.wall_open = false;
    }

    /// The same scope, whose writes of blocks note whom to tell as `noting` says.
    pub(crate) fn noting(self, noting: Noting) -> Self {
        Self { noting, ..self }
    }

    /// The same scope, whose writes are those of `agent`, if any.
    pub(crate) fn acting(
        self,
        agent: Option<std::sync::Arc<crate::body_versions::AgentOfHandle>>,
    ) -> Self {
        Self { agent, ..self }
    }

    /// The agent whose writes these are; `None` for a person's.
    pub(crate) fn agent(&self) -> Option<crate::ByAgent<'_>> {
        self.agent
            .as_deref()
            .map(crate::body_versions::AgentOfHandle::by)
    }

    /// Whom the writes of blocks of this scope note to be told.
    pub(crate) fn notes(&self) -> Noting {
        self.noting
    }

    /// The same scope, which notes changes for the search server while `kept` says so.
    pub(crate) fn noting_for_search(self, kept: &'c AtomicBool) -> Self {
        Self {
            search_outbox: Some(kept),
            ..self
        }
    }

    /// Whether the changes of this scope are noted for the search server.
    pub(crate) fn keeps_search_outbox(&self) -> bool {
        self.search_outbox
            .is_some_and(|kept| kept.load(Ordering::Relaxed))
    }

    /// The same scope, which also sets `writes` when a statement that may write starts.
    pub(crate) fn reporting_writes_to(self, writes: Option<&'c AtomicBool>) -> Self {
        Self { writes, ..self }
    }

    pub(crate) fn tracking_visibility(
        self,
        visibility: &'c crate::visibility::Writing<'c>,
    ) -> Self {
        Self {
            visibility: Some(visibility),
            ..self
        }
    }

    /// Notes that a statement that may write starts.
    pub(super) fn starts_writing(&mut self, sql: &Sql) {
        if let Some(visibility) = self.visibility
            && !sql.changes_no_access
        {
            visibility.statement(&sql.text);
        }
        self.wrote = true;
        if let Some(writes) = self.writes {
            writes.store(true, Ordering::Relaxed);
        }
    }

    /// The operation changes what is read of the organization `org_id` without
    /// writing a table of it, whatever organization the scope reaches: that one's
    /// cached reads are thrown away, and no other's.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidId`] if `org_id` is no identifier.
    pub(crate) fn invalidate_visibility_of(&self, org_id: &str) -> Result<(), StoreError> {
        let Tenant::Org(org) = Tenant::org(org_id)? else {
            return Err(StoreError::InvalidId(org_id.to_owned()));
        };
        if let Some(visibility) = self.visibility {
            visibility.invalidate_of(org);
        }
        Ok(())
    }

    /// Whether the operation ran a statement that may have changed something. One that
    /// only read has nothing to commit.
    pub(crate) fn wrote(&self) -> bool {
        self.wrote
    }

    /// The organization whose rows the operation reaches, as a query parameter: for
    /// the statements that name the organization themselves.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`] if the store's handle names none.
    pub(crate) fn org(&self) -> Result<Param, StoreError> {
        if let Tenant::Org(org_id) = self.tenant {
            Ok(Param::Id(Some(org_id)))
        } else {
            Err(StoreError::NoOrganization)
        }
    }

    /// The identifier of the organization the operation reaches, if it names one.
    pub(crate) fn org_id(&self) -> Option<String> {
        self.tenant.org_id()
    }

    /// Whether the store's handle names an organization.
    pub(crate) fn has_org(&self) -> bool {
        matches!(self.tenant, Tenant::Org(_))
    }

    /// Runs `operation` as the organization `org_id`, which this transaction makes, in
    /// place of the one the scope reaches: the scope names it, and on PostgreSQL the
    /// transaction's wall is moved to it and back, so that the rows `operation` stores
    /// are the new organization's, and nothing of any other is in its reach meanwhile
    /// unless the scope has the system's reach, which stays what it was: it is neither
    /// asked for nor given up here. Only inside a transaction, whose setting the wall
    /// is. Nothing here knows that the organization is new: the one caller makes its
    /// identifier (`accounts::make_own_space`), and a test of the sources holds it to
    /// be the only one.
    ///
    /// For an organization nobody read anything of yet: its writes move the revision
    /// of the scope's own organization, not the new one's, which has no cached read to
    /// throw away ([`crate::visibility`]).
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidId`] if `org_id` is no identifier, the error of
    /// `operation`, and [`StoreError::Database`] if the wall cannot be moved. The wall
    /// is moved back whatever `operation` answered; where that fails after it failed,
    /// its error is the one returned, and the transaction is one PostgreSQL takes
    /// nothing more in.
    pub(crate) async fn in_new_organization<T>(
        &mut self,
        org_id: &str,
        operation: impl AsyncFnOnce(&mut Scope<'_>) -> Result<T, StoreError>,
    ) -> Result<T, StoreError> {
        let within = Tenant::org(org_id)?;
        let outer = self.tenant;
        self.move_wall_to(within).await?;
        self.tenant = within;
        let result = operation(self).await;
        self.tenant = outer;
        let back = self.move_wall_to(outer).await;
        match (result, back) {
            (Ok(value), Ok(())) => Ok(value),
            (Err(error), _) | (Ok(_), Err(error)) => Err(error),
        }
    }

    /// Tells the policies of a PostgreSQL transaction which organization's rows it
    /// reaches from here on: `tenant`'s, or no single one's. SQLite has no wall.
    async fn move_wall_to(&mut self, tenant: Tenant) -> Result<(), StoreError> {
        if self.dialect() != Dialect::Postgres {
            return Ok(());
        }
        let mut sql = self.sql(["SELECT set_config('", crate::ORG_SETTING, "', "]);
        sql.bind(tenant.org_id().unwrap_or_default())
            .push(", true)");
        self.fetch_optional(sql).await?;
        Ok(())
    }

    /// The conditions that hold each row of `pairs` to the organization of the row
    /// paired with it: `" AND a.org_id = b.org_id"` for each pair `(a, b)` of table
    /// names or aliases, where rows carry their organization (PostgreSQL), and nothing
    /// on SQLite. For the statements that reach across every organization and match rows
    /// by an identifier that the keys of the schema do not hold to one organization, or
    /// that do not take the keys on trust.
    pub(crate) fn same_organization(&self, pairs: &[(&'static str, &'static str)]) -> SqlFragment {
        for &(row, parent) in pairs {
            assert!(
                is_sql_ident(row) && is_sql_ident(parent),
                "invalid SQL table alias in same_organization: ({row:?}, {parent:?})"
            );
        }
        if self.dialect() == Dialect::Sqlite {
            return SqlFragment::new();
        }
        let mut out = SqlFragment::new();
        for &(row, parent) in pairs {
            out.push(" AND ")
                .push(row)
                .push(".org_id = ")
                .push(parent)
                .push(".org_id");
        }
        out
    }

    /// How many earlier versions of a comment are kept, at least one.
    pub(crate) fn comment_versions_kept(&self) -> usize {
        usize::try_from(self.versions_kept.of_comments).unwrap_or(usize::MAX)
    }

    /// How many versions of a card's body are kept, at least one.
    pub(crate) fn body_versions_kept(&self) -> i64 {
        i64::from(self.versions_kept.of_bodies)
    }

    /// Maximum total serialized bytes of kept versions of a card's body, at least one.
    pub(crate) fn body_versions_max_bytes(&self) -> u64 {
        self.versions_kept.body_max_bytes
    }

    /// The dialect of the connected database.
    pub(crate) fn dialect(&self) -> Dialect {
        match self.conn {
            ConnRef::Sqlite(_) => Dialect::Sqlite,
            ConnRef::Postgres(_) => Dialect::Postgres,
        }
    }

    /// Starts a statement with static SQL text.
    pub(crate) fn sql(&self, text: impl IntoSql) -> Sql {
        Sql {
            dialect: self.dialect(),
            text: text.into_sql_string(),
            params: Vec::new(),
            invalid_id: None,
            changes_no_access: false,
            may_lock: false,
        }
    }

    /// Starts a statement from raw SQL text in test code only.
    #[cfg(any(test, feature = "test-util"))]
    pub(crate) fn sql_unchecked(&self, text: &str) -> Sql {
        Sql {
            dialect: self.dialect(),
            text: text.to_owned(),
            params: Vec::new(),
            invalid_id: None,
            changes_no_access: false,
            may_lock: true,
        }
    }
}
