//! Database card templates (`board_card_templates`) and scheduled recurring auto-creation.

mod row;
mod sweep;
mod trash;

pub use sweep::{DueCardTemplate, DueRun, SweptCard, TEMPLATE_SWEEP_LIMIT};
pub(crate) use trash::{bring_back, keep_with_trashed};

use std::collections::BTreeSet;

use fvoci_model::board_template::{
    BoardCardTemplate, BoardCardTemplatePatch, CARD_TEMPLATES_PER_BOARD,
    InstantiateCardTemplateRequest, NewBoardCardTemplate, check_template_properties_against_board,
    render_title_pattern,
};
use fvoci_model::{
    Block, Body, Container, ContainerKind, RefusalReason, Refusals, clear_values_of_another_kind,
    new_id,
};

use row::{TEMPLATE_COLUMNS, build_card_block, recurrence_columns, template_from_row};

use crate::Store;
use crate::blocks::{self, Written};
use crate::body_versions::BodyWrite;
use crate::card_room;
use crate::card_values;
use crate::containers;
use crate::db::{Id, OptId, OptTime, Param, Scope, Time};
use crate::error::StoreError;
use crate::file_refs::NewBodyFiles;
use crate::notification_noting::Telling;
use crate::relation_sync::{self, MAX_LOCK_ATTEMPTS, SyncAttempt};

impl Store {
    /// Lists all card templates on `board_id`, default first then oldest first.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    pub async fn list_board_card_templates(
        &self,
        board_id: &str,
    ) -> Result<Vec<BoardCardTemplate>, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope.sql([
                "SELECT ",
                TEMPLATE_COLUMNS,
                " FROM board_card_templates WHERE board_id = ",
            ]);
            sql.bind(Id(board_id))
                .push(" ORDER BY is_default DESC, created_at ASC, id ASC");
            scope
                .fetch_all(sql)
                .await?
                .iter()
                .map(template_from_row)
                .collect()
        })
        .await
    }

    /// Reads one card template on `board_id`; returns `None` if absent.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    pub async fn get_board_card_template(
        &self,
        board_id: &str,
        template_id: &str,
    ) -> Result<Option<BoardCardTemplate>, StoreError> {
        self.with_conn(async |scope| find_template(scope, board_id, template_id).await)
            .await
    }

    /// Creates a new card template on `board_id` under board lock, enforcing the
    /// [`CARD_TEMPLATES_PER_BOARD`] cap and single default invariant.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if `board_id` is not a live non-template board,
    /// or [`StoreError::Refused`] if validation or board template cap fails.
    pub async fn create_board_card_template(
        &self,
        board_id: &str,
        input: &NewBoardCardTemplate,
        user_id: &str,
        now_millis: i64,
    ) -> Result<BoardCardTemplate, StoreError> {
        input.check_request()?;
        self.transaction(async |scope| {
            let board = hold_non_template_board(scope, board_id).await?;
            check_template_properties_against_board(
                &input.default_properties,
                &board.card_properties,
            )?;
            enforce_template_cap(scope, board_id).await?;

            let id = new_id();
            if input.is_default {
                clear_board_default(scope, board_id, &id).await?;
            }
            let next_run_at = input
                .recurrence
                .as_ref()
                .and_then(|rec| rec.next_run_after(now_millis));
            let rec_fields = recurrence_columns(input.recurrence.as_ref());
            let name = input.name.trim();
            let mut sql = scope.sql([
                "INSERT INTO board_card_templates (",
                TEMPLATE_COLUMNS,
                ") VALUES (",
            ]);
            sql.bind(Id(&id))
                .push_bind(", ", Id(&board.workspace_id))
                .push_bind(", ", Id(board_id))
                .push_bind(", ", name)
                .push_bind(", ", &input.icon)
                .push_bind(", ", &input.title_pattern)
                .push_bind(", ", Param::jsonb(&input.default_properties)?)
                .push_bind(", ", &input.body_markdown)
                .push_bind(", ", input.is_default)
                .push_bind(", ", Param::OptText(rec_fields.0))
                .push_bind(", ", Param::OptInt(rec_fields.1.map(i64::from)))
                .push_bind(", ", Param::OptText(rec_fields.2))
                .push_bind(", ", Param::OptText(rec_fields.3))
                .push_bind(", ", OptTime(next_run_at))
                .push_bind(", ", OptId(user_id))
                .push_bind(", ", Time(now_millis))
                .push_bind(", ", Time(now_millis))
                // A template made anew has skipped no run.
                .push(", NULL, NULL)");
            scope.execute(sql).await?;
            find_template(scope, board_id, &id)
                .await?
                .ok_or_else(|| StoreError::not_found(format_args!("card template ID={id}")))
        })
        .await
    }

    /// Applies `patch` to `template_id` on `board_id` under board lock, saved by
    /// `user_id`: its author from now on, in whose name its runs make their cards, and a
    /// run skipped before is forgotten.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the board or template does not exist,
    /// or [`StoreError::Refused`] if validation fails.
    pub async fn update_board_card_template(
        &self,
        board_id: &str,
        template_id: &str,
        patch: &BoardCardTemplatePatch,
        user_id: &str,
        now_millis: i64,
    ) -> Result<BoardCardTemplate, StoreError> {
        patch.check_request()?;
        self.transaction(async |scope| {
            let board = hold_non_template_board(scope, board_id).await?;
            let existing = find_template(scope, board_id, template_id)
                .await?
                .ok_or_else(|| {
                    StoreError::not_found(format_args!("card template ID={template_id}"))
                })?;

            let name = patch
                .name
                .as_deref()
                .map_or(existing.name.as_str(), str::trim)
                .to_owned();
            let icon = patch.icon.clone().unwrap_or(existing.icon);
            let title_pattern = patch
                .title_pattern
                .clone()
                .unwrap_or(existing.title_pattern);
            let default_properties = match &patch.default_properties {
                Some(props) => {
                    check_template_properties_against_board(props, &board.card_properties)?;
                    props.clone()
                }
                None => existing.default_properties,
            };
            let body_markdown = patch
                .body_markdown
                .clone()
                .unwrap_or(existing.body_markdown);
            let is_default = patch.is_default.unwrap_or(existing.is_default);
            let (recurrence, next_run_at) = match &patch.recurrence {
                None => (existing.recurrence, existing.next_run_at),
                Some(None) => (None, None),
                Some(Some(rec)) => {
                    let next = rec.next_run_after(now_millis);
                    (Some(rec.clone()), next)
                }
            };

            if is_default {
                clear_board_default(scope, board_id, template_id).await?;
            }
            let rec_fields = recurrence_columns(recurrence.as_ref());
            let mut sql = scope.sql("UPDATE board_card_templates SET name = ");
            sql.bind(&name)
                .push_bind(", icon = ", &icon)
                .push_bind(", title_pattern = ", &title_pattern)
                .push_bind(
                    ", default_properties = ",
                    Param::jsonb(&default_properties)?,
                )
                .push_bind(", body_markdown = ", &body_markdown)
                .push_bind(", is_default = ", is_default)
                .push_bind(", recurrence_kind = ", Param::OptText(rec_fields.0))
                .push_bind(
                    ", recurrence_day = ",
                    Param::OptInt(rec_fields.1.map(i64::from)),
                )
                .push_bind(", recurrence_time = ", Param::OptText(rec_fields.2))
                .push_bind(", recurrence_tz = ", Param::OptText(rec_fields.3))
                .push_bind(", next_run_at = ", OptTime(next_run_at))
                .push_bind(", created_by = ", OptId(user_id))
                .push(", skipped_at = NULL, skip_reason = NULL")
                .push_bind(", updated_at = ", Time(now_millis))
                .push_bind(" WHERE id = ", Id(template_id))
                .push_bind(" AND board_id = ", Id(board_id));
            scope.execute(sql).await?;
            find_template(scope, board_id, template_id)
                .await?
                .ok_or_else(|| {
                    StoreError::not_found(format_args!("card template ID={template_id}"))
                })
        })
        .await
    }

    /// Deletes a card template from `board_id`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the board or template does not exist.
    pub async fn delete_board_card_template(
        &self,
        board_id: &str,
        template_id: &str,
    ) -> Result<(), StoreError> {
        self.transaction(async |scope| {
            hold_non_template_board(scope, board_id).await?;
            let mut sql = scope.sql("DELETE FROM board_card_templates WHERE id = ");
            sql.bind(Id(template_id))
                .push_bind(" AND board_id = ", Id(board_id));
            if scope.execute(sql).await? == 0 {
                return Err(StoreError::not_found(format_args!(
                    "card template ID={template_id}"
                )));
            }
            Ok(())
        })
        .await
    }

    /// Atomically instantiates a new card from `template_id` on `board_id`, merging
    /// overrides, allocating the board's next card number, syncing two-way relations,
    /// and settling automations inside one transaction.
    ///
    /// Returns `(created_card, extra_changed_blocks)`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the board or template does not exist,
    /// validation/limit errors from card creation, or [`StoreError::PairingsChanged`] if
    /// the board was paired with another while it waited for it, on every attempt.
    pub async fn instantiate_board_card_template(
        &self,
        board_id: &str,
        template_id: &str,
        request: &InstantiateCardTemplateRequest,
        body: Option<Body>,
        user_id: &str,
        now_millis: i64,
    ) -> Result<(Block, Vec<Block>), StoreError> {
        request.check_request()?;
        let mut extra_boards = BTreeSet::new();
        for _ in 0..MAX_LOCK_ATTEMPTS {
            let extra = extra_boards.clone();
            let body_clone = body.clone();
            let attempt = self
                .transaction(async |scope| {
                    instantiate_attempt(
                        scope,
                        board_id,
                        template_id,
                        request,
                        body_clone,
                        user_id,
                        now_millis,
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
        Err(StoreError::PairingsChanged)
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "single transaction attempt for instantiating a board card template"
)]
async fn instantiate_attempt(
    scope: &mut Scope<'_>,
    board_id: &str,
    template_id: &str,
    request: &InstantiateCardTemplateRequest,
    body: Option<Body>,
    user_id: &str,
    now_millis: i64,
    extra_boards: &BTreeSet<String>,
) -> Result<SyncAttempt<(Block, Vec<Block>)>, StoreError> {
    let locked =
        match relation_sync::lock_with_paired_boards(scope, &[board_id], extra_boards).await? {
            SyncAttempt::Done(locked) => locked,
            SyncAttempt::RetryWith(more) => return Ok(SyncAttempt::RetryWith(more)),
        };
    let board = containers::get_container(scope, board_id).await?;
    if board.kind != ContainerKind::Board || board.is_template {
        return Err(StoreError::not_found(format_args!("board ID={board_id}")));
    }
    let template = find_template(scope, board_id, template_id)
        .await?
        .ok_or_else(|| StoreError::not_found(format_args!("card template ID={template_id}")))?;
    let tz_name = request
        .time_zone
        .as_deref()
        .filter(|s| !s.is_empty() && *s != "auto")
        .or_else(|| template.recurrence.as_ref().map(|rec| rec.tz.as_str()));
    let title = match request
        .title
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(explicit) => explicit.to_owned(),
        None => render_title_pattern(&template.title_pattern, &template.name, now_millis, tz_name),
    };
    let mut properties = template.default_properties.clone();
    clear_values_of_another_kind(&mut properties, &board.card_properties);
    if let Some(overrides) = &request.properties {
        for (k, v) in overrides {
            properties.insert(k.clone(), v.clone());
        }
    }
    let parent_id = request.parent_id.clone().unwrap_or_default();
    let mut card = build_card_block(&board, &template, title, parent_id, properties, body);
    let telling = Telling::of(scope);
    let how = Written {
        new_files: NewBodyFiles::Recorded,
        body_write: BodyWrite::Whole,
        telling,
    };
    let named = blocks::insert_block_at(scope, &mut card, user_id, Some(now_millis), how).await?;
    card_room::refresh_renumbered(scope, std::slice::from_mut(&mut card)).await?;
    card_values::check_named_cards(scope, &named).await?;
    let written = std::slice::from_mut(&mut card);
    let mut extra_changed =
        relation_sync::settle_and_sync(scope, written, None, &locked, user_id).await?;
    extra_changed.extend(card_room::take_renumbered(scope, [card.id.as_str()]).await?);
    Ok(SyncAttempt::Done((card, extra_changed)))
}

async fn enforce_template_cap(scope: &mut Scope<'_>, board_id: &str) -> Result<(), StoreError> {
    let mut count_sql = scope.sql("SELECT count(*) FROM board_card_templates WHERE board_id = ");
    count_sql.bind(Id(board_id));
    let count: i64 = scope.first(count_sql).await?.unwrap_or_default();
    if usize::try_from(count).unwrap_or(usize::MAX) >= CARD_TEMPLATES_PER_BOARD {
        let mut refused = Refusals::new();
        refused.refuse_at(
            "",
            RefusalReason::TooLong,
            format!("a board has at most {CARD_TEMPLATES_PER_BOARD} card templates"),
        );
        return Err(refused.into());
    }
    Ok(())
}

pub(super) async fn hold_non_template_board(
    scope: &mut Scope<'_>,
    board_id: &str,
) -> Result<Container, StoreError> {
    let Some(kind) = containers::lock_container_of_kind(scope, board_id).await? else {
        return Err(StoreError::not_found(format_args!("board ID={board_id}")));
    };
    if kind != ContainerKind::Board {
        return Err(StoreError::not_found(format_args!("board ID={board_id}")));
    }
    let board = containers::get_container(scope, board_id).await?;
    if board.is_template {
        return Err(StoreError::not_found(format_args!("board ID={board_id}")));
    }
    Ok(board)
}

async fn clear_board_default(
    scope: &mut Scope<'_>,
    board_id: &str,
    except_id: &str,
) -> Result<(), StoreError> {
    let mut sql = scope.sql("UPDATE board_card_templates SET is_default = false WHERE board_id = ");
    sql.bind(Id(board_id))
        .push_bind(" AND is_default = true AND id <> ", Id(except_id));
    scope.execute(sql).await?;
    Ok(())
}

pub(super) async fn find_template(
    scope: &mut Scope<'_>,
    board_id: &str,
    template_id: &str,
) -> Result<Option<BoardCardTemplate>, StoreError> {
    let mut sql = scope.sql([
        "SELECT ",
        TEMPLATE_COLUMNS,
        " FROM board_card_templates WHERE id = ",
    ]);
    sql.bind(Id(template_id))
        .push_bind(" AND board_id = ", Id(board_id));
    let Some(row) = scope.fetch_optional(sql).await? else {
        return Ok(None);
    };
    Ok(Some(template_from_row(&row)?))
}
