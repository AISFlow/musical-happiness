//! Scheduled recurring card-template sweep: runs on its own background schedule,
//! materializes due `board_card_templates` across every live organization, and
//! broadcasts each created card behind its organization's tenant wall. Nothing that
//! answers a user request works through this module.
//!
//! A due template makes its card only as its author could make it by hand
//! (`instantiateBoardCardTemplate`): while they may make cards on its board and edit
//! the cards its two-way relation values sync, and with a body that is Markdown naming
//! only files of the board. A run that fails those checks is skipped to the next.

use std::time::Duration;

use fvoci_model::Body;
use fvoci_model::board_template::BoardCardTemplate;
use fvoci_store::{DueCardTemplate, DueRun, SweptCard, TEMPLATE_SWEEP_LIMIT};

use super::App;
use super::board_templates::INSTANTIATE_CARD_TEMPLATE_DENIED;
use super::changes::Changes;
use crate::auth::now_millis;
use crate::error::AppError;
use crate::permissions::ContainerPermission;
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
            .sweep_due_card_templates(now_millis, TEMPLATE_SWEEP_LIMIT, |due| {
                let (app, due) = (self.clone(), due.clone());
                async move { app.admit_due_card_template(&due).await }
            })
            .await?;
        let count = created.len();
        for SweptCard {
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

    /// Whether the due run of a template makes its card: a refusal of the checks of
    /// [`App::check_due_card_template`] skips it, and a failure of the server's leaves it
    /// due.
    async fn admit_due_card_template(&self, due: &DueCardTemplate) -> Result<DueRun, AppError> {
        let within = self.in_organization(&due.org_id)?;
        match within.check_due_card_template(&due.template).await {
            Ok(body) => Ok(DueRun::Make(body)),
            Err(refused) if refused.is_client_error() => Ok(DueRun::Skip(refused.to_string())),
            Err(error) => Err(error),
        }
    }

    /// Checks a due template as `instantiateBoardCardTemplate` checks a request of its
    /// author, and returns its body.
    ///
    /// # Errors
    ///
    /// Returns 403 if its author may no longer make cards on its board (they left it, its
    /// workspace or its organization, or are gone), what
    /// [`App::check_card_relation_permissions`] refuses of its default values, and 400 for
    /// a body that is no Markdown or names a file that is not of the board.
    async fn check_due_card_template(
        &self,
        template: &BoardCardTemplate,
    ) -> Result<Option<Body>, AppError> {
        let author = template.created_by.as_str();
        let board = self
            .container_access(author, &template.board_id)
            .await?
            .filter(|access| access.grant.allows(ContainerPermission::ManageCards))
            .ok_or_else(|| AppError::forbidden(INSTANTIATE_CARD_TEMPLATE_DENIED))?
            .container;
        self.check_card_relation_permissions(author, &board, &template.default_properties, &[])
            .await?;
        let body = self
            .template_body(&board.id, &template.body_markdown)
            .await?;
        self.check_body_files(&board.id, body.as_ref()).await?;
        Ok(body)
    }
}
