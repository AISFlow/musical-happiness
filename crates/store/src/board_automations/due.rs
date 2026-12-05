//! The sweep of deadlines for the rules of `dueReached`: the server runs it with its
//! reminders of deadlines, every quarter of an hour.
//!
//! It reads the boards that have such a rule that runs (by a partial index of the
//! rules), and on each at most 500 cards whose deadline is of the last three days, is
//! reached in the zone of one of the rules, and is not done (by the board's index of
//! deadlines), leaving out those every such rule took already. Each card is settled in
//! a transaction of its own, under the lock of its board that every write of its cards
//! takes: a card postponed, cleared or done since it was chosen is left alone, as that
//! write left it. A rule takes a deadline once it is reached in the rule's
//! zone, once (`board_automation_due_fired`), whether the card is then as its
//! conditions ask or not, so that a card is not asked of again.

use std::str::FromStr as _;

use fvoci_model::{Automation, Block, TimeZone, day_at, utc_date};

use super::engine;
use crate::Store;
use crate::containers;
use crate::db::{Id, Scope, Time};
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

    /// Settles the rules on each card chosen, and returns what they changed. A card the
    /// rules fail on is logged and left for the next sweep.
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
                    Err(error) => tracing::warn!(
                        %error,
                        card_id = %candidate.card_id,
                        "the automations of a deadline failed"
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

/// The latest day it is at `now` in the zones of the rules of `dueReached` that run on
/// the board `board_id`: no deadline of a later day is reached for any of them.
async fn latest_day(
    scope: &mut Scope<'_>,
    board_id: &str,
    now: i64,
) -> Result<Option<String>, StoreError> {
    let mut sql = scope.sql("SELECT DISTINCT time_zone FROM board_automations WHERE ");
    sql.push_bind("container_id = ", Id(board_id))
        .push(" AND enabled AND paused_reason IS NULL AND ")
        .push(DUE_REACHED);
    let zones: Vec<String> = scope.all(sql).await?;
    Ok(zones
        .iter()
        .filter_map(|zone| day_at(now, &TimeZone::from_str(zone).unwrap_or_default()))
        .max())
}

/// The cards of the board `board_id` whose deadline the sweep at `now` asks the rules
/// of: not done, of the last three days, reached in the zone of one of its rules (its
/// time came, or its day began), and not taken yet by every rule of `dueReached` that
/// runs on the board; at most [`CARDS_PER_SWEEP`].
async fn candidates(
    scope: &mut Scope<'_>,
    board_id: &str,
    now: i64,
) -> Result<Vec<Candidate>, StoreError> {
    let (Some(from), Some(today)) = (utc_date(now.saturating_sub(3 * DAY_MILLIS)), utc_date(now))
    else {
        return Ok(Vec::new());
    };
    let latest = latest_day(scope, board_id, now).await?.unwrap_or_default();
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
        .push(
            ")) AND EXISTS (SELECT 1 FROM board_automations AS a \
             WHERE a.container_id = b.container_id AND a.enabled \
             AND a.paused_reason IS NULL AND a.",
        )
        .push(DUE_REACHED)
        .push(
            " AND NOT EXISTS (SELECT 1 FROM board_automation_due_fired AS f \
             WHERE f.automation_id = a.id AND f.card_id = b.id AND f.due_key = \
             COALESCE(((extract(epoch FROM b.due_at) * 1000)::bigint)::text, b.due_date))) \
             ORDER BY b.due_date, b.id",
        )
        .push_bind(" LIMIT ", CARDS_PER_SWEEP);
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

/// Whether the rule takes the deadline `due` of the card: it was reached in the
/// rule's zone, and the rule had not fired on it.
pub(super) async fn claim(
    scope: &mut Scope<'_>,
    now: i64,
    automation: &Automation,
    card_id: &str,
    due: &Due,
) -> Result<bool, StoreError> {
    let zone = TimeZone::from_str(&automation.settings.time_zone).unwrap_or_default();
    if !due.reached(&zone, now) {
        return Ok(false);
    }
    let mut sql = scope.sql(
        "INSERT INTO board_automation_due_fired (automation_id, card_id, due_key, fired_at) \
         VALUES (",
    );
    sql.changing_no_access()
        .bind(Id(&automation.id))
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
