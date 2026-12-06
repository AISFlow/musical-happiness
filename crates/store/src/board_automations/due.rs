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

use fvoci_model::{
    AutomationRunOutcome, AutomationRunReason, Block, TimeZone, day_at, new_id, utc_date,
};

use super::engine;
use super::rows::{self, RunLine};
use crate::Store;
use crate::containers;
use crate::db::{Id, Param, Scope, Sql, Time};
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
}

/// A card the sweep asks the rules of.
struct Candidate {
    card_id: String,
    workspace_id: String,
    due: Due,
}

impl Store {
    /// Runs the rules of `dueReached` on the deadlines reached at `now` (milliseconds
    /// since the Unix epoch), and returns what they changed. A card the rules fail on is
    /// logged and left for the next sweep.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the boards or their cards cannot be read.
    pub async fn fire_due_automations(&self, now: i64) -> Result<Vec<DueFired>, StoreError> {
        let chosen = self.choose_due(now).await?;
        self.settle_chosen(chosen).await
    }

    /// The cards of every board with a rule of `dueReached` that runs whose deadline
    /// the sweep at `now` asks the rules of.
    pub(crate) async fn choose_due(&self, now: i64) -> Result<Vec<Chosen>, StoreError> {
        let mut chosen = Vec::new();
        for (org_id, board_id) in self.boards_with_due_automations().await? {
            let store = self.for_org(&org_id)?;
            let candidates = store
                .with_conn(async |scope| candidates(scope, &board_id, now).await)
                .await?;
            chosen.push(Chosen {
                org_id,
                board_id,
                candidates,
            });
        }
        Ok(chosen)
    }

    /// Settles the rules on each card chosen, and returns what they changed. A card whose
    /// rules were refused what they wrote is taken for them, with a line of `writeFailed`
    /// in their logs ([`refused`]); a card they failed on otherwise is left for the next
    /// sweep.
    pub(crate) async fn settle_chosen(
        &self,
        chosen: Vec<Chosen>,
    ) -> Result<Vec<DueFired>, StoreError> {
        let mut fired = Vec::new();
        for Chosen {
            org_id,
            board_id,
            candidates,
        } in chosen
        {
            let store = self.for_org(&org_id)?;
            for candidate in candidates {
                match store.settle_due(&board_id, &candidate).await {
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
                            "the automations of a deadline were refused; it is taken"
                        );
                        if let Err(error) = store.refuse_due(&board_id, &candidate).await {
                            tracing::warn!(
                                %error,
                                card_id = %candidate.card_id,
                                "a refused deadline could not be taken"
                            );
                        }
                    }
                    Err(error) => tracing::warn!(
                        %error,
                        card_id = %candidate.card_id,
                        "the automations of a deadline failed; the next sweep tries again"
                    ),
                }
            }
        }
        Ok(fired)
    }

    /// Settles the rules of the board on a card's deadline, in a transaction.
    async fn settle_due(
        &self,
        board_id: &str,
        candidate: &Candidate,
    ) -> Result<Vec<Block>, StoreError> {
        self.transaction(async |scope| {
            // Held as every write of the board's cards holds it, from before the card is
            // read again: what was written since it was chosen is what is read.
            if !containers::lock_container(scope, board_id).await?
                || still_due(scope, board_id, &candidate.card_id)
                    .await?
                    .as_ref()
                    != Some(&candidate.due)
            {
                return Ok(Vec::new());
            }
            engine::note_due(scope, board_id, &candidate.card_id, candidate.due.clone());
            engine::settle_written(scope, &mut []).await
        })
        .await
    }

    /// Takes the deadline of a card whose rules were refused what they wrote for each
    /// rule of `dueReached` of the board that reached it, with a line of `writeFailed`
    /// in its log: in a transaction of its own, under the board's lock as
    /// [`Store::settle_due`].
    async fn refuse_due(&self, board_id: &str, candidate: &Candidate) -> Result<(), StoreError> {
        self.transaction(async |scope| {
            if !containers::lock_container(scope, board_id).await?
                || still_due(scope, board_id, &candidate.card_id)
                    .await?
                    .as_ref()
                    != Some(&candidate.due)
            {
                return Ok(());
            }
            let now = scope.now_millis();
            let mut lines = Vec::new();
            for (rule_id, zone) in due_rules(scope, board_id).await? {
                let Some(zone) = zone else { continue };
                if claim(
                    scope,
                    now,
                    &rule_id,
                    &zone,
                    &candidate.card_id,
                    &candidate.due,
                )
                .await?
                {
                    lines.push(RunLine {
                        id: new_id(),
                        automation_id: rule_id,
                        card_id: candidate.card_id.clone(),
                        outcome: AutomationRunOutcome::Skipped,
                        reason: Some(AutomationRunReason::WriteFailed),
                        effects: Vec::new(),
                    });
                }
            }
            rows::log_runs(scope, &lines).await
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

/// The rules of `dueReached` that run on the board `board_id`, each with its zone:
/// `None` for a zone the time zone database no longer knows, whose rule the settling
/// of the card pauses (its row cannot be read).
async fn due_rules(
    scope: &mut Scope<'_>,
    board_id: &str,
) -> Result<Vec<(String, Option<TimeZone>)>, StoreError> {
    let mut sql = scope.sql("SELECT id, time_zone FROM board_automations WHERE ");
    sql.push_bind("container_id = ", Id(board_id))
        .push(" AND enabled AND paused_reason IS NULL AND ")
        .push(DUE_REACHED)
        .push(" ORDER BY id");
    scope
        .fetch_all(sql)
        .await?
        .iter()
        .map(|row| Ok((row.id(0)?, row.text(1)?.parse().ok())))
        .collect()
}

/// The cards of the board `board_id` whose deadline the sweep at `now` asks the rules
/// of: not done, of the last three days, and reached and not taken yet for one of the
/// rules of `dueReached` that run on the board (as [`claim`] says); at most
/// [`CARDS_PER_SWEEP`], so that a sweep takes only what a rule can take now.
async fn candidates(
    scope: &mut Scope<'_>,
    board_id: &str,
    now: i64,
) -> Result<Vec<Candidate>, StoreError> {
    let Some(sql) = candidates_sql(scope, board_id, now).await? else {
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
        .map(|(id, zone)| DueRule {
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
        .push(")) AND EXISTS (SELECT 1 FROM (VALUES ");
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
