//! What a [`Scope`] holds besides its connection and its organization: its clock,
//! whom its writes note and what they tell, how many versions it keeps, the conditions
//! that hold rows to one organization, and the statements it starts.

use std::sync::atomic::{AtomicBool, Ordering};

#[cfg(debug_assertions)]
use super::locks;
use super::{
    ConnRef, Dialect, IntoSql, LockRank, Noting, RowLock, Scope, Sql, SqlFragment, is_sql_ident,
};
use crate::Tenant;
use crate::clock::Clock;
use crate::error::StoreError;

impl<'c> Scope<'c> {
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
