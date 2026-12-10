//! Bounded background sweep materializing due recurring `board_card_templates`.
//!
//! The server decides of each due template whether it may run ([`DueRun`]): whether its
//! author could still make its card by hand, and what its body is. A run that is not let
//! through, or whose card cannot be made, is skipped to the template's next run, so that
//! it is not the first due row of every sweep after it, ahead of the templates that can
//! run. A run that failed for a reason that passes (the database did not answer in its
//! time, a deadlock or a conflict rolled it back, or boards were paired while the run
//! waited for them) stays due for the next sweep, and so do the later runs of its board.

use std::collections::{BTreeSet, HashSet};
use std::fmt::Display;
use std::future::Future;

use fvoci_model::board_template::{BoardCardTemplate, render_title_pattern};
use fvoci_model::{Block, Body, Container, ContainerKind, clear_values_of_another_kind};

use super::row::{TEMPLATE_COLUMNS, build_card_block, template_from_row};
use crate::Store;
use crate::blocks::{self, Written};
use crate::body_versions::BodyWrite;
use crate::card_room;
use crate::card_values;
use crate::containers;
use crate::db::{Id, OptTime, Param, RowLock, Scope, Time};
use crate::error::StoreError;
use crate::file_refs::NewBodyFiles;
use crate::notification_noting::Telling;
use crate::relation_sync::{self, MAX_LOCK_ATTEMPTS, SyncAttempt};

/// The most characters of why a run was skipped that its template keeps.
const SKIP_REASON_CHARS: usize = 300;

/// Maximum due recurring templates processed in a single sweep tick. The server sweeps
/// once a minute, so it makes at most 50 cards a minute, 72,000 a day, across every
/// organization, and one organization takes at most half of a tick: 25 a minute,
/// 36,000 a day. A tick takes the due runs round-robin by organization, each one's
/// oldest first: with `n` organizations due, the `k`-th run of one is made within
/// `ceil(k * n / 50)` ticks, whatever another has due.
pub const TEMPLATE_SWEEP_LIMIT: usize = 50;

/// One card a template made in [`Store::sweep_due_card_templates`], with its tenant context
/// so the server can broadcast it via WebSocket behind the organization's wall.
#[derive(Debug, Clone, PartialEq)]
pub struct SweptCard {
    /// Organization owning the board.
    pub org_id: String,
    /// Workspace owning the board.
    pub workspace_id: String,
    /// Board on which the card was created.
    pub board_id: String,
    /// Source card template identifier.
    pub template_id: String,
    /// Newly created card block.
    pub card: Block,
    /// Additional blocks updated by automations, renumbering, or reciprocal relations.
    pub extra_changed: Vec<Block>,
}

/// A recurring card template whose run is due, as the sweep read it before it asks
/// whether the run may make its card ([`DueRun`]).
#[derive(Debug, Clone, PartialEq)]
pub struct DueCardTemplate {
    /// The organization of the template's board.
    pub org_id: String,
    /// The template.
    pub template: BoardCardTemplate,
}

/// Whether the due run of a template makes its card.
#[derive(Debug, Clone, PartialEq)]
pub enum DueRun {
    /// It does, with this body (none for a template without one).
    Make(Option<Body>),
    /// It does not, for the reason given: the run is skipped to the next.
    Skip(String),
}

impl Store {
    /// Materializes up to `limit.min(TEMPLATE_SWEEP_LIMIT)` due recurring board card
    /// templates where `next_run_at <= now_millis`, round-robin by organization and each
    /// one's oldest due first, each in its own transaction that claims it with
    /// `FOR UPDATE SKIP LOCKED` and advances `next_run_at` with the card it makes.
    ///
    /// `admit` says of each whether its run makes its card ([`DueRun`]), with a future
    /// that holds what it needs of the template; a run it skips, and one whose card
    /// cannot be made, is skipped to the template's next run. A run `admit` fails, or
    /// that fails for a reason that passes, stays due, and so do the later runs of its
    /// board in this sweep: a board held past the lock's timeout is not waited for again.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if reading the due templates fails. What fails of
    /// one template is logged and skipped, so one broken board never blocks others.
    pub async fn sweep_due_card_templates<E, F>(
        &self,
        now_millis: i64,
        limit: usize,
        admit: impl Fn(&DueCardTemplate) -> F,
    ) -> Result<Vec<SweptCard>, StoreError>
    where
        E: Display,
        F: Future<Output = Result<DueRun, E>>,
    {
        let bounded = i64::try_from(limit.min(TEMPLATE_SWEEP_LIMIT)).unwrap_or(50);
        if bounded <= 0 {
            return Ok(Vec::new());
        }
        // One organization takes half of the sweep at most, however much it has due.
        let per_org = (bounded + 1) / 2;
        let candidates = self
            .due_card_templates(now_millis, (bounded, per_org))
            .await?;
        let mut materialized = Vec::with_capacity(candidates.len());
        let mut held_up = HashSet::new();
        for (org_id, template_id, board_id) in candidates {
            if held_up.contains(&board_id) {
                continue;
            }
            let run = self
                .run_due_card_template(&org_id, &board_id, &template_id, now_millis, &admit)
                .await;
            if matches!(&run, Err(error) if error.passes()) {
                held_up.insert(board_id.clone());
            }
            match run {
                Ok(Some(item)) => materialized.push(item),
                Ok(None) => {}
                Err(error) => tracing::warn!(
                    %error,
                    org_id = %org_id,
                    board_id = %board_id,
                    template_id = %template_id,
                    "recurring card template run failed; it stays due"
                ),
            }
        }
        Ok(materialized)
    }

    /// The organization, identifier and board of the recurring templates due at
    /// `now_millis` on live boards, at most `limit` and `per_org` of one organization:
    /// the oldest due of each organization first, then the second oldest of each, and
    /// so on ([`TEMPLATE_SWEEP_LIMIT`]).
    async fn due_card_templates(
        &self,
        now_millis: i64,
        (limit, per_org): (i64, i64),
    ) -> Result<Vec<(String, String, String)>, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope.sql(
                "SELECT org_id, id, board_id FROM (SELECT b.org_id, b.id, b.board_id, \
                 b.next_run_at, row_number() OVER \
                 (PARTITION BY b.org_id ORDER BY b.next_run_at, b.id) AS turn \
                 FROM board_card_templates AS b \
                 JOIN containers AS c ON c.org_id = b.org_id AND c.id = b.board_id \
                 JOIN workspaces AS t ON t.org_id = c.org_id AND t.id = c.workspace_id \
                 JOIN organizations AS o ON o.id = t.org_id \
                 WHERE b.next_run_at IS NOT NULL AND b.next_run_at <= ",
            );
            sql.bind(Time(now_millis))
                .push(
                    " AND c.kind = 'board' AND c.is_template = false \
                     AND t.deleted_at IS NULL AND o.deleted_at IS NULL \
                     AND o.is_system = false AND t.is_system = false) AS due WHERE turn <= ",
                )
                .bind(per_org)
                .push(" ORDER BY turn, next_run_at, id LIMIT ")
                .bind(limit);
            scope
                .fetch_all(sql)
                .await?
                .iter()
                .map(|row| Ok((row.id(0)?, row.id(1)?, row.id(2)?)))
                .collect()
        })
        .await
    }

    /// Runs one due template: asks `admit`, then makes its card, or skips the run.
    async fn run_due_card_template<E, F>(
        &self,
        org_id: &str,
        board_id: &str,
        template_id: &str,
        now_millis: i64,
        admit: &impl Fn(&DueCardTemplate) -> F,
    ) -> Result<Option<SweptCard>, StoreError>
    where
        E: Display,
        F: Future<Output = Result<DueRun, E>>,
    {
        let org_store = self.for_org(org_id)?;
        let Some(template) = org_store
            .get_board_card_template(board_id, template_id)
            .await?
        else {
            return Ok(None);
        };
        let due = DueCardTemplate {
            org_id: org_id.to_owned(),
            template,
        };
        let skipped = |reason: &dyn Display| {
            tracing::warn!(
                %reason,
                org_id = %org_id,
                board_id = %board_id,
                template_id = %template_id,
                "recurring card template run skipped to its next run"
            );
        };
        let body = match admit(&due).await {
            Ok(DueRun::Make(body)) => body,
            Ok(DueRun::Skip(reason)) => {
                skipped(&reason);
                org_store
                    .skip_due_run(board_id, template_id, now_millis, &reason)
                    .await?;
                return Ok(None);
            }
            Err(error) => {
                tracing::warn!(
                    %error,
                    org_id = %org_id,
                    board_id = %board_id,
                    template_id = %template_id,
                    "whether a recurring card template may run could not be told; it stays due"
                );
                return Ok(None);
            }
        };
        match org_store
            .make_due_card(org_id, &due.template, now_millis, body)
            .await
        {
            Err(error) if !error.passes() => {
                skipped(&error);
                // What the database refused is told to nobody but the log.
                let reason = match error {
                    StoreError::Database(_) => "its card could not be made".to_owned(),
                    refused => refused.to_string(),
                };
                org_store
                    .skip_due_run(board_id, template_id, now_millis, &reason)
                    .await?;
                Ok(None)
            }
            made => made,
        }
    }

    /// Makes the card of a due run of `template`, as it was when it was let through: in
    /// one transaction that claims the run, advances it, and makes and syncs the card.
    async fn make_due_card(
        &self,
        org_id: &str,
        template: &BoardCardTemplate,
        now_millis: i64,
        body: Option<Body>,
    ) -> Result<Option<SweptCard>, StoreError> {
        let mut extra_boards = BTreeSet::new();
        for _ in 0..MAX_LOCK_ATTEMPTS {
            let extra = extra_boards.clone();
            let body = body.clone();
            let attempt = self
                .transaction(async |scope| {
                    claim_and_make(scope, org_id, template, now_millis, body, &extra).await
                })
                .await?;
            match attempt {
                SyncAttempt::Done(result) => return Ok(result),
                SyncAttempt::RetryWith(more) => extra_boards.extend(more),
            }
        }
        Err(StoreError::PairingsChanged)
    }

    /// Skips the due run of a template to its next run, if it is still due, and keeps
    /// why on the template ([`BoardCardTemplate::skipped`]).
    async fn skip_due_run(
        &self,
        board_id: &str,
        template_id: &str,
        now_millis: i64,
        reason: &str,
    ) -> Result<(), StoreError> {
        self.transaction(async |scope| {
            containers::lock_container(scope, board_id).await?;
            let run = (template_id, now_millis);
            claim_due_run(scope, board_id, run, None, Some(reason)).await?;
            Ok(())
        })
        .await
    }
}

impl StoreError {
    /// Whether a run that failed with this may make its card when it is tried again: the
    /// database did not answer, or not in its time (SQLSTATE `08`, `53`, `57`: a lost
    /// connection, a full server, a statement canceled; `55P03`: a lock not had within
    /// the transaction's `lock_timeout`), a deadlock or a conflict rolled the run back
    /// (`40`), or boards were paired while the run waited for them.
    fn passes(&self) -> bool {
        match self {
            Self::PairingsChanged
            | Self::Database(sqlx::Error::PoolClosed | sqlx::Error::Io(_)) => true,
            Self::Database(sqlx::Error::Database(error)) => error.code().is_some_and(|code| {
                ["08", "40", "53", "55P03", "57"]
                    .iter()
                    .any(|passing| code.starts_with(passing))
            }),
            other => other.is_busy(),
        }
    }
}

async fn claim_and_make(
    scope: &mut Scope<'_>,
    org_id: &str,
    template: &BoardCardTemplate,
    now_millis: i64,
    body: Option<Body>,
    extra_boards: &BTreeSet<String>,
) -> Result<SyncAttempt<Option<SweptCard>>, StoreError> {
    let board_id = template.board_id.as_str();
    let locked =
        match relation_sync::lock_with_paired_boards(scope, &[board_id], extra_boards).await? {
            SyncAttempt::Done(locked) => locked,
            SyncAttempt::RetryWith(more) => return Ok(SyncAttempt::RetryWith(more)),
        };
    let Some(board) = containers::find_container(scope, board_id).await? else {
        return Ok(SyncAttempt::Done(None));
    };
    if board.kind != ContainerKind::Board || board.is_template {
        return Ok(SyncAttempt::Done(None));
    }
    // The template as it was let through: one written since waits for the next sweep.
    let run = (template.id.as_str(), now_millis);
    let claimed = claim_due_run(scope, board_id, run, Some(template.updated_at), None).await?;
    let Some((claimed, scheduled_at)) = claimed else {
        return Ok(SyncAttempt::Done(None));
    };
    let run = DueCard {
        org_id,
        template: &claimed,
        scheduled_at,
        now_millis,
    };
    run.make(scope, board, body, &locked)
        .await
        .map(SyncAttempt::Done)
}

/// Claims the due run `(template, now_millis)` of a template, if it is due then and
/// nobody else holds it (and, given `updated_at`, it is as it was then), and advances it
/// past `now_millis` and the time it was due, keeping why it made no card where it was
/// `skipped`: the template, and when its run was due.
async fn claim_due_run(
    scope: &mut Scope<'_>,
    board_id: &str,
    (template_id, now_millis): (&str, i64),
    updated_at: Option<i64>,
    skipped: Option<&str>,
) -> Result<Option<(BoardCardTemplate, i64)>, StoreError> {
    let mut claim_sql = scope.sql([
        "SELECT ",
        TEMPLATE_COLUMNS,
        " FROM board_card_templates WHERE id = ",
    ]);
    claim_sql
        .bind(Id(template_id))
        .push_bind(" AND board_id = ", Id(board_id))
        .push_bind(
            " AND next_run_at IS NOT NULL AND next_run_at <= ",
            Time(now_millis),
        );
    if let Some(updated_at) = updated_at {
        claim_sql.push_bind(" AND updated_at = ", Time(updated_at));
    }
    let skip_lock = scope.skipping_held(RowLock::Update);
    claim_sql.push_lock(skip_lock);
    let Some(row) = scope.fetch_optional(claim_sql).await? else {
        return Ok(None);
    };
    let template = template_from_row(&row)?;
    let Some(recurrence) = &template.recurrence else {
        return Ok(None);
    };
    let scheduled_at = template.next_run_at.unwrap_or(now_millis);
    let next_run_at = recurrence.next_run_after(now_millis.max(scheduled_at));

    let reason: Option<String> = skipped.map(|why| why.chars().take(SKIP_REASON_CHARS).collect());
    let mut advance_sql = scope.sql("UPDATE board_card_templates SET next_run_at = ");
    advance_sql
        .bind(OptTime(next_run_at))
        .push_bind(", skipped_at = ", OptTime(skipped.map(|_| now_millis)))
        .push_bind(", skip_reason = ", Param::OptText(reason))
        .push_bind(", updated_at = ", Time(now_millis))
        .push_bind(" WHERE id = ", Id(template_id))
        .push_bind(" AND board_id = ", Id(board_id));
    scope.execute(advance_sql).await?;
    Ok(Some((template, scheduled_at)))
}

/// A claimed run of a template, and when it was due: what its card is made of.
struct DueCard<'a> {
    org_id: &'a str,
    template: &'a BoardCardTemplate,
    scheduled_at: i64,
    now_millis: i64,
}

impl DueCard<'_> {
    /// Makes the card on `board`, the template's, in the name of its author, and syncs
    /// the relations it names on the boards of `locked`.
    async fn make(
        &self,
        scope: &mut Scope<'_>,
        board: Container,
        body: Option<Body>,
        locked: &BTreeSet<String>,
    ) -> Result<Option<SweptCard>, StoreError> {
        let template = self.template;
        let author_id = live_author_id(scope, &template.created_by).await?;
        // Titled for when it was due, not for when the sweep came to it.
        let title = render_title_pattern(
            &template.title_pattern,
            &template.name,
            self.scheduled_at,
            template.recurrence.as_ref().map(|rec| rec.tz.as_str()),
        );
        let mut properties = template.default_properties.clone();
        clear_values_of_another_kind(&mut properties, &board.card_properties);
        let card = build_card_block(&board, template, title, String::new(), properties, body);
        let mut cards = [card];
        card_values::clear_copied_values(&mut cards, &board.card_properties);
        card_values::keep_cards_of_board(scope, &mut cards, &board.id, &board.card_properties)
            .await?;
        let [mut card] = cards;

        let how = Written {
            new_files: NewBodyFiles::Recorded,
            body_write: BodyWrite::Whole,
            telling: Telling::Nobody,
        };
        let named =
            blocks::insert_block_at(scope, &mut card, &author_id, Some(self.now_millis), how)
                .await?;
        card_room::refresh_renumbered(scope, std::slice::from_mut(&mut card)).await?;
        card_values::check_named_cards(scope, &named).await?;
        let written = std::slice::from_mut(&mut card);
        let mut extra_changed =
            relation_sync::settle_and_sync(scope, written, None, locked, &author_id).await?;
        extra_changed.extend(card_room::take_renumbered(scope, [card.id.as_str()]).await?);

        Ok(Some(SweptCard {
            org_id: self.org_id.to_owned(),
            workspace_id: board.workspace_id,
            board_id: board.id,
            template_id: template.id.clone(),
            card,
            extra_changed,
        }))
    }
}

async fn live_author_id(scope: &mut Scope<'_>, candidate: &str) -> Result<String, StoreError> {
    if candidate.is_empty() {
        return Ok(String::new());
    }
    let mut sql = scope.sql("SELECT 1 FROM users WHERE id = ");
    sql.bind(Id(candidate));
    if scope.exists(sql).await? {
        Ok(candidate.to_owned())
    } else {
        Ok(String::new())
    }
}
