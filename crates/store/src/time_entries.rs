//! Personal time tracking entries (`time_entries`) and single active timer storage.
//!
//! Rows live behind the organization wall (`org_id` + `org_wall` RLS on PostgreSQL), while
//! a partial unique index (`time_entries_one_active_per_user`) guarantees at most one
//! running timer per account across every organization. Cross-organization operations
//! (`active`, `start`, `stop`, `list`, `patch`, `delete`) run with the system's reach,
//! bind every statement strictly to `user_id = reader.user_id`, serialize per-user timer
//! transitions on the user's row (`FOR NO KEY UPDATE`), and fail closed against any organization the session does not open
//! ([`crate::directory::SessionTaken`]).

mod mutations;
mod queries;
mod rows;
mod workspace;

use fvoci_model::{
    StartedTimeEntry, TimeEntry, TimeEntryKind, TimeEntryList, TimeEntryPatch, TimeTargetKind,
    is_id,
};

use mutations::{apply_patch, lock_user_if_in_use, user_present_in_active_org};
use rows::{TIME_ENTRY_COLUMNS, empty_list, parse_entry_kind, push_filter_clauses};

use crate::Store;
use crate::blocks::Paging;
use crate::directory::Making;
use crate::error::StoreError;

/// Who reads or mutates their own time entries, and with which session.
///
/// Organizations that require a specific OIDC provider (`sso_required`) and personal spaces
/// of accounts with a password (`password_sign_in_required`) are hidden from sessions that
/// do not open them ([`crate::directory::SessionTaken::opened_by`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TimeReader<'a> {
    /// The account identifier of the session.
    pub user_id: &'a str,
    /// How the session was created and whether it has confirmed the account password.
    pub making: Making<&'a str>,
}

/// Target and metadata for creating or starting a time entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NewStoredTimeEntry<'a> {
    /// Optional workspace of the target.
    pub workspace_id: Option<&'a str>,
    /// Optional board or course of the target.
    pub container_id: Option<&'a str>,
    /// Optional card or unit of the target.
    pub block_id: Option<&'a str>,
    /// Optional snapshot of the target's kind.
    pub target_kind: Option<TimeTargetKind>,
    /// Optional snapshot of the target's title.
    pub target_title: Option<&'a str>,
    /// Activity kind.
    pub kind: TimeEntryKind,
    /// User note.
    pub note: &'a str,
}

/// Filters for [`Store::list_time_entries`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TimeEntryFilter<'a> {
    /// Inclusive start of the window (epoch ms): an entry is in it if it started in it,
    /// ran into it (`ended_at > from`) or is running since before it, when the window
    /// began before [`TimeEntryFilter::now`]; the summary counts only the part of each
    /// entry from `from` on.
    pub from: Option<i64>,
    /// Inclusive end of the window (epoch ms): an entry is in it if it started by `to`;
    /// the summary counts only the part of each entry up to `to`.
    pub to: Option<i64>,
    /// Optional activity kind filter.
    pub kind: Option<TimeEntryKind>,
    /// Optional target block identifier filter.
    pub block_id: Option<&'a str>,
    /// Optional target container identifier filter.
    pub container_id: Option<&'a str>,
    /// The time of the request (epoch ms), up to which a running timer runs: it meets no
    /// window that begins at `now` or later, wherever its start is. `None` counts every
    /// such window as met.
    pub now: Option<i64>,
}

/// Outcome of [`Store::patch_time_entry`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TimeEntryPatchOutcome {
    /// Entry was updated and returned.
    Updated(TimeEntry),
    /// No matching entry exists for this user in an open organization.
    NotFound,
    /// Resulting `ended_at` would be earlier than `started_at`.
    EndedBeforeStarted,
}

impl Store {
    /// Returns the caller's currently active timer, if one is running in an organization
    /// open to the session.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] or [`StoreError::Corrupt`] if the query fails.
    #[expect(
        clippy::disallowed_methods,
        reason = "active timer spans user open orgs"
    )]
    pub async fn active_time_entry(
        &self,
        reader: TimeReader<'_>,
    ) -> Result<Option<TimeEntry>, StoreError> {
        self.system()
            .with_conn(async |scope| queries::active_time_entry(scope, reader).await)
            .await
    }

    /// Atomically stops any currently running timer of `reader.user_id` (across all
    /// organizations) and starts a new active timer in `org_id`.
    ///
    /// If the stopped timer belonged to an organization the session does not open, it is
    /// still stopped in the database to maintain the single-active-timer invariant, while
    /// `stopped` is returned as `None` so nothing of the closed organization is revealed.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::UserNotFound`] if the user does not exist or is being erased,
    /// [`StoreError::NotFound`] if the user is no longer in an active `org_id`,
    /// [`StoreError::InvalidId`] if any identifier is invalid, or [`StoreError::Database`].
    #[expect(
        clippy::disallowed_methods,
        reason = "timer start stops active across orgs"
    )]
    pub async fn start_time_entry(
        &self,
        reader: TimeReader<'_>,
        org_id: &str,
        new: &NewStoredTimeEntry<'_>,
        now: i64,
    ) -> Result<StartedTimeEntry, StoreError> {
        self.system()
            .transaction(async |scope| {
                mutations::start_time_entry(scope, reader, org_id, new, now).await
            })
            .await
    }

    /// Stops the caller's currently running timer in an organization open to the session.
    /// Returns `None` if no visible active timer is running.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] or [`StoreError::Corrupt`] if a statement fails.
    #[expect(clippy::disallowed_methods, reason = "timer stop spans user open orgs")]
    pub async fn stop_time_entry(
        &self,
        reader: TimeReader<'_>,
        now: i64,
    ) -> Result<Option<TimeEntry>, StoreError> {
        self.system()
            .transaction(async |scope| mutations::stop_time_entry(scope, reader, now).await)
            .await
    }

    /// Inserts a completed manual time entry through an organization-scoped handle.
    ///
    /// Does not modify any active timer. The row's `org_id` is taken from this handle's
    /// [`Tenant`](crate::Tenant), so PostgreSQL RLS enforces tenant isolation directly.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`] if this handle names no organization,
    /// [`StoreError::UserNotFound`] if the account is deleted/erased,
    /// [`StoreError::NotFound`] if the user is no longer in the active organization,
    /// [`StoreError::InvalidId`] if any identifier is invalid, or [`StoreError::Database`].
    pub async fn create_time_entry(
        &self,
        user_id: &str,
        new: &NewStoredTimeEntry<'_>,
        started_at: i64,
        ended_at: i64,
        now: i64,
    ) -> Result<TimeEntry, StoreError> {
        self.transaction(async |scope| {
            mutations::create_time_entry(scope, user_id, new, started_at, ended_at, now).await
        })
        .await
    }

    /// Lists one page of the caller's time entries across all organizations open to the
    /// session, newest first (`started_at DESC, id DESC`), together with the aggregate
    /// summary across all matching entries from the same consistent read snapshot.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] or [`StoreError::Corrupt`] if a query fails.
    #[expect(clippy::disallowed_methods, reason = "time log spans user open orgs")]
    pub async fn list_time_entries(
        &self,
        reader: TimeReader<'_>,
        filter: &TimeEntryFilter<'_>,
        paging: Paging,
    ) -> Result<TimeEntryList, StoreError> {
        if filter.block_id.is_some_and(|id| !is_id(id))
            || filter.container_id.is_some_and(|id| !is_id(id))
        {
            return Ok(empty_list());
        }
        self.system()
            .read_snapshot(async |snapshot| {
                queries::list_time_entries(snapshot, reader, filter, paging).await
            })
            .await
    }

    /// Updates mutable fields (`kind`, `started_at`, `ended_at`, `note`) of one of the
    /// caller's time entries in an organization open to the session.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] or [`StoreError::Corrupt`] if a statement fails.
    #[expect(
        clippy::disallowed_methods,
        reason = "time entry edit spans user open orgs"
    )]
    pub async fn patch_time_entry(
        &self,
        reader: TimeReader<'_>,
        entry_id: &str,
        patch: &TimeEntryPatch,
        now: i64,
    ) -> Result<TimeEntryPatchOutcome, StoreError> {
        if !is_id(entry_id) {
            return Ok(TimeEntryPatchOutcome::NotFound);
        }
        self.system()
            .transaction(async |scope| {
                mutations::patch_time_entry(scope, reader, entry_id, patch, now).await
            })
            .await
    }

    /// Deletes one of the caller's time entries in an organization open to the session.
    /// Returns `true` if a row was deleted, `false` if no matching visible entry exists
    /// (including when `entry_id` is not a valid identifier).
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] or [`StoreError::Corrupt`] if a statement fails.
    #[expect(
        clippy::disallowed_methods,
        reason = "time entry delete spans user orgs"
    )]
    pub async fn delete_time_entry(
        &self,
        reader: TimeReader<'_>,
        entry_id: &str,
    ) -> Result<bool, StoreError> {
        if !is_id(entry_id) {
            return Ok(false);
        }
        self.system()
            .transaction(async |scope| mutations::delete_time_entry(scope, reader, entry_id).await)
            .await
    }

    /// Returns the default workspace identifier of `user_id`'s personal space, if active.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    #[expect(
        clippy::disallowed_methods,
        reason = "resolves caller personal workspace"
    )]
    pub async fn own_space_workspace_of(
        &self,
        user_id: &str,
    ) -> Result<Option<String>, StoreError> {
        self.system()
            .with_conn(async |scope| queries::own_space_workspace_of(scope, user_id).await)
            .await
    }

    /// Resolves the workspace identifier of a target `block_id` or `container_id` when the
    /// caller omitted `workspaceId`.
    ///
    /// Only returns a workspace where `user_id` is a workspace member AND has read standing
    /// on a non-template board/course (and non-template card or course unit when `block_id`
    /// is given), so an invalid or unreadable target behind an SSO wall never leaks via a
    /// 401 vs 404 oracle.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    #[expect(
        clippy::disallowed_methods,
        reason = "resolves time target across user orgs"
    )]
    pub async fn workspace_of_time_target(
        &self,
        user_id: &str,
        container_id: Option<&str>,
        block_id: Option<&str>,
    ) -> Result<Option<String>, StoreError> {
        if container_id.is_none() && block_id.is_none() {
            return Ok(None);
        }
        if block_id.is_some_and(|id| !is_id(id)) || container_id.is_some_and(|id| !is_id(id)) {
            return Ok(None);
        }
        self.system()
            .with_conn(async |scope| {
                queries::workspace_of_time_target(scope, user_id, container_id, block_id).await
            })
            .await
    }
}
