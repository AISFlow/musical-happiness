//! Row locks, lock-rank verification (`LockRank`), and compile-time hold witnesses.
//!
//! Statements take locks only via [`Scope::row_lock`], [`Scope::rows_lock`], [`Scope::hold`],
//! [`Scope::first_held`], [`Scope::skipping_held`], or [`Scope::unranked_row_lock`], ending
//! the query with [`Sql::push_lock`]; `cargo xtask check` rejects raw locking clauses.

mod clause;

use std::marker::PhantomData;

use clause::holds_locking_clause;

use super::{FromRow, Scope, Sql, SqlFragment, is_sql_ident};
use crate::error::StoreError;

/// The clause a lock of [`Scope::row_lock`], [`Scope::skipping_held`] or
/// [`Scope::unranked_row_lock`] is taken by, for [`Sql::push_lock`]: what is recorded is
/// held only by the statement that it ends.
#[derive(Debug)]
#[must_use = "a lock that is recorded and not pushed is not taken"]
pub(crate) struct LockClause(SqlFragment);

impl Sql {
    /// Ends the statement with `clause`, by which it holds the rows it reads. The clause
    /// is used up: one recorded lock ends one statement.
    pub(crate) fn push_lock(&mut self, clause: LockClause) -> &mut Self {
        let LockClause(clause) = clause;
        self.may_lock = true;
        self.push(&clause)
    }
}

/// Fails, in a debug build, if `sql` holds a locking clause ([`holds_locking_clause`])
/// and no [`Sql::push_lock`] ended it: a lock no rank records, written however its
/// text was put together. A statement of raw text, which only tests write, is let be.
pub(super) fn check_clause(sql: &Sql) {
    debug_assert!(
        sql.may_lock || !holds_locking_clause(&sql.text),
        "a locking clause that no Scope::row_lock wrote: {}",
        sql.text
    );
}

/// Fails, in a debug build, if `text`, a checked read's ([`super::CheckedSelect`]),
/// holds a locking clause: a lock of a row is taken by a statement that
/// [`Sql::push_lock`] ended, whose rank is recorded.
pub(super) fn check_read(text: &str) {
    debug_assert!(
        !holds_locking_clause(text),
        "a locking clause in a checked read: {text}"
    );
}

/// Why a lock has no place in the order of [`LockRank`]: as two orders of the store take it on
/// either side of another lock, no rank fits it. A new one is a new variant, with its reason.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Unranked {
    /// The marks of a board's files (`file_refs::hold_marks`), taken only under the
    /// board, held live ([`LockRank::Container`]) or in its trash
    /// ([`LockRank::DeletedContainers`]). Boards made whole, by a copy or an import
    /// (`containers_and_blocks::create_containers`), mark their files before the
    /// membership of whoever makes them is held (`members::hold_creator`), as a rank
    /// before [`LockRank::WorkspaceMembers`] would have them do. What keeps them from
    /// that rank is a board that comes back from the trash: it marks its files after
    /// the members it reads (`members::has_acting_admin`). The two orders meet at no
    /// row: what boards made whole mark are rows they made themselves, and the files of
    /// a board in the trash are written only under its trash. The rank is theirs once a
    /// board that comes back marks its files before it reads its members.
    MarksOfBoardFiles,
    /// The link a registration was made by (`signups::hold_link_of`), held to give its
    /// use back: after the account that a sign-in through a provider signs in, and,
    /// under the turn of the links, after an organization taken again, whose row is held
    /// already. An acceptance holds a link before the trash and the members of its
    /// workspace ([`LockRank::Invitation`]).
    LinkOfRegistration,
    /// The webhook endpoints whose rows of deliveries a statement writes, held before it
    /// meets any of those rows, in the order of their identifiers: by a write that notes
    /// events (`webhook_outbox`, `FOR SHARE`), so that an endpoint turned off or deleted
    /// meanwhile is read as it is then, and by an erasure that forgets the account
    /// (`webhook_outbox::forget_actor`, `FOR NO KEY UPDATE`). The deletion of an
    /// endpoint, its turning off and a settling hold their one endpoint before its rows.
    /// A write notes its events amid what it holds, at every rank, and may hold more
    /// after (a card completed makes its next one), so no rank fits the endpoints.
    EndpointsBeforeTheirDeliveries,
}

/// How a statement holds the rows it reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RowLock {
    /// `FOR UPDATE`: as a deletion, or a change of the row's key, holds it.
    Update,
    /// `FOR NO KEY UPDATE`: as a change of the row holds it; what refers to the row is
    /// still added meanwhile.
    NoKeyUpdate,
    /// `FOR SHARE`: against any change, alongside other readers that hold it so.
    Share,
    /// `FOR KEY SHARE`: against a deletion or a change of the key only, as a reference
    /// to the row holds it.
    KeyShare,
}

impl RowLock {
    /// Where the lock stands by what it waits for: each waits for all that those weaker than it
    /// wait for, and more (`KEY SHARE` for an `UPDATE` alone, `UPDATE` for any).
    #[cfg(debug_assertions)]
    const fn strength(self) -> u8 {
        match self {
            Self::KeyShare => 0,
            Self::Share => 1,
            Self::NoKeyUpdate => 2,
            Self::Update => 3,
        }
    }

    /// This lock on the rows of `table` alone (`OF table`), a table or an alias of the
    /// statement's join.
    ///
    /// # Panics
    ///
    /// Panics if `table` is no plain name.
    pub(crate) fn of(self, table: &'static str) -> Locking {
        assert!(
            is_sql_ident(table),
            "invalid SQL table alias in a row lock: {table:?}"
        );
        Locking {
            lock: self,
            of: Some(table),
        }
    }
}

/// A [`RowLock`], on the rows of all the tables a statement reads or of one of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Locking {
    lock: RowLock,
    of: Option<&'static str>,
}

impl From<RowLock> for Locking {
    fn from(lock: RowLock) -> Self {
        Self { lock, of: None }
    }
}

impl Locking {
    /// The clause, for the end of a `SELECT`.
    fn clause(self) -> SqlFragment {
        let mut clause = SqlFragment::of(&[match self.lock {
            RowLock::Update => " FOR UPDATE",
            RowLock::NoKeyUpdate => " FOR NO KEY UPDATE",
            RowLock::Share => " FOR SHARE",
            RowLock::KeyShare => " FOR KEY SHARE",
        }]);
        if let Some(table) = self.of {
            clause.push(" OF ").push(table);
        }
        clause
    }

    /// The clause, as [`Locking::clause`], of the rows nobody else holds.
    fn skipping_clause(self) -> SqlFragment {
        let mut clause = self.clause();
        clause.push(" SKIP LOCKED");
        clause
    }

    /// The clause, ready to end a statement.
    fn lock_clause(self) -> LockClause {
        LockClause(self.clause())
    }
}

impl Scope<'_> {
    /// The clause by which the statement it ends holds the rows it reads under `lock`,
    /// which is recorded as taken at `(rank, key)`. Pushed last, as the statement is about to run.
    ///
    /// The key of a lock on one row is the row's; of a lock on the rows of something
    /// (the files of a board), that something's.
    pub(crate) fn row_lock(
        &mut self,
        rank: LockRank,
        key: &str,
        lock: impl Into<Locking>,
    ) -> LockClause {
        let lock = lock.into();
        self.record_lock(rank, key, lock.lock);
        lock.lock_clause()
    }

    /// The clause by which the statement it ends holds the rows it reads under `lock`,
    /// each recorded as taken at `rank` under its own key, in the order of `keys`: the
    /// order the statement takes them in, which its `ORDER BY` is to give.
    pub(crate) fn rows_lock<'k>(
        &mut self,
        rank: LockRank,
        keys: impl IntoIterator<Item = &'k str>,
        lock: impl Into<Locking>,
    ) -> LockClause {
        let lock = lock.into();
        for key in keys {
            self.record_lock(rank, key, lock.lock);
        }
        lock.lock_clause()
    }

    /// The clause by which the statement it ends holds, under `lock`, the rows it reads that no
    /// other transaction holds, and leaves out those one does (`SKIP LOCKED`). Such a statement
    /// waits for nobody, so the lock has no place in the order of [`LockRank`] and is not recorded.
    #[expect(
        clippy::unused_self,
        reason = "a statement is written in the scope that runs it"
    )]
    pub(crate) fn skipping_held(&self, lock: impl Into<Locking>) -> LockClause {
        LockClause(lock.into().skipping_clause())
    }

    /// The clause by which the statement it ends holds the rows it reads under `lock`,
    /// recorded at no rank, for the reason [`Unranked`] gives.
    #[expect(
        clippy::unused_self,
        reason = "a statement is written in the scope that runs it"
    )]
    pub(crate) fn unranked_row_lock(&self, _: Unranked, lock: impl Into<Locking>) -> LockClause {
        lock.into().lock_clause()
    }

    /// Holds the rows `sql` selects under `lock`, recorded at `(rank, key)` as
    /// [`Scope::row_lock`] records it. What the statement reads is not looked at.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the statement fails.
    pub(crate) async fn hold(
        &mut self,
        rank: LockRank,
        key: &str,
        mut sql: Sql,
        lock: impl Into<Locking>,
    ) -> Result<(), StoreError> {
        let clause = self.row_lock(rank, key, lock);
        sql.push_lock(clause);
        self.fetch_all(sql).await?;
        Ok(())
    }

    /// First row `sql` reads, held under `lock` and recorded at `rank` by its first column.
    pub(crate) async fn first_held<T: FromRow>(
        &mut self,
        rank: LockRank,
        mut sql: Sql,
        lock: impl Into<Locking>,
    ) -> Result<Option<T>, StoreError> {
        let lock = lock.into();
        sql.push_lock(lock.lock_clause());
        let Some(row) = self.fetch_optional(sql).await? else {
            return Ok(None);
        };
        let key: String = FromRow::from_row(&row)?;
        self.record_lock(rank, &key, lock.lock);
        T::from_row(&row).map(Some)
    }

    /// Every row `sql` reads, held under `lock` and recorded at `rank` by its first column
    /// in returned order (which `ORDER BY` must guarantee).
    pub(crate) async fn all_held<T: FromRow>(
        &mut self,
        rank: LockRank,
        mut sql: Sql,
        lock: impl Into<Locking>,
    ) -> Result<Vec<T>, StoreError> {
        let lock = lock.into();
        sql.push_lock(lock.lock_clause());
        let rows = self.fetch_all(sql).await?;
        rows.iter()
            .map(|row| {
                let key: String = FromRow::from_row(row)?;
                self.record_lock(rank, &key, lock.lock);
                T::from_row(row)
            })
            .collect()
    }
}

/// Global lock acquisition rank within a transaction (`debug_assert!` checked).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum LockRank {
    Instance,
    LinkTurn,
    Organization,
    /// The pending settings of an organization's provider, keyed by the organization:
    /// a trial holds them before the provider it writes them to.
    PendingProvider,
    /// The row of an organization's provider, held before the account that signs in,
    /// tries settings or makes a token through it.
    Provider,
    Workspace,
    /// A board, and with it the file records of it: those are held under the board at
    /// its place, keyed by it, so that a write that spans boards takes each with its
    /// files in the order of the boards.
    Container,
    /// The turn of a host's office hours (`board_forms::booking_claim`), under the page's
    /// board and before its card: a host's pages on two boards book no overlapping slots.
    BookingHost,
    /// A link into a workspace or a board, under the board it is of, before the trash
    /// and the membership of the workspace an acceptance reads.
    Invitation,
    /// An exam or a meeting of a course, under the course's board, before the
    /// membership and the account of whoever it is written for.
    CourseItem,
    DeletedContainers,
    Block,
    WorkspaceMembers,
    Users,
    /// A session, under its account.
    Session,
    /// An API token, under its account and its session.
    ApiToken,
    /// The turn of an address of the suppression list ([`Scope::take_address_turn`]),
    /// taken for each recipient of an event in the order of their digests.
    MailAddress,
    /// The plan of an organization (`org_entitlements`), held by what is counted against
    /// it last, after the account, the session and the links that let a member in.
    OrgPlan,
    /// A catalog of a workspace (`catalogs`), held under the workspace and the member who
    /// writes it, before its entries.
    Catalog,
    /// An entry of a catalog (`catalog_entries`), held before the blob of its cover.
    CatalogEntry,
    /// TUS upload session (`uploads`), held before WebDAV nodes, blob catalog, or storage counters.
    Upload,
    /// The root of a WebDAV tree (`dav_nodes` with no parent), held by every change of
    /// the tree before it reads the tree, the roots of two trees in the order of their
    /// identifiers (`dav::tree`).
    DavTree,
    /// WebDAV tree node (`dav_nodes`), locked in sorted `id` order before `DavLock` and `Blob`.
    DavNode,
    /// WebDAV write lock (`dav_locks`), locked after its `dav_nodes` anchor and before `Blob`.
    DavLock,
    /// Library item (`library_items`), sorted by `item_key`, after the tree of its file, as
    /// `PUT` holds them, and before [`Self::LibraryAnnotation`].
    LibraryItem,
    /// Synced PDF annotation (`library_annotations`), locked in sorted `annotation_key` order
    /// after [`Self::LibraryItem`].
    LibraryAnnotation,
    /// Content-addressed blob (`blobs`), held under `FOR UPDATE` on `(org_id, sha256)` or `blob_id`.
    Blob,
    /// Organization storage counter and reservations (`org_storage`, `storage_reservations`).
    OrgStorage,
}

/// Compile-time witness that [`crate::users::lock_instance`] holds the instance row.
#[derive(Debug, Clone, Copy)]
pub(crate) struct InstanceHeld<'c>(PhantomData<fn(&'c ()) -> &'c ()>);

impl InstanceHeld<'_> {
    pub(crate) const fn new() -> Self {
        Self(PhantomData)
    }
}

/// Compile-time witness that an organization row is held.
#[derive(Debug, Clone, Copy)]
pub(crate) struct OrganizationHeld<'c>(PhantomData<fn(&'c ()) -> &'c ()>);

impl OrganizationHeld<'_> {
    pub(crate) const fn new() -> Self {
        Self(PhantomData)
    }
}

/// Compile-time witness that [`crate::trash::hold_deleted_containers`] holds a
/// workspace's trashed containers in this transaction scope.
#[derive(Debug, Clone, Copy)]
pub(crate) struct DeletedContainersHeld<'c>(PhantomData<fn(&'c ()) -> &'c ()>);

impl DeletedContainersHeld<'_> {
    pub(crate) const fn new() -> Self {
        Self(PhantomData)
    }
}

/// The lock a pass of `rank` goes under, for the ranks a transaction takes again after
/// deeper locks: the rows of several organizations under the turn of several links, in
/// any order, since the turn lets one such transaction through at a time; and the
/// workspaces of an organization under its row, one pass a workspace in the order of
/// their keys, each with what it holds under it.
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
pub(super) struct TakenLock {
    pub(super) rank: LockRank,
    pub(super) key: String,
    pub(super) lock: RowLock,
}

#[cfg(debug_assertions)]
impl TakenLock {
    /// The rank, key and strength of the lock.
    #[cfg(test)]
    pub(super) fn parts(&self) -> (LockRank, &str, RowLock) {
        (self.rank, &self.key, self.lock)
    }
}

/// Records the lock of `key` at `rank`, asserting that it comes after what `locks` holds:
/// a deeper rank than the last lock, or the same rank and a greater key (any key for
/// [`LockRank::WorkspaceMembers`]). A new pass ([`pass_under`]) is checked against the
/// previous pass under the same lock, and nothing recorded is forgotten: what each pass
/// takes is checked within it, and a lock that is not a new pass against the last.
/// Nothing is a new pass once [`LockRank::Users`] is held. A lock held already is
/// taken again as [`strengthen`] says.
#[cfg(debug_assertions)]
pub(super) fn push_checked_lock(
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

#[cfg(test)]
mod tests;
