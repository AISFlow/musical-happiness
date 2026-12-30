//! Personal time tracking operations and single active timer orchestration.
//!
//! Every entry belongs strictly to the calling user (`session.user_id`) and is never
//! broadcast to websockets, posted to webhooks, indexed in search, or written to audit
//! logs. Linking an entry to a workspace, board, course, card, or unit goes through
//! [`App::enter_workspace`] and [`App::container_access`], enforcing both organization
//! SSO/password session walls and block read permissions.

mod target;

use fvoci_model::{
    CreateTimeEntryRequest, Session, StartTimeEntryRequest, StartedTimeEntry, TimeEntry,
    TimeEntryKind, TimeEntryList, TimeEntryPatch, WorkspaceRole,
};
use fvoci_store::{TimeEntryFilter, TimeEntryPatchOutcome, TimeReader};

use self::target::{ResolvedTarget, resolve_block_target, resolve_container_target};
use super::sso::Asker;
use super::{App, ListPage};
use crate::auth::now_millis;
use crate::error::AppError;

/// Filters passed from the HTTP layer to [`App::list_time_entries`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TimeEntryQuery<'a> {
    /// Inclusive lower bound on `started_at` (epoch ms).
    pub from: Option<i64>,
    /// Inclusive upper bound on `started_at` (epoch ms).
    pub to: Option<i64>,
    /// Optional activity kind filter.
    pub kind: Option<TimeEntryKind>,
    /// Optional linked block identifier filter.
    pub block_id: Option<&'a str>,
    /// Optional linked container identifier filter.
    pub container_id: Option<&'a str>,
}

impl App {
    /// Returns the caller's currently active timer, if one is running in an organization
    /// open to this session.
    ///
    /// # Errors
    ///
    /// Returns the store's error if the query fails.
    pub async fn active_time_entry(
        &self,
        session: &Session,
    ) -> Result<Option<TimeEntry>, AppError> {
        Ok(self
            .store()
            .active_time_entry(reader(session.into()))
            .await?)
    }

    /// Validates the optional target, atomically stops any existing active timer of the
    /// user (across organizations), and starts a new active timer.
    ///
    /// # Errors
    ///
    /// Returns 400 for invalid request fields, 401 (`sso_required` or
    /// `password_sign_in_required`) if the session does not open the target organization,
    /// or 404 if the target does not exist, is not readable, or is not a non-template
    /// card, unit, board, or course.
    pub async fn start_time_entry(
        &self,
        session: &Session,
        request: &StartTimeEntryRequest,
    ) -> Result<StartedTimeEntry, AppError> {
        request.check_request()?;
        let target = self
            .resolve_time_target(
                session,
                request.workspace_id.as_deref(),
                request.container_id.as_deref(),
                request.block_id.as_deref(),
            )
            .await?;
        let new = target.entry(request.kind, &request.note);
        Ok(self
            .store()
            .start_time_entry(reader(session.into()), &target.org_id, &new, now_millis())
            .await?)
    }

    /// Stops the caller's currently active timer in an organization open to this session.
    ///
    /// # Errors
    ///
    /// Returns 404 if no active timer is running in an open organization.
    pub async fn stop_time_entry(&self, session: &Session) -> Result<TimeEntry, AppError> {
        self.store()
            .stop_time_entry(reader(session.into()), now_millis())
            .await?
            .ok_or_else(|| AppError::not_found("active time entry"))
    }

    /// Lists one page of the caller's time entries across all organizations open to this
    /// session, along with the aggregate summary across all matching entries.
    ///
    /// # Errors
    ///
    /// Returns the store's error if the query fails.
    pub async fn list_time_entries(
        &self,
        session: &Session,
        query: &TimeEntryQuery<'_>,
        page: ListPage,
    ) -> Result<TimeEntryList, AppError> {
        let filter = TimeEntryFilter {
            from: query.from,
            to: query.to,
            kind: query.kind,
            block_id: query.block_id,
            container_id: query.container_id,
            now: Some(now_millis()),
        };
        Ok(self
            .store()
            .list_time_entries(reader(session.into()), &filter, page.paging())
            .await?)
    }

    /// Manually logs a completed time entry without affecting any active timer.
    ///
    /// # Errors
    ///
    /// Returns 400 for invalid timestamps or note, 401 if the session does not open the
    /// target organization, or 404 if the target is missing or not readable.
    pub async fn create_time_entry(
        &self,
        session: &Session,
        request: &CreateTimeEntryRequest,
    ) -> Result<TimeEntry, AppError> {
        request.check_request()?;
        let target = self
            .resolve_time_target(
                session,
                request.workspace_id.as_deref(),
                request.container_id.as_deref(),
                request.block_id.as_deref(),
            )
            .await?;
        let new = target.entry(request.kind, &request.note);
        Ok(target
            .org_app
            .store()
            .create_time_entry(
                &session.user_id,
                &new,
                request.started_at,
                request.ended_at,
                now_millis(),
            )
            .await?)
    }

    /// Edits one of the caller's time entries (`kind`, `startedAt`, `endedAt`, `note`).
    ///
    /// # Errors
    ///
    /// Returns 400 if fields are invalid or `endedAt < startedAt`, or 404 if no such
    /// entry belongs to the caller in an open organization.
    pub async fn patch_time_entry(
        &self,
        session: &Session,
        entry_id: &str,
        patch: &TimeEntryPatch,
    ) -> Result<TimeEntry, AppError> {
        patch.check_request()?;
        let outcome = self
            .store()
            .patch_time_entry(reader(session.into()), entry_id, patch, now_millis())
            .await?;
        patch_outcome(outcome, patch)
    }

    /// Deletes one of the caller's time entries in an open organization.
    ///
    /// # Errors
    ///
    /// Returns 404 if no such entry belongs to the caller in an open organization.
    pub async fn delete_time_entry(
        &self,
        session: &Session,
        entry_id: &str,
    ) -> Result<(), AppError> {
        if self
            .store()
            .delete_time_entry(reader(session.into()), entry_id)
            .await?
        {
            Ok(())
        } else {
            Err(AppError::not_found("time entry"))
        }
    }

    /// Lists one page of `user_id`'s time entries belonging to `workspace_id` through an
    /// already-entered workspace handle, along with the matching aggregate summary.
    ///
    /// # Errors
    ///
    /// Returns 404 if this handle does not reach `workspace_id`, or the store's error if
    /// the query fails.
    pub async fn list_workspace_time_entries(
        &self,
        user_id: &str,
        workspace_id: &str,
        query: &TimeEntryQuery<'_>,
        page: ListPage,
    ) -> Result<TimeEntryList, AppError> {
        if !self.reaches_workspace(workspace_id) {
            return Err(AppError::not_found("target"));
        }
        let filter = TimeEntryFilter {
            from: query.from,
            to: query.to,
            kind: query.kind,
            block_id: query.block_id,
            container_id: query.container_id,
            now: Some(now_millis()),
        };
        Ok(self
            .store()
            .list_workspace_time_entries(user_id, workspace_id, &filter, page.paging())
            .await?)
    }

    /// Creates a completed manual time entry scoped to `workspace_id` through an
    /// already-entered workspace handle (enforcing `org_wall` RLS, workspace reach, and
    /// container kind caps such as `ContainerKinds::SHARED`).
    ///
    /// # Errors
    ///
    /// Returns 400 for invalid timestamps or note, or 404 if the target is missing,
    /// unreadable, a guest workspace-only request, a diary, a wiki, a template, or outside
    /// `workspace_id`.
    pub async fn create_workspace_time_entry(
        &self,
        user_id: &str,
        workspace_id: &str,
        role: WorkspaceRole,
        request: &CreateTimeEntryRequest,
    ) -> Result<TimeEntry, AppError> {
        request.check_request()?;
        if !self.reaches_workspace(workspace_id)
            || request
                .workspace_id
                .as_deref()
                .is_some_and(|ws| ws != workspace_id)
        {
            return Err(AppError::not_found("target"));
        }
        let org_id = self
            .store()
            .tenant()
            .org_id()
            .ok_or_else(|| AppError::internal("workspace handle stands in no organization"))?;
        let ws_app = if self.reach.workspace.is_some() {
            self.clone()
        } else {
            self.in_workspace(workspace_id)
        };
        let target = if let Some(bid) = request.block_id.as_deref() {
            resolve_block_target(
                ws_app,
                self.clone(),
                org_id,
                workspace_id.to_owned(),
                user_id,
                request.container_id.as_deref(),
                bid,
            )
            .await?
        } else if let Some(cid) = request.container_id.as_deref() {
            resolve_container_target(
                ws_app,
                self.clone(),
                org_id,
                workspace_id.to_owned(),
                user_id,
                cid,
            )
            .await?
        } else {
            if role == WorkspaceRole::Guest {
                return Err(AppError::not_found("target"));
            }
            ResolvedTarget {
                org_id,
                workspace_id: Some(workspace_id.to_owned()),
                container_id: None,
                block_id: None,
                target_kind: None,
                target_title: None,
                org_app: self.clone(),
            }
        };
        let new = target.entry(request.kind, &request.note);
        Ok(target
            .org_app
            .store()
            .create_time_entry(
                user_id,
                &new,
                request.started_at,
                request.ended_at,
                now_millis(),
            )
            .await?)
    }

    /// Edits one of `user_id`'s time entries belonging to `workspace_id` through an
    /// already-entered workspace handle.
    ///
    /// # Errors
    ///
    /// Returns 400 if fields are invalid or `endedAt < startedAt`, or 404 if this handle
    /// does not reach `workspace_id` or no such entry belongs to `user_id` in `workspace_id`.
    pub async fn patch_workspace_time_entry(
        &self,
        user_id: &str,
        workspace_id: &str,
        entry_id: &str,
        patch: &TimeEntryPatch,
    ) -> Result<TimeEntry, AppError> {
        patch.check_request()?;
        if !self.reaches_workspace(workspace_id) {
            return Err(AppError::not_found("time entry"));
        }
        let outcome = self
            .store()
            .patch_workspace_time_entry(user_id, workspace_id, entry_id, patch, now_millis())
            .await?;
        patch_outcome(outcome, patch)
    }

    /// Deletes one of `user_id`'s time entries belonging to `workspace_id` through an
    /// already-entered workspace handle.
    ///
    /// # Errors
    ///
    /// Returns 404 if this handle does not reach `workspace_id` or no such entry belongs
    /// to `user_id` in `workspace_id`.
    pub async fn delete_workspace_time_entry(
        &self,
        user_id: &str,
        workspace_id: &str,
        entry_id: &str,
    ) -> Result<(), AppError> {
        if !self.reaches_workspace(workspace_id) {
            return Err(AppError::not_found("time entry"));
        }
        if self
            .store()
            .delete_workspace_time_entry(user_id, workspace_id, entry_id)
            .await?
        {
            Ok(())
        } else {
            Err(AppError::not_found("time entry"))
        }
    }
}

fn patch_outcome(
    outcome: TimeEntryPatchOutcome,
    patch: &TimeEntryPatch,
) -> Result<TimeEntry, AppError> {
    match outcome {
        TimeEntryPatchOutcome::Updated(entry) => Ok(entry),
        TimeEntryPatchOutcome::NotFound => Err(AppError::not_found("time entry")),
        TimeEntryPatchOutcome::EndedBeforeStarted => {
            let field = if patch.ended_at.is_some() {
                "endedAt"
            } else {
                "startedAt"
            };
            Err(
                AppError::bad_request("endedAt must be greater than or equal to startedAt")
                    .with_field(field),
            )
        }
    }
}

fn reader(asker: Asker<'_>) -> TimeReader<'_> {
    TimeReader {
        user_id: asker.user_id,
        making: asker.making,
    }
}
