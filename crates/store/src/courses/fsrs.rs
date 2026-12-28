//! Personal FSRS flashcards (`fsrs_cards`) and review logs (`fsrs_review_logs`).
//!
//! Every read and write is strictly scoped to the calling learner (`user_id`), the
//! workspace (`workspace_id`), and the handle's organization (`org_id` + `org_wall` RLS).
//! Plan gating (`can_use_fsrs`) is enforced on creation, batch import, editing, and
//! scheduled review mutations; reading, exporting, and deleting existing cards remain
//! available after a plan downgrade.

mod decode;
mod seeded;
pub(crate) mod write;

use fvoci_model::fsrs::{
    FsrsCard, FsrsCardFilter, FsrsExportCursor, FsrsReviewLog, FsrsSourceKind, FsrsState,
};
use fvoci_model::{Capability, is_id};

use self::decode::decode_u64;
use crate::Store;
use crate::db::{Id, Param, Row, Scope, Time};
use crate::entitlements::{OverPlan, can_use_fsrs};
use crate::error::StoreError;

pub(super) const CARD_COLUMNS: &str = "\
    fc.id, fc.workspace_id, fc.deck_container_id, fc.card_kind, fc.front, fc.back, \
    fc.cloze_index, fc.tags, fc.source_kind, fc.source_container_id, \
    fc.source_target_id, fc.source_page_number, fc.source_section_anchor, \
    fc.source_quote, fc.state, fc.stability, fc.difficulty, \
    fc.elapsed_days, fc.scheduled_days, fc.reps, fc.lapses, \
    fc.due_at, fc.last_review_at, fc.created_at, fc.updated_at";

const MAX_LIST_LIMIT: u32 = 500;
const DEFAULT_LIST_LIMIT: u32 = 100;
const MAX_EXPORT_CARDS: i64 = 20_000;

impl Store {
    /// Checks whether the handle's organization plan currently allows FSRS mutations without
    /// taking a write lock (used to fail fast before parsing large Anki `.tsv` imports).
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::OverPlan`] (`Capability::CanUseFsrs`) when `can_use_fsrs` is
    /// disabled on the organization's plan, [`StoreError::NoOrganization`], or
    /// [`StoreError::Database`].
    pub async fn check_can_use_fsrs(&self) -> Result<(), StoreError> {
        self.with_conn(async |scope| {
            if can_use_fsrs(scope).await? {
                Ok(())
            } else {
                Err(OverPlan::Limit(Capability::CanUseFsrs).into())
            }
        })
        .await
    }

    /// Lists the calling learner's personal FSRS cards in `workspace_id`, returning the
    /// filtered page, workspace-wide due/total counts, and whether the org's plan currently
    /// enables `can_use_fsrs`, all read from one consistent `REPEATABLE READ` snapshot.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`] if the handle names no organization, and
    /// [`StoreError::Database`] or [`StoreError::Corrupt`] if a query fails.
    pub async fn list_my_fsrs_cards(
        &self,
        workspace_id: &str,
        user_id: &str,
        filter: &FsrsCardFilter,
        now_ms: i64,
    ) -> Result<(Vec<FsrsCard>, u64, u64, bool), StoreError> {
        if !is_id(workspace_id) || !is_id(user_id) {
            return Ok((Vec::new(), 0, 0, false));
        }
        self.read_snapshot(async |snapshot| {
            let scope = snapshot.scope();
            let org = scope.org()?;
            let allowed = can_use_fsrs(scope).await?;
            let (due_count, total_count) =
                count_user_cards(scope, workspace_id, user_id, org.clone(), now_ms).await?;
            let limit = if filter.limit == 0 {
                DEFAULT_LIST_LIMIT
            } else {
                filter.limit.min(MAX_LIST_LIMIT)
            };
            let mut sql = scope.sql("SELECT ");
            sql.push(CARD_COLUMNS)
                .push(
                    " FROM fsrs_cards AS fc \
                      JOIN workspaces AS w ON w.id = fc.workspace_id \
                      JOIN organizations AS o ON o.id = w.org_id \
                      WHERE fc.workspace_id = ",
                )
                .bind(Id(workspace_id))
                .push_bind(" AND fc.user_id = ", Id(user_id))
                .push_bind(" AND fc.org_id = ", org.clone())
                .push_bind(" AND w.org_id = ", org)
                .push(" AND w.deleted_at IS NULL AND o.deleted_at IS NULL")
                .push(&scope.same_organization(&[("fc", "w")]));

            if filter.due_only {
                sql.push_bind(" AND fc.due_at <= ", Time(now_ms));
            }
            if let Some(deck_id) = filter.deck_container_id.as_deref() {
                sql.push_bind(" AND fc.deck_container_id = ", Id(deck_id));
            }
            if let Some(kind) = filter.source_kind {
                sql.push_bind(" AND fc.source_kind = ", kind.as_str());
            }
            if let Some(target_id) = filter.source_target_id.as_deref() {
                sql.push_bind(" AND fc.source_target_id = ", target_id);
            }
            if let Some(tag) = filter.tag.as_deref() {
                let tag_json = Param::jsonb(&[tag])?;
                sql.push_bind(" AND fc.tags @> ", tag_json);
            }
            sql.push_bind(
                " ORDER BY fc.due_at ASC, fc.created_at ASC, fc.id ASC LIMIT ",
                i64::from(limit),
            );
            let cards: Vec<FsrsCard> = scope.all(sql).await?;
            Ok((cards, due_count, total_count, allowed))
        })
        .await
    }

    /// Counts `user_id`'s personal FSRS cards in `workspace_id` by their state, of all or of
    /// the deck `deck_container_id` alone: each state with how many are in it and how many
    /// of those are due at `now_ms`, one no card is in left out. With it the workspace-wide
    /// due/total counts and whether the plan enables `can_use_fsrs`, as
    /// [`Store::list_my_fsrs_cards`] gives them, all of one snapshot.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`] if the handle names no organization, and
    /// [`StoreError::Database`] or [`StoreError::Corrupt`] if the query fails.
    pub async fn count_my_fsrs_cards(
        &self,
        workspace_id: &str,
        user_id: &str,
        deck_container_id: Option<&str>,
        now_ms: i64,
    ) -> Result<(Vec<(FsrsState, u64, u64)>, u64, u64, bool), StoreError> {
        if !is_id(workspace_id) || !is_id(user_id) || deck_container_id.is_some_and(|id| !is_id(id))
        {
            return Ok((Vec::new(), 0, 0, false));
        }
        self.read_snapshot(async |snapshot| {
            let scope = snapshot.scope();
            let org = scope.org()?;
            let allowed = can_use_fsrs(scope).await?;
            let (due_count, total_count) =
                count_user_cards(scope, workspace_id, user_id, org.clone(), now_ms).await?;
            let mut sql = scope.sql("SELECT fc.state, COUNT(*), COUNT(*) FILTER (WHERE ");
            sql.push_bind("fc.due_at <= ", Time(now_ms))
                .push(
                    ") FROM fsrs_cards AS fc \
                      JOIN workspaces AS w ON w.id = fc.workspace_id \
                      JOIN organizations AS o ON o.id = w.org_id \
                      WHERE fc.workspace_id = ",
                )
                .bind(Id(workspace_id))
                .push_bind(" AND fc.user_id = ", Id(user_id))
                .push_bind(" AND fc.org_id = ", org.clone())
                .push_bind(" AND w.org_id = ", org)
                .push(" AND w.deleted_at IS NULL AND o.deleted_at IS NULL")
                .push(&scope.same_organization(&[("fc", "w")]));
            if let Some(deck_id) = deck_container_id {
                sql.push_bind(" AND fc.deck_container_id = ", Id(deck_id));
            }
            sql.push(" GROUP BY fc.state");
            let counted = |row: &Row| {
                let state = FsrsState::from_code(row.smallint(0)?);
                Ok((
                    state.map_err(|error| StoreError::Corrupt {
                        column: "fsrs_cards.state",
                        reason: error.to_string(),
                    })?,
                    decode_u64(row.int(1)?, "fsrs_cards.count")?,
                    decode_u64(row.int(2)?, "fsrs_cards.due_count")?,
                ))
            };
            let rows = scope.fetch_all(sql).await?;
            let by_state = rows
                .iter()
                .map(counted)
                .collect::<Result<Vec<_>, StoreError>>()?;
            Ok((by_state, due_count, total_count, allowed))
        })
        .await
    }

    /// Reads one personal FSRS flashcard owned by `user_id` in `workspace_id`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the card does not exist or belongs to another
    /// user or workspace.
    pub async fn get_my_fsrs_card(
        &self,
        workspace_id: &str,
        user_id: &str,
        card_id: &str,
    ) -> Result<FsrsCard, StoreError> {
        if !is_id(workspace_id) || !is_id(user_id) || !is_id(card_id) {
            return Err(StoreError::not_found("fsrs card"));
        }
        self.with_conn(async |scope| {
            let org = scope.org()?;
            fetch_owned_card(scope, workspace_id, user_id, card_id, org).await
        })
        .await
    }

    /// Lists all exportable personal FSRS cards owned by `user_id` in `workspace_id`
    /// (optionally filtered to `deck_container_id`). Always allowed even after plan downgrade.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`] or [`StoreError::Database`].
    pub async fn list_exportable_fsrs_cards(
        &self,
        workspace_id: &str,
        user_id: &str,
        deck_container_id: Option<&str>,
    ) -> Result<Vec<FsrsCard>, StoreError> {
        self.list_exportable_fsrs_cards_page(
            workspace_id,
            user_id,
            deck_container_id,
            None,
            MAX_EXPORT_CARDS,
        )
        .await
    }

    /// Reads one keyset-paginated slice (oldest first, at most `limit` rows) of exportable
    /// personal FSRS cards owned by `user_id` in `workspace_id`, strictly after `after` when
    /// supplied. Always allowed even after plan downgrade.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`] or [`StoreError::Database`].
    pub async fn list_exportable_fsrs_cards_page(
        &self,
        workspace_id: &str,
        user_id: &str,
        deck_container_id: Option<&str>,
        after: Option<&FsrsExportCursor>,
        limit: i64,
    ) -> Result<Vec<FsrsCard>, StoreError> {
        if !is_id(workspace_id)
            || !is_id(user_id)
            || deck_container_id.is_some_and(|cid| !is_id(cid))
            || after.is_some_and(|cursor| !is_id(&cursor.id))
        {
            return Ok(Vec::new());
        }
        let bounded_limit = limit.clamp(1, MAX_EXPORT_CARDS);
        self.with_conn(async |scope| {
            let org = scope.org()?;
            let mut sql = scope.sql("SELECT ");
            sql.push(CARD_COLUMNS)
                .push(
                    " FROM fsrs_cards AS fc \
                      JOIN workspaces AS w ON w.id = fc.workspace_id \
                      JOIN organizations AS o ON o.id = w.org_id \
                      WHERE fc.workspace_id = ",
                )
                .bind(Id(workspace_id))
                .push_bind(" AND fc.user_id = ", Id(user_id))
                .push_bind(" AND fc.org_id = ", org.clone())
                .push_bind(" AND w.org_id = ", org)
                .push(" AND w.deleted_at IS NULL AND o.deleted_at IS NULL")
                .push(&scope.same_organization(&[("fc", "w")]));
            if let Some(deck_id) = deck_container_id {
                sql.push_bind(" AND fc.deck_container_id = ", Id(deck_id));
            }
            if let Some(cursor) = after {
                sql.push(" AND (fc.created_at, fc.id) > (")
                    .bind(Time(cursor.created_at))
                    .push_bind(", ", Id(&cursor.id))
                    .push(")");
            }
            sql.push_bind(
                " ORDER BY fc.created_at ASC, fc.id ASC LIMIT ",
                bounded_limit,
            );
            scope.all(sql).await
        })
        .await
    }

    /// Lists the caller's personal FSRS cards anchored to a specific `source_kind` and any
    /// target ID in `target_ids` (used for study-unit link discovery and MCP).
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`] or [`StoreError::Database`].
    pub async fn list_my_fsrs_cards_for_targets(
        &self,
        workspace_id: &str,
        user_id: &str,
        source_kind: FsrsSourceKind,
        target_ids: &[String],
    ) -> Result<Vec<FsrsCard>, StoreError> {
        if !is_id(workspace_id) || !is_id(user_id) || target_ids.is_empty() {
            return Ok(Vec::new());
        }
        self.with_conn(async |scope| {
            let org = scope.org()?;
            let mut sql = scope.sql("SELECT ");
            sql.push(CARD_COLUMNS)
                .push(
                    " FROM fsrs_cards AS fc \
                      JOIN workspaces AS w ON w.id = fc.workspace_id \
                      JOIN organizations AS o ON o.id = w.org_id \
                      WHERE fc.workspace_id = ",
                )
                .bind(Id(workspace_id))
                .push_bind(" AND fc.user_id = ", Id(user_id))
                .push_bind(" AND fc.org_id = ", org.clone())
                .push_bind(" AND w.org_id = ", org)
                .push(" AND w.deleted_at IS NULL AND o.deleted_at IS NULL")
                .push(&scope.same_organization(&[("fc", "w")]))
                .push_bind(" AND fc.source_kind = ", source_kind.as_str())
                .push(" AND fc.source_target_id IN (");
            for (index, target_id) in target_ids.iter().enumerate() {
                if index > 0 {
                    sql.push(", ");
                }
                sql.bind(target_id.as_str());
            }
            sql.push(") ORDER BY fc.due_at ASC, fc.id ASC LIMIT 200");
            scope.all(sql).await
        })
        .await
    }

    /// Lists review log rows for one personal card owned by `user_id`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`] or [`StoreError::Database`].
    pub async fn list_my_fsrs_review_logs(
        &self,
        card_id: &str,
        user_id: &str,
    ) -> Result<Vec<FsrsReviewLog>, StoreError> {
        if !is_id(card_id) || !is_id(user_id) {
            return Ok(Vec::new());
        }
        self.with_conn(async |scope| {
            let org = scope.org()?;
            let mut sql = scope.sql(
                "SELECT id, card_id, rating, state_before, state_after, stability_before, \
                 stability_after, difficulty_before, difficulty_after, elapsed_days, \
                 scheduled_days, reviewed_at FROM fsrs_review_logs WHERE card_id = ",
            );
            sql.bind(Id(card_id))
                .push_bind(" AND user_id = ", Id(user_id))
                .push_bind(" AND org_id = ", org)
                .push(" ORDER BY reviewed_at DESC, id DESC LIMIT 200");
            scope.all(sql).await
        })
        .await
    }
}

pub(crate) async fn fetch_owned_card(
    scope: &mut Scope<'_>,
    workspace_id: &str,
    user_id: &str,
    card_id: &str,
    org: Param,
) -> Result<FsrsCard, StoreError> {
    let mut sql = scope.sql("SELECT ");
    sql.push(CARD_COLUMNS)
        .push(
            " FROM fsrs_cards AS fc \
              JOIN workspaces AS w ON w.id = fc.workspace_id \
              JOIN organizations AS o ON o.id = w.org_id \
              WHERE fc.id = ",
        )
        .bind(Id(card_id))
        .push_bind(" AND fc.workspace_id = ", Id(workspace_id))
        .push_bind(" AND fc.user_id = ", Id(user_id))
        .push_bind(" AND fc.org_id = ", org.clone())
        .push_bind(" AND w.org_id = ", org)
        .push(" AND w.deleted_at IS NULL AND o.deleted_at IS NULL")
        .push(&scope.same_organization(&[("fc", "w")]));
    scope
        .first(sql)
        .await?
        .ok_or_else(|| StoreError::not_found("fsrs card"))
}

async fn count_user_cards(
    scope: &mut Scope<'_>,
    workspace_id: &str,
    user_id: &str,
    org: Param,
    now_ms: i64,
) -> Result<(u64, u64), StoreError> {
    let mut sql = scope.sql("SELECT COALESCE(SUM(CASE WHEN fc.due_at <= ");
    sql.bind(Time(now_ms))
        .push(
            " THEN 1 ELSE 0 END), 0)::BIGINT, COUNT(*)::BIGINT \
              FROM fsrs_cards AS fc \
              JOIN workspaces AS w ON w.id = fc.workspace_id \
              JOIN organizations AS o ON o.id = w.org_id \
              WHERE fc.workspace_id = ",
        )
        .bind(Id(workspace_id))
        .push_bind(" AND fc.user_id = ", Id(user_id))
        .push_bind(" AND fc.org_id = ", org.clone())
        .push_bind(" AND w.org_id = ", org)
        .push(" AND w.deleted_at IS NULL AND o.deleted_at IS NULL")
        .push(&scope.same_organization(&[("fc", "w")]));
    let row = scope
        .fetch_optional(sql)
        .await?
        .ok_or_else(|| StoreError::not_found("fsrs card counts"))?;
    let due = decode_u64(row.int(0)?, "fsrs_cards.due_count")?;
    let total = decode_u64(row.int(1)?, "fsrs_cards.total_count")?;
    Ok((due, total))
}
