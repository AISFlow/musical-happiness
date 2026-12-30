//! Settling the cards a sweep chose: each in a transaction of its own under the lock of
//! its board, a rule that is refused on its own, and what is left alone because a write
//! came first.

use fvoci_model::{
    AUTOMATION_ACTIONS_PER_CARD, AutomationRunOutcome, AutomationRunReason, Block, TimeZone, new_id,
};

use super::super::engine;
use super::super::rows::{self, RunLine};
use crate::Store;
use crate::containers;
use crate::db::{Id, LockRank, RowLock, Scope, Time};
use crate::error::StoreError;

use super::{Candidate, Chosen, DUE_REACHED, Due, DueFired, LOG_TARGET, claim, due_rules};

impl Store {
    /// Settles the rules on each card chosen at `now`, and returns what they changed. When
    /// the combined write of a card's rules is refused ([`refused`]), each rule is tried
    /// in its own transaction so healthy or unmatched rules are unaffected and only the
    /// refusing rule takes the deadline with `writeFailed`. A card failed on otherwise is
    /// left for the next sweep; when a full batch hits retryable failures, a per-board
    /// cursor advances past it so later cards are not starved.
    #[cfg(feature = "test-util")]
    pub(crate) async fn settle_chosen(
        &self,
        chosen: Vec<Chosen>,
        now: i64,
    ) -> Result<Vec<DueFired>, StoreError> {
        let mut fired = Vec::new();
        for one in chosen {
            self.settle_board_due(one, now, &mut fired).await;
        }
        Ok(fired)
    }

    pub(super) async fn settle_board_due(&self, one: Chosen, now: i64, fired: &mut Vec<DueFired>) {
        let Chosen {
            org_id,
            board_id,
            candidates,
            at_limit,
            had_cursor,
        } = one;
        let last_cursor = candidates
            .last()
            .map(|candidate| (candidate.due.day.clone(), candidate.card_id.clone()));
        let mut retryable_failure = false;
        let store = match self.for_org(&org_id) {
            Ok(store) => store,
            Err(error) => {
                tracing::warn!(
                    target: LOG_TARGET,
                    %error,
                    org_id = %org_id,
                    board_id = %board_id,
                    "a due sweep could not scope to the board's organization; skipping board"
                );
                return;
            }
        };
        for candidate in candidates {
            match store.settle_due(&board_id, &candidate, now).await {
                Ok(blocks) if !blocks.is_empty() => fired.push(DueFired {
                    org_id: org_id.clone(),
                    workspace_id: candidate.workspace_id.clone(),
                    blocks,
                }),
                Ok(_) => {}
                Err(error) if refused(&error) => {
                    tracing::warn!(
                        target: LOG_TARGET,
                        %error,
                        card_id = %candidate.card_id,
                        "the automations of a deadline were refused; isolating each rule"
                    );
                    match store.settle_due_each(&board_id, &candidate, now).await {
                        Ok((blocks, failed)) => {
                            retryable_failure |= failed;
                            if !blocks.is_empty() {
                                fired.push(DueFired {
                                    org_id: org_id.clone(),
                                    workspace_id: candidate.workspace_id.clone(),
                                    blocks,
                                });
                            }
                        }
                        Err(error) => {
                            retryable_failure = true;
                            tracing::warn!(
                                target: LOG_TARGET,
                                %error,
                                card_id = %candidate.card_id,
                                "a refused deadline could not be isolated per rule"
                            );
                        }
                    }
                }
                Err(error) => {
                    retryable_failure = true;
                    tracing::warn!(
                        target: LOG_TARGET,
                        %error,
                        card_id = %candidate.card_id,
                        "the automations of a deadline failed; the next sweep tries again"
                    );
                }
            }
        }
        let mut cursors = self
            .inner
            .due_automation_cursors
            .lock()
            .expect("due automation cursors lock poisoned");
        if at_limit && (retryable_failure || had_cursor) {
            if let Some(cursor) = last_cursor {
                cursors.insert(board_id, cursor);
            }
        } else {
            cursors.remove(&board_id);
        }
    }

    /// Settles the rules of the board on a card's deadline at `now`, in one transaction.
    async fn settle_due(
        &self,
        board_id: &str,
        candidate: &Candidate,
        now: i64,
    ) -> Result<Vec<Block>, StoreError> {
        self.settle_due_scoped(board_id, candidate, None, now, AUTOMATION_ACTIONS_PER_CARD)
            .await
            .map(|(blocks, _)| blocks)
    }

    /// Settles each `dueReached` rule on `candidate` in its own transaction at `now`:
    /// healthy and unmatched rules commit cleanly, and only a rule whose write is refused
    /// claims the deadline with `writeFailed`. Returns the changed blocks and whether any
    /// rule hit a retryable failure.
    async fn settle_due_each(
        &self,
        board_id: &str,
        candidate: &Candidate,
        now: i64,
    ) -> Result<(Vec<Block>, bool), StoreError> {
        let rules = self
            .with_conn(async |scope| due_rules(scope, board_id).await)
            .await?;
        let mut remaining = AUTOMATION_ACTIONS_PER_CARD;
        let mut collected: Vec<Block> = Vec::new();
        let mut retryable_failure = false;
        for (rule_id, _, updated_at) in rules {
            match self
                .settle_due_scoped(board_id, candidate, Some(rule_id.clone()), now, remaining)
                .await
            {
                Ok((blocks, spent)) => {
                    remaining = remaining.saturating_sub(spent);
                    for block in blocks {
                        match collected.iter_mut().find(|known| known.id == block.id) {
                            Some(known) => *known = block,
                            None => collected.push(block),
                        }
                    }
                }
                Err(error) if refused(&error) => {
                    tracing::warn!(
                        target: LOG_TARGET,
                        %error,
                        card_id = %candidate.card_id,
                        rule_id = %rule_id,
                        "a due automation was refused; its deadline is taken"
                    );
                    if let Err(error) = self
                        .refuse_due_rule(board_id, candidate, &rule_id, updated_at, now)
                        .await
                    {
                        tracing::warn!(
                            target: LOG_TARGET,
                            %error,
                            card_id = %candidate.card_id,
                            rule_id = %rule_id,
                            "a refused deadline could not be taken"
                        );
                    }
                }
                Err(error) => {
                    retryable_failure = true;
                    tracing::warn!(
                        target: LOG_TARGET,
                        %error,
                        card_id = %candidate.card_id,
                        rule_id = %rule_id,
                        "a due automation failed; the next sweep tries again"
                    );
                }
            }
        }
        Ok((collected, retryable_failure))
    }

    /// Settles all due rules (`only_rule: None`) or one rule on a card's deadline at
    /// `now`, in a transaction.
    async fn settle_due_scoped(
        &self,
        board_id: &str,
        candidate: &Candidate,
        only_rule: Option<String>,
        now: i64,
        action_cap: usize,
    ) -> Result<(Vec<Block>, usize), StoreError> {
        self.transaction(async |scope| {
            // Hold the workspace `FOR SHARE` before the board lock (`Workspace < Container`)
            // so concurrent workspace trashing serializes with due settlement.
            if !live_workspace(scope, &candidate.workspace_id).await?
                || !containers::lock_container(scope, board_id).await?
                || still_due(scope, board_id, &candidate.card_id)
                    .await?
                    .as_ref()
                    != Some(&candidate.due)
            {
                return Ok((Vec::new(), 0));
            }
            engine::note_due(
                scope,
                board_id,
                &candidate.card_id,
                candidate.due.clone(),
                only_rule,
            );
            engine::settle_due_at(scope, now, action_cap).await
        })
        .await
    }

    /// Takes the deadline of a card for the single rule `rule_id` whose write was
    /// refused (at its `expected_updated_at` revision so a rule edited concurrently is
    /// not blamed), with a line of `writeFailed` in its log: in a transaction of its own,
    /// under the workspace and board locks as [`Store::settle_due`].
    async fn refuse_due_rule(
        &self,
        board_id: &str,
        candidate: &Candidate,
        rule_id: &str,
        expected_updated_at: i64,
        now: i64,
    ) -> Result<(), StoreError> {
        self.transaction(async |scope| {
            if !live_workspace(scope, &candidate.workspace_id).await?
                || !containers::lock_container(scope, board_id).await?
                || still_due(scope, board_id, &candidate.card_id)
                    .await?
                    .as_ref()
                    != Some(&candidate.due)
            {
                return Ok(());
            }
            let mut sql = scope.sql("SELECT time_zone FROM board_automations WHERE id = ");
            sql.bind(Id(rule_id))
                .push_bind(" AND container_id = ", Id(board_id))
                .push_bind(" AND updated_at = ", Time(expected_updated_at))
                .push(" AND enabled AND paused_reason IS NULL AND ")
                .push(DUE_REACHED);
            let Some(row) = scope.fetch_optional(sql).await? else {
                return Ok(());
            };
            let Ok(zone) = row.text(0)?.parse::<TimeZone>() else {
                return Ok(());
            };
            if claim(
                scope,
                now,
                rule_id,
                &zone,
                &candidate.card_id,
                &candidate.due,
            )
            .await?
            {
                rows::log_runs(
                    scope,
                    &[RunLine {
                        id: new_id(),
                        automation_id: rule_id.to_owned(),
                        card_id: candidate.card_id.clone(),
                        outcome: AutomationRunOutcome::Skipped,
                        reason: Some(AutomationRunReason::WriteFailed),
                        effects: Vec::new(),
                    }],
                )
                .await?;
            }
            Ok(())
        })
        .await
    }
}

/// Whether what the rules wrote on a card was refused, so that every sweep would fail
/// on it again: by a check of the store, or of the database (a value it cannot take, a
/// constraint, a trigger's exception: the classes 22, 23 and P0 of SQLSTATE), not by a
/// conflict with another transaction (a key taken at the same time, a deadlock) or a
/// connection lost, which the next sweep may not meet.
fn refused(error: &StoreError) -> bool {
    match error {
        StoreError::Database(sqlx::Error::Database(error)) => error.code().is_some_and(|code| {
            code != "23505"
                && ["22", "23", "P0"]
                    .iter()
                    .any(|class| code.starts_with(class))
        }),
        StoreError::InvalidBlock { .. }
        | StoreError::Block(_)
        | StoreError::InvalidBody { .. }
        | StoreError::Refused(_)
        | StoreError::TimeOutOfRange(_)
        | StoreError::InvalidId(_) => true,
        _ => false,
    }
}

/// Holds the workspace row under `FOR SHARE` (before any board lock, per
/// `LockRank::Workspace < LockRank::Container`) and returns whether both the workspace
/// and its organization are live (`deleted_at IS NULL`).
async fn live_workspace(scope: &mut Scope<'_>, workspace_id: &str) -> Result<bool, StoreError> {
    let mut sql = scope.sql(
        "SELECT 1 FROM workspaces AS w JOIN organizations AS o ON o.id = w.org_id \
         WHERE w.id = ",
    );
    sql.bind(Id(workspace_id))
        .push(" AND w.deleted_at IS NULL AND o.deleted_at IS NULL");
    let lock = scope.row_lock(LockRank::Workspace, workspace_id, RowLock::Share.of("w"));
    sql.push_lock(lock);
    Ok(scope.fetch_optional(sql).await?.is_some())
}

/// The deadline of the card `card_id` of the board `board_id` as it is stored now:
/// `None` for a card that is done, has no deadline, or is not there.
pub(in crate::board_automations) async fn still_due(
    scope: &mut Scope<'_>,
    board_id: &str,
    card_id: &str,
) -> Result<Option<Due>, StoreError> {
    let mut sql = scope.sql(
        "SELECT due_date, (extract(epoch FROM due_at) * 1000)::bigint FROM blocks WHERE id = ",
    );
    sql.bind(Id(card_id))
        .push_bind(" AND container_id = ", Id(board_id))
        .push(" AND due_date IS NOT NULL AND is_done = false");
    match scope.fetch_optional(sql).await? {
        Some(row) => Ok(Some(Due {
            day: row.text(0)?,
            at: row.opt_int(1)?,
        })),
        None => Ok(None),
    }
}
