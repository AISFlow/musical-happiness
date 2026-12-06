//! The sweep of deadlines for the rules of `dueReached`: the server runs it with its
//! reminders of deadlines, every quarter of an hour.
//!
//! It reads the boards that have such a rule that runs (by a partial index of the
//! rules), and on each at most 500 cards whose deadline is of the last three days and
//! not done (by the board's index of deadlines), and which one of the rules has reached
//! (in its zone, for a deadline of a day) and not taken yet: what no rule can take now
//! does not take the room of what one can. Each card is settled in
//! a transaction of its own, under the lock of its board that every write of its cards
//! takes: a card postponed, cleared or done since it was chosen is left alone, as that
//! write left it. A rule takes a deadline once it is reached in the rule's
//! zone, once (`board_automation_due_fired`), whether the card is then as its
//! conditions ask or not, so that a card is not asked of again.

use std::collections::HashSet;

use fvoci_model::{
    AUTOMATION_ACTIONS_PER_CARD, AutomationRunOutcome, AutomationRunReason, Block, TimeZone,
    day_at, new_id, utc_date,
};

use super::engine;
use super::rows::{self, RunLine};
use crate::Store;
use crate::containers;
use crate::db::{Id, LockRank, Param, RowLock, Scope, Sql, Time};
use crate::error::StoreError;

/// A day, in milliseconds.
const DAY_MILLIS: i64 = 24 * 60 * 60 * 1000;

/// What the rules a sweep of deadlines ran changed of one card: who to tell, and the
/// blocks as they are stored.
#[derive(Debug, Clone, PartialEq)]
pub struct DueFired {
    /// The organization of the card's board, whose handle tells of the change.
    pub org_id: String,
    /// The workspace of the card's board.
    pub workspace_id: String,
    /// The card, and the comments the rules made on it.
    pub blocks: Vec<Block>,
}

/// The cards of a board the sweep asks the rules of, as they were chosen.
pub(crate) struct Chosen {
    org_id: String,
    board_id: String,
    candidates: Vec<Candidate>,
    at_limit: bool,
    had_cursor: bool,
}

/// A card the sweep asks the rules of.
struct Candidate {
    card_id: String,
    workspace_id: String,
    due: Due,
}

impl Store {
    /// Runs the rules of `dueReached` on the deadlines reached at `now` (milliseconds
    /// since the Unix epoch), board by board, and returns what they changed. A board or
    /// card whose sweep fails is logged and skipped so one failure never stops other
    /// boards or organizations.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the list of boards with due rules cannot be
    /// read.
    pub async fn fire_due_automations(&self, now: i64) -> Result<Vec<DueFired>, StoreError> {
        let boards = self.boards_with_due_automations().await?;
        self.prune_due_cursors(&boards);
        let mut fired = Vec::new();
        for (org_id, board_id) in boards {
            match self
                .choose_board_due(org_id.clone(), board_id.clone(), now)
                .await
            {
                Ok(chosen) => self.settle_board_due(chosen, now, &mut fired).await,
                Err(error) => {
                    tracing::warn!(
                        %error,
                        org_id = %org_id,
                        board_id = %board_id,
                        "the candidates of a due sweep could not be read; skipping board"
                    );
                }
            }
        }
        Ok(fired)
    }

    /// The cards of every board with a rule of `dueReached` that runs whose deadline
    /// the sweep at `now` asks the rules of. A board whose candidate query fails is
    /// logged and skipped.
    #[cfg(feature = "test-util")]
    pub(crate) async fn choose_due(&self, now: i64) -> Result<Vec<Chosen>, StoreError> {
        let boards = self.boards_with_due_automations().await?;
        self.prune_due_cursors(&boards);
        let mut chosen = Vec::new();
        for (org_id, board_id) in boards {
            match self
                .choose_board_due(org_id.clone(), board_id.clone(), now)
                .await
            {
                Ok(one) => chosen.push(one),
                Err(error) => {
                    tracing::warn!(
                        %error,
                        org_id = %org_id,
                        board_id = %board_id,
                        "the candidates of a due sweep could not be read; skipping board"
                    );
                }
            }
        }
        Ok(chosen)
    }

    fn prune_due_cursors(&self, boards: &[(String, String)]) {
        let active: HashSet<&str> = boards
            .iter()
            .map(|(_, board_id)| board_id.as_str())
            .collect();
        self.inner
            .due_automation_cursors
            .lock()
            .expect("due automation cursors lock poisoned")
            .retain(|board_id, _| active.contains(board_id.as_str()));
    }

    async fn choose_board_due(
        &self,
        org_id: String,
        board_id: String,
        now: i64,
    ) -> Result<Chosen, StoreError> {
        let after = self
            .inner
            .due_automation_cursors
            .lock()
            .expect("due automation cursors lock poisoned")
            .get(&board_id)
            .cloned();
        let mut had_cursor = after.is_some();
        let store = self.for_org(&org_id)?;
        let mut cards = store
            .with_conn(async |scope| candidates(scope, &board_id, now, after.as_ref()).await)
            .await?;
        if cards.is_empty() && had_cursor {
            self.inner
                .due_automation_cursors
                .lock()
                .expect("due automation cursors lock poisoned")
                .remove(&board_id);
            had_cursor = false;
            cards = store
                .with_conn(async |scope| candidates(scope, &board_id, now, None).await)
                .await?;
        }
        let at_limit = usize::try_from(CARDS_PER_SWEEP).is_ok_and(|limit| cards.len() >= limit);
        Ok(Chosen {
            org_id,
            board_id,
            candidates: cards,
            at_limit,
            had_cursor,
        })
    }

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

    async fn settle_board_due(&self, one: Chosen, now: i64, fired: &mut Vec<DueFired>) {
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
async fn still_due(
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

/// The most cards of a board one sweep asks the rules of, the earliest deadlines first;
/// the others wait for the next sweep.
const CARDS_PER_SWEEP: i64 = 500;

/// The test of a rule of `dueReached` in SQL: the word is the trigger's as serde writes
/// it, and the partial index `board_automations_due_idx` says the test word for word
/// (the planner uses the index only for a query that says what its predicate says).
pub(crate) const DUE_REACHED: &str = "trigger ->> 'type' = 'dueReached'";

/// A rule of `dueReached` that runs on a board, and the day it is at the sweep's time
/// in its zone (`None` where none can be named: it takes deadlines of a time only).
struct DueRule {
    id: String,
    today: Option<String>,
}

/// The rules of `dueReached` that run on the board `board_id`, each with its zone
/// (`None` for a zone the time zone database no longer knows, whose rule the settling
/// of the card pauses) and its `updated_at` timestamp.
async fn due_rules(
    scope: &mut Scope<'_>,
    board_id: &str,
) -> Result<Vec<(String, Option<TimeZone>, i64)>, StoreError> {
    let mut sql = scope.sql("SELECT id, time_zone, updated_at FROM board_automations WHERE ");
    sql.push_bind("container_id = ", Id(board_id))
        .push(" AND enabled AND paused_reason IS NULL AND ")
        .push(DUE_REACHED)
        .push(" ORDER BY created_at, id");
    scope
        .fetch_all(sql)
        .await?
        .iter()
        .map(|row| Ok((row.id(0)?, row.text(1)?.parse().ok(), row.time(2)?)))
        .collect()
}

/// The cards of the board `board_id` whose deadline the sweep at `now` asks the rules
/// of: not done, of the last three days, and reached and not taken yet for one of the
/// rules of `dueReached` that run on the board (as [`claim`] says); at most
/// [`CARDS_PER_SWEEP`], starting after `after` when resuming past a batch that hit
/// retryable failures.
async fn candidates(
    scope: &mut Scope<'_>,
    board_id: &str,
    now: i64,
    after: Option<&(String, String)>,
) -> Result<Vec<Candidate>, StoreError> {
    let Some(sql) = candidates_sql(scope, board_id, now, after).await? else {
        return Ok(Vec::new());
    };
    scope
        .fetch_all(sql)
        .await?
        .iter()
        .map(|row| {
            Ok(Candidate {
                card_id: row.id(0)?,
                due: Due {
                    day: row.text(1)?,
                    at: row.opt_int(2)?,
                },
                workspace_id: row.id(3)?,
            })
        })
        .collect()
}

/// The query of [`candidates`]; `None` where the board has no such rule, or no day can
/// be named at `now`.
///
/// The board's index of deadlines (`blocks_due_date_idx`) bounds the cards by the days
/// of the last three to the latest any rule has reached; for each, a rule that has
/// reached it (its time came, or its day began in the rule's zone) and has not taken it
/// is looked up by the index of what the rules took
/// (`board_automation_due_fired_automation_card_idx`), a card at a time. `OFFSET 0`
/// keeps it so: without it PostgreSQL may hash what the rules took instead, read from
/// the whole table, every organization's rows, which the wall filters only once read.
pub(crate) async fn candidates_sql(
    scope: &mut Scope<'_>,
    board_id: &str,
    now: i64,
    after: Option<&(String, String)>,
) -> Result<Option<Sql>, StoreError> {
    let (Some(from), Some(today)) = (utc_date(now.saturating_sub(3 * DAY_MILLIS)), utc_date(now))
    else {
        return Ok(None);
    };
    // The day of each rule is named here, as `claim` names it, not in SQL: the zones are
    // the server's (`jiff`'s tables), which PostgreSQL's own (`AT TIME ZONE`) may lack or
    // tell apart.
    let rules: Vec<DueRule> = due_rules(scope, board_id)
        .await?
        .into_iter()
        .map(|(id, zone, _)| DueRule {
            // A rule whose zone is unknown is asked as of UTC: its cards are chosen, and
            // settling them pauses it.
            today: day_at(now, &zone.unwrap_or_default()),
            id,
        })
        .collect();
    if rules.is_empty() {
        return Ok(None);
    }
    let latest = rules
        .iter()
        .filter_map(|rule| rule.today.clone())
        .max()
        .unwrap_or_default();
    let to = latest.clone().max(today);
    let mut sql = scope.sql(
        "SELECT b.id, b.due_date, (extract(epoch FROM b.due_at) * 1000)::bigint, \
         c.workspace_id FROM blocks AS b JOIN containers AS c ON c.id = b.container_id \
         WHERE b.container_id = ",
    );
    sql.bind(Id(board_id))
        .push_bind(
            " AND b.due_date IS NOT NULL AND b.is_done = false AND b.due_date >= ",
            from,
        )
        .push_bind(" AND b.due_date <= ", to)
        .push_bind(" AND (b.due_at <= ", Time(now))
        .push_bind(" OR (b.due_at IS NULL AND b.due_date <= ", latest)
        .push("))");
    if let Some((after_day, after_id)) = after {
        sql.push_bind(" AND (b.due_date, b.id) > (", after_day.as_str())
            .push_bind(", ", Id(after_id))
            .push(")");
    }
    sql.push(" AND EXISTS (SELECT 1 FROM (VALUES ");
    for (n, rule) in rules.iter().enumerate() {
        sql.push(if n == 0 { "(" } else { ", (" })
            .bind(Id(&rule.id))
            .push("::uuid, ")
            .bind(Param::OptText(rule.today.clone()))
            .push("::text)");
    }
    sql.push(
        ") AS r (id, today) WHERE (b.due_at IS NOT NULL OR b.due_date <= r.today) \
         AND NOT EXISTS (SELECT 1 FROM board_automation_due_fired AS f \
         WHERE f.automation_id = r.id AND f.card_id = b.id AND f.due_key = \
         COALESCE(((extract(epoch FROM b.due_at) * 1000)::bigint)::text, b.due_date) \
         OFFSET 0)) ORDER BY b.due_date, b.id",
    )
    .push_bind(" LIMIT ", CARDS_PER_SWEEP);
    Ok(Some(sql))
}

/// A deadline of a card: its day, and its time where it has one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Due {
    pub(super) day: String,
    pub(super) at: Option<i64>,
}

impl Due {
    /// Whether the deadline was reached at `now`: its time came, or for a deadline of a
    /// day, its day began in `zone`.
    pub(super) fn reached(&self, zone: &TimeZone, now: i64) -> bool {
        match self.at {
            Some(at) => at <= now,
            None => day_at(now, zone).is_some_and(|today| self.day <= today),
        }
    }

    /// What tells the deadline apart from another of the same card.
    pub(super) fn key(&self) -> String {
        self.at
            .map_or_else(|| self.day.clone(), |at| at.to_string())
    }
}

/// Whether the rule `rule_id`, of the zone `zone`, takes the deadline `due` of the
/// card: it was reached in the zone, and the rule had not fired on it.
pub(super) async fn claim(
    scope: &mut Scope<'_>,
    now: i64,
    rule_id: &str,
    zone: &TimeZone,
    card_id: &str,
    due: &Due,
) -> Result<bool, StoreError> {
    if !due.reached(zone, now) {
        return Ok(false);
    }
    let mut sql = scope.sql(
        "INSERT INTO board_automation_due_fired (automation_id, card_id, due_key, fired_at) \
         VALUES (",
    );
    sql.changing_no_access()
        .bind(Id(rule_id))
        .push_bind(", ", Id(card_id))
        .push_bind(", ", due.key())
        .push_bind(", ", Time(now))
        .push(") ON CONFLICT DO NOTHING");
    Ok(scope.execute(sql).await? == 1)
}

#[cfg(test)]
mod tests {
    use fvoci_model::AutomationTrigger;

    use super::DUE_REACHED;

    #[test]
    fn the_test_of_due_reached_is_the_word_serde_writes_and_the_index_says() {
        let trigger = serde_json::to_value(AutomationTrigger::DueReached).expect("a trigger");
        let word = trigger["type"].as_str().expect("a type");
        assert_eq!(DUE_REACHED, format!("trigger ->> 'type' = '{word}'"));
        let baseline = include_str!("../../schema/postgres/0001_baseline.sql");
        let index = format!("WHERE enabled AND paused_reason IS NULL AND {DUE_REACHED};");
        assert!(baseline.contains(&index), "the index says {index}");
    }
}
