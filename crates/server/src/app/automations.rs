//! The automations of boards: what a board's admins set ([`App::create_board_automation`]
//! and the rest), who may run a rule ([`may_run`], the gate the store asks each time a
//! rule fires), and the sweep of deadlines that fires the rules of `dueReached`
//! ([`App::fire_due_automations`]).
//!
//! The rules run in the store, in the transaction of each write of a card; what they
//! change is answered and told with the write's own changes.

use fvoci_model::{
    Automation, AutomationDryRun, AutomationDryRunRequest, AutomationPatch, AutomationRun,
    AutomationSettings, new_id,
};
use fvoci_store::{DueFired, OwnerStanding};

use super::App;
use super::changes::Changes;
use crate::auth::now_millis;
use crate::error::{AppError, OrMissing};
use crate::permissions::{self, Actor, ContainerFacts, ContainerPermission, ContainerScope};

/// What a rule a request names, that the board does not have, is told as.
const AUTOMATION: &str = "automation";

/// How many runs of a rule its log answers with: all it keeps.
const RUNS_ANSWERED: i64 = fvoci_model::AUTOMATION_RUNS_KEPT;

/// How long the sweep of deadlines keeps which deadlines a rule fired on: past the two
/// days it reads, a deadline is not read again.
const DUE_FIRED_KEPT_MILLIS: i64 = 30 * 24 * 60 * 60 * 1000;

/// Whether the owner of a rule may run it, as they stand where it runs now: one who may
/// manage the automations of the board, which its admins do (who may share it), and
/// its cards. A workspace's admin who is no member of the board manages it without
/// either, and runs no rule.
#[must_use]
pub(super) fn may_run(standing: &OwnerStanding) -> bool {
    let actor = Actor {
        org: standing.org_role,
        workspace: standing.workspace_role,
    };
    let facts = ContainerFacts {
        scope: ContainerScope::of(&standing.board),
        role: standing.board_role,
        team_role: standing.team_role,
    };
    let grant = permissions::grant(actor, facts);
    grant.allows(ContainerPermission::Share) && grant.allows(ContainerPermission::ManageCards)
}

impl App {
    /// The rules of a board, in the order they run.
    ///
    /// # Errors
    ///
    /// Returns the store's error if they cannot be read.
    pub async fn board_automations(&self, board_id: &str) -> Result<Vec<Automation>, AppError> {
        Ok(self.store().board_automations(board_id).await?)
    }

    /// Makes a rule of a board with `settings`, by `user_id`, who owns it.
    ///
    /// # Errors
    ///
    /// Returns not found for a board that is not there, and 400 for settings that do
    /// not fit the board or a board that has as many rules as it may.
    pub async fn create_board_automation(
        &self,
        board_id: &str,
        settings: &AutomationSettings,
        user_id: &str,
    ) -> Result<Automation, AppError> {
        self.store()
            .create_board_automation(board_id, &new_id(), settings, user_id)
            .await
            .or_missing("board")
    }

    /// Changes a rule of a board as `patch` says, by `user_id`, who owns it from then
    /// on unless the change only turns it off.
    ///
    /// # Errors
    ///
    /// As [`App::create_board_automation`], and not found for a rule the board does not
    /// have.
    pub async fn update_board_automation(
        &self,
        board_id: &str,
        automation_id: &str,
        patch: AutomationPatch,
        user_id: &str,
    ) -> Result<Automation, AppError> {
        self.store()
            .update_board_automation(board_id, automation_id, patch, user_id)
            .await
            .or_missing(AUTOMATION)
    }

    /// Deletes a rule of a board, with its log. What it did stays.
    ///
    /// # Errors
    ///
    /// Returns not found for a rule the board does not have.
    pub async fn delete_board_automation(
        &self,
        board_id: &str,
        automation_id: &str,
    ) -> Result<(), AppError> {
        self.store()
            .delete_board_automation(board_id, automation_id)
            .await
            .or_missing(AUTOMATION)
    }

    /// The log of a rule of a board, the newest run first.
    ///
    /// # Errors
    ///
    /// Returns not found for a rule the board does not have.
    pub async fn board_automation_runs(
        &self,
        board_id: &str,
        automation_id: &str,
    ) -> Result<Vec<AutomationRun>, AppError> {
        self.store()
            .board_automation_runs(board_id, automation_id, RUNS_ANSWERED)
            .await
            .or_missing(AUTOMATION)
    }

    /// What the rules of a board would do to one of its cards, writing nothing.
    ///
    /// # Errors
    ///
    /// Returns not found for a card that is not of the board.
    pub async fn dry_run_board_automations(
        &self,
        board_id: &str,
        request: &AutomationDryRunRequest,
    ) -> Result<AutomationDryRun, AppError> {
        self.store()
            .dry_run_board_automations(board_id, request)
            .await
            .or_missing("card")
    }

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
            workspace_id,
            blocks,
        } in fired
        {
            self.tell(Changes::in_workspace(&workspace_id).changed(blocks));
        }
        Ok(count)
    }

    /// [`App::fire_due_automations`] as the upkeep of deadlines runs it, now.
    pub(super) async fn fire_due_automations_upkeep(&self) {
        match self.fire_due_automations(now_millis()).await {
            Ok(0) => {}
            Ok(count) => tracing::info!(count, "automations of deadlines changed cards"),
            Err(error) => tracing::error!(%error, "unable to run the automations of deadlines"),
        }
    }
}
