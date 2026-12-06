//! The sweep of deadlines for the automations of boards: a job of the server, run on
//! its own schedule, that fires the rules of `dueReached` in every
//! organization and tells of what they changed, through the handle of the organization
//! of each board: its workspace's listeners and webhooks are read behind its wall.
//! Nothing that answers a request works through it.

use std::time::Duration;

use fvoci_store::DueFired;

use super::App;
use super::changes::Changes;
use crate::auth::now_millis;
use crate::error::AppError;
use crate::scheduler::RecurringTask;

/// Interval between scheduled due-automation sweeps (15 minutes).
const DUE_AUTOMATIONS_INTERVAL: Duration = Duration::from_mins(15);

/// How long the sweep of deadlines keeps which deadlines a rule fired on: past the days
/// it reads, a deadline is not read again.
const DUE_FIRED_KEPT_MILLIS: i64 = 30 * 24 * 60 * 60 * 1000;

/// Starts the periodic due-automation sweep task; returns `None` when
/// `notifications_by_hand` is enabled (tests drive sweeps directly).
pub(crate) fn start_upkeep(app: &App) -> Option<RecurringTask> {
    if app.config().notifications_by_hand {
        return None;
    }
    let app = app.clone();
    Some(RecurringTask::spawn_starting_now(
        "dueAutomations",
        DUE_AUTOMATIONS_INTERVAL,
        move || {
            let app = app.clone();
            async move { app.fire_due_automations_upkeep().await }
        },
    ))
}

impl App {
    /// Fires the rules of `dueReached` on the deadlines reached at `now`, in every
    /// organization, and tells of what they changed. Forgets first which deadlines
    /// rules fired on more than 30 days ago. Returns how many cards the rules changed.
    ///
    /// # Errors
    ///
    /// Returns an error if the server lock is not held or the deadlines cannot be read.
    pub async fn fire_due_automations(&self, now: i64) -> Result<usize, AppError> {
        #[expect(
            clippy::disallowed_methods,
            reason = "scheduled automations of deadlines, of every organization"
        )]
        let app = self.housekeeping();
        app.require_server_lock()?;
        app.store()
            .forget_due_automations_fired(now.saturating_sub(DUE_FIRED_KEPT_MILLIS))
            .await?;
        let fired = app.store().fire_due_automations(now).await?;
        let count = fired.len();
        for DueFired {
            org_id,
            workspace_id,
            blocks,
        } in fired
        {
            match self.in_organization(&org_id) {
                Ok(within) => within.tell(Changes::in_workspace(&workspace_id).changed(blocks)),
                Err(error) => tracing::error!(
                    %error,
                    org_id,
                    "the organization of cards the automations of a deadline changed"
                ),
            }
        }
        Ok(count)
    }

    /// [`App::fire_due_automations`] as the upkeep of deadlines runs it, now.
    pub(super) async fn fire_due_automations_upkeep(&self) {
        if self.config().notifications_by_hand || !self.holds_server_lock() {
            return;
        }
        match self.fire_due_automations(now_millis()).await {
            Ok(0) => {}
            Ok(count) => tracing::info!(count, "automations of deadlines changed cards"),
            Err(error) => tracing::error!(%error, "unable to run the automations of deadlines"),
        }
    }
}
