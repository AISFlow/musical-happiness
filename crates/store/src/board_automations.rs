//! The automations of a board (`board_automations`): rules its admins set, which the
//! store runs on the writes of the board's cards in the transaction of each write
//! ([`engine`]), with their log of runs (`board_automation_runs`).
//!
//! A write of a card notes what happened to it on its scope while the scope automates
//! (the server set a gate, [`Store::run_automations`], and the write tells people: a
//! quiet write, a copy, an import and an undo run nothing). The write's operation
//! settles what it noted before it answers, so that it answers with what the rules
//! changed; whatever a write left unsettled is settled before its transaction commits.
//! What a rule writes notes nothing: an automation never fires another, nor itself.
//!
//! A rule runs with the rights of its owner, read when it runs ([`AutomationGate`]); it
//! pauses where they are gone, and where what it names is gone from the board.
//!
//! Limits: [`AUTOMATIONS_PER_BOARD`] rules a board, [`fvoci_model::AUTOMATION_ACTIONS_MAX`]
//! actions a rule, [`fvoci_model::AUTOMATION_ACTIONS_PER_CARD`] actions the rules run on
//! a card in one write, [`fvoci_model::AUTOMATION_RUNS_KEPT`] lines of the log a rule.

use fvoci_model::{
    AUTOMATIONS_PER_BOARD, Automation, AutomationPatch, AutomationRun, AutomationSettings,
    ContainerKind, RefusalReason, Refusals,
};

use crate::Store;
use crate::containers;
use crate::db::{Id, Scope, Time};
use crate::error::StoreError;

mod apply;
mod decide;
mod dry_run;
pub(crate) mod due;
mod due_key;
mod engine;
mod owner;
pub(crate) mod rows;
mod run;

pub use due::DueFired;
pub(crate) use engine::{
    ActingRule, Automating, mark_from_form, note_written, settle_left, settle_written,
};
pub use owner::{AutomationGate, AutomationStanding};
use rows::{RULE_COLUMNS, find_stored_rule, run_of, stored_rule_of};

impl Store {
    /// Lets the writes of every handle of this store run the boards' automations, with
    /// `gate` saying whether the owner of a rule may still run it, and whom of those it
    /// tells read the board. Set once, by the server, as it starts; `false` where it
    /// was set before.
    pub fn run_automations(&self, gate: AutomationGate) -> bool {
        self.inner.automation_gate.set(gate).is_ok()
    }

    /// The rules of a board, the oldest first: the order they run in.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails, and [`StoreError::Corrupt`]
    /// if a rule cannot be read.
    pub async fn board_automations(&self, board_id: &str) -> Result<Vec<Automation>, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope.sql(["SELECT ", RULE_COLUMNS, " FROM board_automations WHERE "]);
            sql.push_bind("container_id = ", Id(board_id))
                .push(" ORDER BY created_at, id");
            scope
                .fetch_all(sql)
                .await?
                .iter()
                .map(|row| stored_rule_of(row).map(|stored| stored.rule))
                .collect()
        })
        .await
    }

    /// A rule of a board, if it has it.
    ///
    /// # Errors
    ///
    /// As [`Store::board_automations`].
    pub async fn board_automation(
        &self,
        board_id: &str,
        automation_id: &str,
    ) -> Result<Option<Automation>, StoreError> {
        self.with_conn(async |scope| {
            Ok(find_stored_rule(scope, board_id, automation_id)
                .await?
                .map(|stored| stored.rule))
        })
        .await
    }

    /// Makes a rule of a board, `id` its identifier and `owner_id` both who made it and
    /// whose rights it runs with.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if there is no such board that is no template,
    /// [`StoreError::Refused`] for settings that do not fit the board or a board that
    /// has [`AUTOMATIONS_PER_BOARD`] rules, and [`StoreError::Database`] for a board of
    /// the space of one account or a diary, which the database refuses.
    pub async fn create_board_automation(
        &self,
        board_id: &str,
        id: &str,
        settings: &AutomationSettings,
        owner_id: &str,
    ) -> Result<Automation, StoreError> {
        self.transaction(async |scope| {
            let board = hold_board(scope, board_id).await?;
            crate::entitlements::require_board_automations(scope).await?;
            settings.check(&board)?;
            let mut sql = scope.sql("SELECT count(*) FROM board_automations WHERE container_id = ");
            sql.bind(Id(board_id));
            let held: i64 = scope.first(sql).await?.unwrap_or_default();
            if usize::try_from(held).unwrap_or(usize::MAX) >= AUTOMATIONS_PER_BOARD {
                let mut refused = Refusals::new();
                refused.refuse_at(
                    "",
                    RefusalReason::TooLong,
                    format!("a board has at most {AUTOMATIONS_PER_BOARD} automations"),
                );
                return Err(refused.into());
            }
            rows::insert_rule(scope, board_id, id, settings, owner_id).await?;
            find_stored_rule(scope, board_id, id)
                .await?
                .map(|stored| stored.rule)
                .ok_or_else(|| StoreError::not_found(format_args!("automation ID={id}")))
        })
        .await
    }

    /// Changes a rule of a board: what `patch` sends replaces what it had. Who changes
    /// it becomes its owner, and it runs again if it was paused; only turning it off
    /// leaves its owner as it was. Settings that are sent, or a rule that is turned on,
    /// are checked against the board as it is now.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the board has no such rule, and
    /// [`StoreError::Refused`] for settings that do not fit the board.
    pub async fn update_board_automation(
        &self,
        board_id: &str,
        automation_id: &str,
        patch: AutomationPatch,
        user_id: &str,
    ) -> Result<Automation, StoreError> {
        self.transaction(async |scope| {
            let board = hold_board(scope, board_id).await?;
            let not_found = || StoreError::not_found(format_args!("automation ID={automation_id}"));
            let stored = find_stored_rule(scope, board_id, automation_id)
                .await?
                .ok_or_else(not_found)?;
            let turns_off = patch
                == AutomationPatch {
                    enabled: Some(false),
                    ..AutomationPatch::default()
                };
            if turns_off {
                rows::disable_rule(scope, automation_id).await?;
            } else {
                let missing_valid_zone = stored.unknown_time_zone && patch.time_zone.is_none();
                let settings = stored.rule.settings.patched(patch);
                if settings.enabled {
                    crate::entitlements::require_board_automations(scope).await?;
                }
                let mut refused = match settings.check(&board) {
                    Ok(()) => Refusals::new(),
                    Err(refused) => refused,
                };
                if missing_valid_zone {
                    refused.refuse_at("/timeZone", RefusalReason::Invalid, "no time zone");
                }
                refused.into_result()?;
                rows::write_rule(scope, automation_id, &settings, user_id).await?;
            }
            find_stored_rule(scope, board_id, automation_id)
                .await?
                .map(|stored| stored.rule)
                .ok_or_else(not_found)
        })
        .await
    }

    /// Deletes a rule of a board, with its log.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the board has no such rule.
    pub async fn delete_board_automation(
        &self,
        board_id: &str,
        automation_id: &str,
    ) -> Result<(), StoreError> {
        self.transaction(async |scope| {
            hold_board(scope, board_id).await?;
            let mut sql = scope.sql("DELETE FROM board_automations WHERE id = ");
            sql.changing_no_access()
                .bind(Id(automation_id))
                .push_bind(" AND container_id = ", Id(board_id));
            if scope.execute(sql).await? == 0 {
                return Err(StoreError::not_found(format_args!(
                    "automation ID={automation_id}"
                )));
            }
            Ok(())
        })
        .await
    }

    /// The newest `limit` runs of a rule of a board, the newest first.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the board has no such rule,
    /// [`StoreError::Database`] if the query fails, and [`StoreError::Corrupt`] if a run
    /// cannot be read.
    pub async fn board_automation_runs(
        &self,
        board_id: &str,
        automation_id: &str,
        limit: i64,
    ) -> Result<Vec<AutomationRun>, StoreError> {
        self.with_conn(async |scope| {
            let mut exists = scope.sql("SELECT 1 FROM board_automations WHERE id = ");
            exists
                .bind(Id(automation_id))
                .push_bind(" AND container_id = ", Id(board_id));
            if scope.fetch_optional(exists).await?.is_none() {
                return Err(StoreError::not_found(format_args!(
                    "automation ID={automation_id}"
                )));
            }
            let mut sql = scope.sql([
                "SELECT ",
                rows::RUN_COLUMNS,
                " FROM board_automation_runs WHERE automation_id = ",
            ]);
            sql.bind(Id(automation_id))
                .push(" ORDER BY created_at DESC, id DESC LIMIT ")
                .bind(limit);
            scope.fetch_all(sql).await?.iter().map(run_of).collect()
        })
        .await
    }

    /// Forgets which deadlines rules fired on longer ago than `before` (milliseconds
    /// since the Unix epoch): the sweep reads deadlines of the last three days alone.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the rows cannot be deleted.
    pub async fn forget_due_automations_fired(&self, before: i64) -> Result<u64, StoreError> {
        self.transaction(async |scope| {
            let mut sql = scope.sql("DELETE FROM board_automation_due_fired WHERE fired_at < ");
            sql.changing_no_access().bind(Time(before));
            scope.execute(sql).await
        })
        .await
    }
}

/// Holds the board `board_id` for a change of its rules, from before anything is read,
/// and reads it: a board that is no template. Any other container is none.
async fn hold_board(
    scope: &mut Scope<'_>,
    board_id: &str,
) -> Result<fvoci_model::Container, StoreError> {
    let not_found = || StoreError::not_found(format_args!("board ID={board_id}"));
    if containers::lock_container_of_kind(scope, board_id).await? != Some(ContainerKind::Board) {
        return Err(not_found());
    }
    let board = containers::find_container(scope, board_id)
        .await?
        .ok_or_else(not_found)?;
    if board.is_template {
        return Err(not_found());
    }
    Ok(board)
}
