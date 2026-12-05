//! The sweep of deadlines for the rules of `dueReached`: the server runs it with its
//! reminders of deadlines, every quarter of an hour.
//!
//! It reads the boards that have such a rule that runs (by a partial index of the
//! rules), and on each the cards whose deadline is of the last two days, or of
//! tomorrow in UTC, which is today east of it, and is not done (by the board's index of
//! deadlines), leaving out those every such rule fired on already. Each card is settled
//! in a transaction of its own: a rule takes a deadline once it is reached in the
//! rule's zone, and once (`board_automation_due_fired`).

use std::str::FromStr as _;

use fvoci_model::{Automation, Block, TimeZone, day_at, utc_date};

use super::engine;
use crate::Store;
use crate::db::{Id, Scope, Time};
use crate::error::StoreError;

/// A day, in milliseconds.
const DAY_MILLIS: i64 = 24 * 60 * 60 * 1000;

/// What the rules a sweep of deadlines ran changed of one card: who to tell, and the
/// blocks as they are stored.
#[derive(Debug, Clone, PartialEq)]
pub struct DueFired {
    /// The workspace of the card's board.
    pub workspace_id: String,
    /// The card, and the comments the rules made on it.
    pub blocks: Vec<Block>,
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
        let boards = self.boards_with_due_automations().await?;
        let mut fired = Vec::new();
        for (org_id, board_id) in boards {
            let store = self.for_org(&org_id)?;
            let candidates = store
                .with_conn(async |scope| candidates(scope, &board_id, now).await)
                .await?;
            for candidate in candidates {
                match store.settle_due(&board_id, &candidate).await {
                    Ok(blocks) if !blocks.is_empty() => fired.push(DueFired {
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
            engine::note_due(scope, board_id, &candidate.card_id, candidate.due.clone());
            engine::settle_written(scope, &mut []).await
        })
        .await
    }
}

/// The cards of the board `board_id` whose deadline the sweep at `now` asks the rules
/// of: of the last two days or of tomorrow in UTC, not done, and not taken yet by every
/// rule of `dueReached` that runs on the board.
async fn candidates(
    scope: &mut Scope<'_>,
    board_id: &str,
    now: i64,
) -> Result<Vec<Candidate>, StoreError> {
    let (Some(from), Some(to)) = (
        utc_date(now.saturating_sub(3 * DAY_MILLIS)),
        utc_date(now.saturating_add(DAY_MILLIS)),
    ) else {
        return Ok(Vec::new());
    };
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
        .push(
            " AND EXISTS (SELECT 1 FROM board_automations AS a \
             WHERE a.container_id = b.container_id AND a.enabled \
             AND a.paused_reason IS NULL AND a.trigger ->> 'type' = 'dueReached' \
             AND NOT EXISTS (SELECT 1 FROM board_automation_due_fired AS f \
             WHERE f.automation_id = a.id AND f.card_id = b.id AND f.due_key = \
             COALESCE(((extract(epoch FROM b.due_at) * 1000)::bigint)::text, b.due_date))) \
             ORDER BY b.due_date, b.id",
        );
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
