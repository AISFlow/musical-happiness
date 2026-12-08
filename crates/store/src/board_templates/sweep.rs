//! Bounded background sweep materializing due recurring `board_card_templates`.

use std::collections::BTreeSet;

use fvoci_model::board_template::{BoardCardTemplate, TemplateRecurrence, render_title_pattern};
use fvoci_model::{Block, Body, Container, ContainerKind, clear_values_of_another_kind};

use super::row::{TEMPLATE_COLUMNS, build_card_block, template_from_row};
use crate::Store;
use crate::blocks::{self, Written};
use crate::board_automations::settle_written;
use crate::body_versions::BodyWrite;
use crate::card_room;
use crate::card_values;
use crate::containers;
use crate::db::{Id, OptTime, RowLock, Scope, Time};
use crate::error::StoreError;
use crate::file_refs::NewBodyFiles;
use crate::notification_noting::Telling;
use crate::relation_sync::{self, SyncAttempt};

/// Maximum due recurring templates processed in a single sweep tick.
pub const TEMPLATE_SWEEP_LIMIT: usize = 50;

/// One card materialized by [`Store::sweep_due_card_templates`], with its tenant context
/// so the server can broadcast it via WebSocket behind the organization's wall.
#[derive(Debug, Clone, PartialEq)]
pub struct MaterializedTemplateCard {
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

impl Store {
    /// Materializes up to `limit.min(TEMPLATE_SWEEP_LIMIT)` due recurring board card
    /// templates where `next_run_at <= now_millis`, claiming each with
    /// `FOR UPDATE SKIP LOCKED` and advancing `next_run_at` idempotently inside the same
    /// transaction.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if reading the candidate list fails. Individual
    /// template failures are logged and skipped so one broken board never blocks others.
    pub async fn sweep_due_card_templates<F>(
        &self,
        now_millis: i64,
        limit: usize,
        parse_markdown: F,
    ) -> Result<Vec<MaterializedTemplateCard>, StoreError>
    where
        F: Fn(&str) -> Option<Body>,
    {
        let bounded = i64::try_from(limit.min(TEMPLATE_SWEEP_LIMIT)).unwrap_or(50);
        if bounded <= 0 {
            return Ok(Vec::new());
        }
        let candidates: Vec<(String, String, String)> = self
            .with_conn(async |scope| {
                let mut sql = scope.sql(
                    "SELECT b.org_id, b.id, b.board_id FROM board_card_templates AS b \
                     JOIN containers AS c ON c.org_id = b.org_id AND c.id = b.board_id \
                     JOIN workspaces AS t ON t.org_id = c.org_id AND t.id = c.workspace_id \
                     JOIN organizations AS o ON o.id = t.org_id \
                     WHERE b.next_run_at IS NOT NULL AND b.next_run_at <= ",
                );
                sql.bind(Time(now_millis))
                    .push(
                        " AND c.kind = 'board' AND c.is_template = false \
                         AND t.deleted_at IS NULL AND o.deleted_at IS NULL \
                         AND o.is_system = false AND t.is_system = false \
                         ORDER BY b.next_run_at ASC, b.id ASC LIMIT ",
                    )
                    .bind(bounded);
                scope
                    .fetch_all(sql)
                    .await?
                    .iter()
                    .map(|row| Ok((row.id(0)?, row.id(1)?, row.id(2)?)))
                    .collect()
            })
            .await?;

        let mut materialized = Vec::with_capacity(candidates.len());
        for (org_id, template_id, board_id) in candidates {
            match self
                .materialize_one_due(
                    &org_id,
                    &board_id,
                    &template_id,
                    now_millis,
                    &parse_markdown,
                )
                .await
            {
                Ok(Some(item)) => materialized.push(item),
                Ok(None) => {}
                Err(error) => {
                    tracing::warn!(
                        %error,
                        org_id = %org_id,
                        board_id = %board_id,
                        template_id = %template_id,
                        "recurring card template materialization failed; skipping"
                    );
                }
            }
        }
        Ok(materialized)
    }

    async fn materialize_one_due<F>(
        &self,
        org_id: &str,
        board_id: &str,
        template_id: &str,
        now_millis: i64,
        parse_markdown: &F,
    ) -> Result<Option<MaterializedTemplateCard>, StoreError>
    where
        F: Fn(&str) -> Option<Body>,
    {
        let org_store = self.for_org(org_id)?;
        let mut extra_boards = BTreeSet::new();
        for _ in 0..3 {
            let extra = extra_boards.clone();
            let attempt = org_store
                .transaction(async |scope| {
                    claim_and_materialize(
                        scope,
                        org_id,
                        board_id,
                        template_id,
                        now_millis,
                        parse_markdown,
                        &extra,
                    )
                    .await
                })
                .await?;
            match attempt {
                SyncAttempt::Done(result) => return Ok(result),
                SyncAttempt::RetryWith(more) => extra_boards.extend(more),
            }
        }
        Ok(None)
    }
}

async fn claim_and_materialize<F>(
    scope: &mut Scope<'_>,
    org_id: &str,
    board_id: &str,
    template_id: &str,
    now_millis: i64,
    parse_markdown: &F,
    extra_boards: &BTreeSet<String>,
) -> Result<SyncAttempt<Option<MaterializedTemplateCard>>, StoreError>
where
    F: Fn(&str) -> Option<Body>,
{
    let locked = relation_sync::lock_with_paired_boards(scope, &[board_id], extra_boards).await?;
    let Some(board) = containers::find_container(scope, board_id).await? else {
        return Ok(SyncAttempt::Done(None));
    };
    if board.kind != ContainerKind::Board || board.is_template {
        return Ok(SyncAttempt::Done(None));
    }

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
    let skip_lock = scope.skipping_held(RowLock::Update);
    claim_sql.push_lock(skip_lock);
    let Some(row) = scope.fetch_optional(claim_sql).await? else {
        return Ok(SyncAttempt::Done(None));
    };
    let template = template_from_row(&row)?;
    let Some(recurrence) = template.recurrence.clone() else {
        return Ok(SyncAttempt::Done(None));
    };
    let scheduled_at = template.next_run_at.unwrap_or(now_millis);
    let next_run_at = recurrence.next_run_after(now_millis.max(scheduled_at));

    let mut advance_sql = scope.sql("UPDATE board_card_templates SET next_run_at = ");
    advance_sql
        .bind(OptTime(next_run_at))
        .push_bind(", updated_at = ", Time(now_millis))
        .push_bind(" WHERE id = ", Id(template_id))
        .push_bind(" AND board_id = ", Id(board_id));
    scope.execute(advance_sql).await?;

    materialize_claimed_card(
        scope,
        org_id,
        board,
        &template,
        &recurrence,
        now_millis,
        parse_markdown,
        &locked,
    )
    .await
}

#[expect(
    clippy::too_many_arguments,
    reason = "single transaction step writing a claimed recurring template card"
)]
async fn materialize_claimed_card<F>(
    scope: &mut Scope<'_>,
    org_id: &str,
    board: Container,
    template: &BoardCardTemplate,
    recurrence: &TemplateRecurrence,
    now_millis: i64,
    parse_markdown: &F,
    locked: &BTreeSet<String>,
) -> Result<SyncAttempt<Option<MaterializedTemplateCard>>, StoreError>
where
    F: Fn(&str) -> Option<Body>,
{
    let author_id = live_author_id(scope, &template.created_by).await?;
    let title = render_title_pattern(
        &template.title_pattern,
        &template.name,
        now_millis,
        Some(&recurrence.tz),
    );
    let mut properties = template.default_properties.clone();
    clear_values_of_another_kind(&mut properties, &board.card_properties);
    let body = if template.body_markdown.trim().is_empty() {
        None
    } else {
        parse_markdown(&template.body_markdown)
    };
    let card = build_card_block(&board, template, title, String::new(), properties, body);
    let mut cards = [card];
    card_values::clear_copied_values(&mut cards, &board.card_properties);
    card_values::keep_cards_of_board(scope, &mut cards, &board.id, &board.card_properties).await?;
    let [mut card] = cards;

    let how = Written {
        new_files: NewBodyFiles::Unchecked,
        body_write: BodyWrite::Whole,
        telling: Telling::Nobody,
    };
    let named =
        blocks::insert_block_at(scope, &mut card, &author_id, Some(now_millis), how).await?;
    card_room::refresh_renumbered(scope, std::slice::from_mut(&mut card)).await?;
    card_values::check_named_cards(scope, &named).await?;
    let synced = match relation_sync::sync_cards_after_write(
        scope,
        &[(None, card.clone())],
        locked,
        &author_id,
    )
    .await?
    {
        SyncAttempt::Done(blocks) => blocks,
        SyncAttempt::RetryWith(more) => return Ok(SyncAttempt::RetryWith(more)),
    };
    let mut extra_changed = settle_written(scope, std::slice::from_mut(&mut card)).await?;
    extra_changed.extend(synced);
    extra_changed.extend(card_room::take_renumbered(scope, [card.id.as_str()]).await?);

    Ok(SyncAttempt::Done(Some(MaterializedTemplateCard {
        org_id: org_id.to_owned(),
        workspace_id: board.workspace_id,
        board_id: board.id,
        template_id: template.id.clone(),
        card,
        extra_changed,
    })))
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
