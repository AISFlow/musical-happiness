//! Personal FSRS flashcards (`fsrs_cards`) and review logs (`fsrs_review_logs`).
//!
//! Every read and write is strictly scoped to the calling learner (`user_id`), the
//! workspace (`workspace_id`), and the handle's organization (`org_id` + `org_wall` RLS).
//! Plan gating (`can_use_fsrs`) is enforced on creation, batch import, editing, and
//! scheduled review mutations; reading, exporting, and deleting existing cards remain
//! available after a plan downgrade.

mod write;

use fvoci_model::fsrs::{
    FsrsCard, FsrsCardFilter, FsrsCardKind, FsrsRating, FsrsReviewLog, FsrsSourceAnchor,
    FsrsSourceKind, FsrsState,
};
use fvoci_model::is_id;

use crate::Store;
use crate::db::{FromRow, Id, Param, Row, Scope, Time};
use crate::entitlements::can_use_fsrs;
use crate::error::StoreError;

pub(super) const CARD_COLUMNS: &str = "\
    fc.id, fc.workspace_id, fc.deck_container_id, fc.card_kind, fc.front, fc.back, \
    CAST(fc.cloze_index AS BIGINT), fc.tags, fc.source_kind, fc.source_container_id, \
    fc.source_target_id, CAST(fc.source_page_number AS BIGINT), fc.source_section_anchor, \
    fc.source_quote, CAST(fc.state AS BIGINT), fc.stability, fc.difficulty, \
    fc.elapsed_days, fc.scheduled_days, CAST(fc.reps AS BIGINT), CAST(fc.lapses AS BIGINT), \
    fc.due_at, fc.last_review_at, fc.created_at, fc.updated_at";

const MAX_LIST_LIMIT: u32 = 500;
const DEFAULT_LIST_LIMIT: u32 = 100;
const MAX_EXPORT_CARDS: i64 = 20_000;

impl Store {
    /// Lists the calling learner's personal FSRS cards in `workspace_id`, returning the
    /// filtered page, workspace-wide due/total counts, and whether the org's plan
    /// currently enables `can_use_fsrs`.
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
        self.with_conn(async |scope| {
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
        if !is_id(workspace_id) || !is_id(user_id) {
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
                .push(&scope.same_organization(&[("fc", "w")]));
            if let Some(deck_id) = deck_container_id {
                sql.push_bind(" AND fc.deck_container_id = ", Id(deck_id));
            }
            sql.push_bind(
                " ORDER BY fc.created_at ASC, fc.id ASC LIMIT ",
                MAX_EXPORT_CARDS,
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
                "SELECT id, card_id, CAST(rating AS BIGINT), CAST(state_before AS BIGINT), \
                 CAST(state_after AS BIGINT), stability_before, stability_after, \
                 difficulty_before, difficulty_after, elapsed_days, scheduled_days, reviewed_at \
                 FROM fsrs_review_logs WHERE card_id = ",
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

pub(super) async fn fetch_owned_card(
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

impl FromRow for FsrsCard {
    fn from_row(row: &Row) -> Result<Self, StoreError> {
        let card_kind =
            row.text(3)?
                .parse::<FsrsCardKind>()
                .map_err(|error| StoreError::Corrupt {
                    column: "fsrs_cards.card_kind",
                    reason: error.to_string(),
                })?;
        let tags = decode_tags(&row.json(7, "fsrs_cards.tags")?)?;
        let source = decode_source(row)?;
        let state_raw = decode_i16(row.int(14)?, "fsrs_cards.state")?;
        let state = FsrsState::from_code(state_raw).map_err(|error| StoreError::Corrupt {
            column: "fsrs_cards.state",
            reason: error.to_string(),
        })?;
        Ok(Self {
            id: row.id(0)?,
            workspace_id: row.id(1)?,
            deck_container_id: row.opt_id(2)?,
            card_kind,
            front: row.text(4)?,
            back: row.text(5)?,
            cloze_index: decode_i32(row.int(6)?, "fsrs_cards.cloze_index")?,
            tags,
            source,
            state,
            stability: row.float(15)?,
            difficulty: row.float(16)?,
            elapsed_days: row.float(17)?,
            scheduled_days: row.float(18)?,
            reps: decode_i32(row.int(19)?, "fsrs_cards.reps")?,
            lapses: decode_i32(row.int(20)?, "fsrs_cards.lapses")?,
            due_at: row.time(21)?,
            last_review_at: row.opt_time(22)?,
            created_at: row.time(23)?,
            updated_at: row.time(24)?,
        })
    }
}

impl FromRow for FsrsReviewLog {
    fn from_row(row: &Row) -> Result<Self, StoreError> {
        let rating_raw = decode_i16(row.int(2)?, "fsrs_review_logs.rating")?;
        let rating = FsrsRating::from_code(rating_raw).map_err(|error| StoreError::Corrupt {
            column: "fsrs_review_logs.rating",
            reason: error.to_string(),
        })?;
        let state_before_raw = decode_i16(row.int(3)?, "fsrs_review_logs.state_before")?;
        let state_before =
            FsrsState::from_code(state_before_raw).map_err(|error| StoreError::Corrupt {
                column: "fsrs_review_logs.state_before",
                reason: error.to_string(),
            })?;
        let state_after_raw = decode_i16(row.int(4)?, "fsrs_review_logs.state_after")?;
        let state_after =
            FsrsState::from_code(state_after_raw).map_err(|error| StoreError::Corrupt {
                column: "fsrs_review_logs.state_after",
                reason: error.to_string(),
            })?;
        Ok(Self {
            id: row.id(0)?,
            card_id: row.id(1)?,
            rating,
            state_before,
            state_after,
            stability_before: row.float(5)?,
            stability_after: row.float(6)?,
            difficulty_before: row.float(7)?,
            difficulty_after: row.float(8)?,
            elapsed_days: row.float(9)?,
            scheduled_days: row.float(10)?,
            reviewed_at: row.time(11)?,
        })
    }
}

fn decode_tags(value: &serde_json::Value) -> Result<Vec<String>, StoreError> {
    let items = value.as_array().ok_or_else(|| StoreError::Corrupt {
        column: "fsrs_cards.tags",
        reason: "tags must be a JSON array".to_owned(),
    })?;
    let mut tags = Vec::with_capacity(items.len());
    for item in items {
        let tag = item.as_str().ok_or_else(|| StoreError::Corrupt {
            column: "fsrs_cards.tags",
            reason: "tag entry must be a string".to_owned(),
        })?;
        tags.push(tag.to_owned());
    }
    Ok(tags)
}

fn decode_source(row: &Row) -> Result<Option<FsrsSourceAnchor>, StoreError> {
    let Some(kind_raw) = row.opt_text(8)? else {
        return Ok(None);
    };
    let kind = kind_raw
        .parse::<FsrsSourceKind>()
        .map_err(|error| StoreError::Corrupt {
            column: "fsrs_cards.source_kind",
            reason: error.to_string(),
        })?;
    let target_id = row.opt_text(10)?.ok_or_else(|| StoreError::Corrupt {
        column: "fsrs_cards.source_target_id",
        reason: "source_target_id missing when source_kind is set".to_owned(),
    })?;
    let page_number = row
        .opt_int(11)?
        .map(|val| decode_i32(val, "fsrs_cards.source_page_number"))
        .transpose()?;
    Ok(Some(FsrsSourceAnchor {
        kind,
        container_id: row.opt_id(9)?,
        target_id,
        page_number,
        section_anchor: row.text(12)?,
        quote: row.text(13)?,
    }))
}

fn decode_i16(value: i64, column: &'static str) -> Result<i16, StoreError> {
    i16::try_from(value).map_err(|_| StoreError::Corrupt {
        column,
        reason: format!("value {value} out of i16 range"),
    })
}

fn decode_i32(value: i64, column: &'static str) -> Result<i32, StoreError> {
    i32::try_from(value).map_err(|_| StoreError::Corrupt {
        column,
        reason: format!("value {value} out of i32 range"),
    })
}

pub(super) fn decode_u64(value: i64, column: &'static str) -> Result<u64, StoreError> {
    u64::try_from(value).map_err(|_| StoreError::Corrupt {
        column,
        reason: format!("value {value} out of u64 range"),
    })
}
