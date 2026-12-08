//! Scheduled recurring card-template sweep: runs on its own background schedule,
//! materializes due `board_card_templates` across every live organization, and
//! broadcasts each created card behind its organization's tenant wall. Nothing that
//! answers a user request works through this module.

use std::time::Duration;

use fvoci_store::{MaterializedTemplateCard, TEMPLATE_SWEEP_LIMIT};

use super::changes::Changes;
use super::{App, body_of_markdown};
use crate::auth::now_millis;
use crate::error::AppError;
use crate::scheduler::RecurringTask;

/// Interval between scheduled recurring card-template sweeps (1 minute).
const TEMPLATE_SWEEP_INTERVAL: Duration = Duration::from_mins(1);

/// Starts the periodic recurring card-template sweep task; returns `None` when
/// `notifications_by_hand` is enabled (tests drive sweeps deterministically).
pub(crate) fn start_upkeep(app: &App) -> Option<RecurringTask> {
    if app.config().notifications_by_hand {
        return None;
    }
    let app = app.clone();
    Some(RecurringTask::spawn_starting_now(
        "cardTemplateSweep",
        TEMPLATE_SWEEP_INTERVAL,
        move || {
            let app = app.clone();
            async move { app.sweep_due_card_templates_upkeep().await }
        },
    ))
}

impl App {
    /// Materializes up to [`TEMPLATE_SWEEP_LIMIT`] due recurring card templates across
    /// all organizations where `next_run_at <= now_millis`, broadcasting each materialized
    /// card behind its organization's tenant wall. Returns how many cards were created.
    ///
    /// # Errors
    ///
    /// Returns an error if the server lock is not held or the candidate query fails.
    pub async fn sweep_due_card_templates(&self, now_millis: i64) -> Result<usize, AppError> {
        #[expect(
            clippy::disallowed_methods,
            reason = "scheduled recurring card-template sweep across every organization"
        )]
        let app = self.housekeeping();
        app.require_server_lock()?;
        let created = app
            .store()
            .sweep_due_card_templates(now_millis, TEMPLATE_SWEEP_LIMIT, |markdown| {
                body_of_markdown(None, markdown)
                    .ok()
                    .and_then(fvoci_model::BodyChange::into_body)
            })
            .await?;
        let count = created.len();
        for MaterializedTemplateCard {
            org_id,
            workspace_id,
            card,
            extra_changed,
            ..
        } in created
        {
            match self.in_organization(&org_id) {
                Ok(within) => within.tell(
                    Changes::in_workspace(&workspace_id)
                        .changed([card])
                        .changed(extra_changed),
                ),
                Err(error) => tracing::error!(
                    %error,
                    org_id,
                    "unable to broadcast recurring template card for organization"
                ),
            }
        }
        Ok(count)
    }

    /// Runs [`App::sweep_due_card_templates`] for the background scheduler tick.
    pub(super) async fn sweep_due_card_templates_upkeep(&self) {
        if self.config().notifications_by_hand || !self.holds_server_lock() {
            return;
        }
        match self.sweep_due_card_templates(now_millis()).await {
            Ok(0) => {}
            Ok(count) => tracing::info!(count, "recurring card templates created cards"),
            Err(error) => tracing::error!(%error, "unable to sweep recurring card templates"),
        }
    }
}
