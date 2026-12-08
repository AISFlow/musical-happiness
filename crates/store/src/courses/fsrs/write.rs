//! Transactional write operations for personal FSRS flashcards (`fsrs_cards`, `fsrs_review_logs`).
//!
//! All write transactions acquire locks strictly in [`LockRank`] order:
//! `Workspace -> WorkspaceMembers -> Users (FOR NO KEY UPDATE) -> OrgPlan (require_fsrs)`,
//! preventing both cross-operation deadlocks with workspace/account erasure and per-user
//! cap/review TOCTOU races.

use fvoci_model::fsrs::{
    DEFAULT_DESIRED_RETENTION, FSRS_MAX_CARDS_PER_USER_WORKSPACE, FsrsCard, FsrsCardChange,
    FsrsRating, FsrsReviewLog, FsrsSnapshot, FsrsState, NewFsrsCard, check_cloze_front_and_index,
    schedule_review,
};
use fvoci_model::{RefusalReason, Refusals, is_id, new_id};

use super::{decode_u64, fetch_owned_card};
use crate::Store;
use crate::db::{Id, LockRank, OptId, OptTime, Param, RowLock, Scope, Time};
use crate::entitlements::require_fsrs;
use crate::error::StoreError;

impl Store {
    /// Creates one personal FSRS flashcard in `workspace_id`, enforcing `can_use_fsrs`
    /// and the per-user workspace card cap (`20,000`).
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::OverPlan`] (`Capability::CanUseFsrs`) if the organization's
    /// plan disables FSRS, [`StoreError::Refused`] if the card cap would be exceeded,
    /// [`StoreError::NotFound`] if the workspace or membership is no longer live, and
    /// [`StoreError::Database`] on SQL failure.
    pub async fn create_fsrs_card(
        &self,
        workspace_id: &str,
        user_id: &str,
        new: &NewFsrsCard,
        now_ms: i64,
    ) -> Result<FsrsCard, StoreError> {
        let mut created = self
            .create_fsrs_cards_batch(workspace_id, user_id, std::slice::from_ref(new), now_ms)
            .await?;
        created
            .pop()
            .ok_or_else(|| StoreError::not_found("fsrs card"))
    }

    /// Creates a batch of personal FSRS flashcards atomically (used by single-card creation
    /// and bounded Anki `.tsv` import), enforcing `can_use_fsrs` and the per-user cap.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::OverPlan`] (`Capability::CanUseFsrs`), [`StoreError::Refused`],
    /// [`StoreError::NotFound`], or [`StoreError::Database`].
    pub async fn create_fsrs_cards_batch(
        &self,
        workspace_id: &str,
        user_id: &str,
        cards: &[NewFsrsCard],
        now_ms: i64,
    ) -> Result<Vec<FsrsCard>, StoreError> {
        if !is_id(workspace_id) {
            return Err(StoreError::InvalidId(workspace_id.to_owned()));
        }
        if !is_id(user_id) {
            return Err(StoreError::InvalidId(user_id.to_owned()));
        }
        self.transaction(async |scope| {
            let org = scope.org()?;
            hold_live_learner(scope, workspace_id, user_id, org.clone()).await?;
            require_fsrs(scope).await?;
            if cards.is_empty() {
                return Ok(Vec::new());
            }
            check_card_cap(scope, workspace_id, user_id, org.clone(), cards.len()).await?;

            let mut inserted = Vec::with_capacity(cards.len());
            for new in cards {
                let card =
                    insert_card_row(scope, workspace_id, user_id, org.clone(), new, now_ms).await?;
                inserted.push(card);
            }
            Ok(inserted)
        })
        .await
    }

    /// Updates the editable fields (`front`, `back`, `cloze_index`, `tags`) of an existing
    /// personal FSRS card owned by `user_id`. Enforces `can_use_fsrs`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::OverPlan`] (`Capability::CanUseFsrs`), [`StoreError::NotFound`],
    /// or [`StoreError::Database`].
    pub async fn patch_fsrs_card(
        &self,
        workspace_id: &str,
        user_id: &str,
        card_id: &str,
        change: &FsrsCardChange,
        now_ms: i64,
    ) -> Result<FsrsCard, StoreError> {
        if !is_id(workspace_id) || !is_id(user_id) || !is_id(card_id) {
            return Err(StoreError::not_found("fsrs card"));
        }
        self.transaction(async |scope| {
            let org = scope.org()?;
            hold_live_learner(scope, workspace_id, user_id, org.clone()).await?;
            require_fsrs(scope).await?;
            let current =
                fetch_owned_card(scope, workspace_id, user_id, card_id, org.clone()).await?;
            let next_front = change.front.as_deref().unwrap_or(&current.front);
            let next_back = change.back.as_deref().unwrap_or(&current.back);
            let next_cloze = change.cloze_index.unwrap_or(current.cloze_index);
            let next_tags = change.tags.as_ref().unwrap_or(&current.tags);
            check_cloze_front_and_index(current.card_kind, next_front, next_cloze)
                .map_err(StoreError::Refused)?;

            let mut sql = scope.sql("UPDATE fsrs_cards SET front = ");
            sql.changing_no_access()
                .bind(next_front)
                .push_bind(", back = ", next_back)
                .push_bind(", cloze_index = ", i64::from(next_cloze))
                .push_bind(", tags = ", Param::jsonb(next_tags)?)
                .push_bind(", updated_at = ", Time(now_ms))
                .push_bind(" WHERE id = ", Id(card_id))
                .push_bind(" AND workspace_id = ", Id(workspace_id))
                .push_bind(" AND user_id = ", Id(user_id))
                .push_bind(" AND org_id = ", org.clone());
            let affected = scope.execute(sql).await?;
            if affected == 0 {
                return Err(StoreError::not_found("fsrs card"));
            }
            fetch_owned_card(scope, workspace_id, user_id, card_id, org).await
        })
        .await
    }

    /// Permanently deletes one personal FSRS flashcard owned by `user_id` (along with its
    /// review logs via cascading FK). Always allowed even after plan downgrade.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the card does not exist for this caller and
    /// workspace, or [`StoreError::Database`].
    pub async fn delete_fsrs_card(
        &self,
        workspace_id: &str,
        user_id: &str,
        card_id: &str,
    ) -> Result<(), StoreError> {
        if !is_id(workspace_id) || !is_id(user_id) || !is_id(card_id) {
            return Err(StoreError::not_found("fsrs card"));
        }
        self.transaction(async |scope| {
            let org = scope.org()?;
            let mut sql = scope.sql("DELETE FROM fsrs_cards WHERE id = ");
            sql.changing_no_access()
                .bind(Id(card_id))
                .push_bind(" AND workspace_id = ", Id(workspace_id))
                .push_bind(" AND user_id = ", Id(user_id))
                .push_bind(" AND org_id = ", org);
            if scope.execute(sql).await? == 0 {
                return Err(StoreError::not_found("fsrs card"));
            }
            Ok(())
        })
        .await
    }

    /// Applies one deterministic FSRS-5 recall rating to `card_id` using the store's
    /// monotonic clock inside the serialized learner transaction (clamped to
    /// `>= last_review_at`), atomically updating `fsrs_cards` and inserting an immutable
    /// `fsrs_review_logs` row. Enforces `can_use_fsrs`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::OverPlan`] (`Capability::CanUseFsrs`), [`StoreError::NotFound`],
    /// or [`StoreError::Database`].
    pub async fn review_fsrs_card(
        &self,
        workspace_id: &str,
        user_id: &str,
        card_id: &str,
        rating: FsrsRating,
    ) -> Result<(FsrsCard, FsrsReviewLog), StoreError> {
        self.review_fsrs_card_inner(workspace_id, user_id, card_id, rating, None)
            .await
    }

    /// Applies one deterministic FSRS-5 recall rating to `card_id` at an explicit timestamp
    /// (clamped to `>= last_review_at` inside the serialized learner transaction).
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::OverPlan`] (`Capability::CanUseFsrs`), [`StoreError::NotFound`],
    /// or [`StoreError::Database`].
    pub async fn review_fsrs_card_at(
        &self,
        workspace_id: &str,
        user_id: &str,
        card_id: &str,
        rating: FsrsRating,
        now_ms: i64,
    ) -> Result<(FsrsCard, FsrsReviewLog), StoreError> {
        self.review_fsrs_card_inner(workspace_id, user_id, card_id, rating, Some(now_ms))
            .await
    }

    async fn review_fsrs_card_inner(
        &self,
        workspace_id: &str,
        user_id: &str,
        card_id: &str,
        rating: FsrsRating,
        explicit_now_ms: Option<i64>,
    ) -> Result<(FsrsCard, FsrsReviewLog), StoreError> {
        if !is_id(workspace_id) || !is_id(user_id) || !is_id(card_id) {
            return Err(StoreError::not_found("fsrs card"));
        }
        self.transaction(async |scope| {
            let org = scope.org()?;
            hold_live_learner(scope, workspace_id, user_id, org.clone()).await?;
            require_fsrs(scope).await?;
            let before =
                fetch_owned_card(scope, workspace_id, user_id, card_id, org.clone()).await?;
            let raw_now = explicit_now_ms.unwrap_or_else(|| scope.now_millis());
            let review_now_ms = before
                .last_review_at
                .map_or(raw_now, |last| raw_now.max(last));
            let outcome = schedule_review(
                &before.snapshot(),
                rating,
                review_now_ms,
                DEFAULT_DESIRED_RETENTION,
            );
            let next = outcome.next;

            let mut update = scope.sql("UPDATE fsrs_cards SET state = ");
            update
                .changing_no_access()
                .bind(i64::from(next.state.code()))
                .push_bind(", stability = ", next.stability)
                .push_bind(", difficulty = ", next.difficulty)
                .push_bind(", elapsed_days = ", next.elapsed_days)
                .push_bind(", scheduled_days = ", next.scheduled_days)
                .push_bind(", reps = ", i64::from(next.reps))
                .push_bind(", lapses = ", i64::from(next.lapses))
                .push_bind(", due_at = ", Time(next.due_at))
                .push_bind(", last_review_at = ", OptTime(next.last_review_at))
                .push_bind(", updated_at = ", Time(review_now_ms))
                .push_bind(" WHERE id = ", Id(card_id))
                .push_bind(" AND workspace_id = ", Id(workspace_id))
                .push_bind(" AND user_id = ", Id(user_id))
                .push_bind(" AND org_id = ", org.clone());
            if scope.execute(update).await? == 0 {
                return Err(StoreError::not_found("fsrs card"));
            }

            let log = insert_review_log(
                scope,
                &before,
                user_id,
                rating,
                &next,
                org.clone(),
                review_now_ms,
            )
            .await?;
            let after = fetch_owned_card(scope, workspace_id, user_id, card_id, org).await?;
            Ok((after, log))
        })
        .await
    }
}

/// Locks the workspace (`KeyShare`), the caller's membership (`KeyShare`), and the caller's
/// `users` row (`FOR NO KEY UPDATE`) in strict [`LockRank`] order to verify the learner is
/// still live and serialize per-user FSRS writes against concurrent reviews, imports, and
/// account/workspace removal.
pub(crate) async fn hold_live_learner(
    scope: &mut Scope<'_>,
    workspace_id: &str,
    user_id: &str,
    org: Param,
) -> Result<(), StoreError> {
    let workspace_lock =
        scope.row_lock(LockRank::Workspace, workspace_id, RowLock::KeyShare.of("w"));
    let mut workspace_sql = scope.sql("SELECT o.kind = 'personal' AND o.owner_id = ");
    workspace_sql
        .bind(Id(user_id))
        .push(
            " FROM workspaces AS w \
              JOIN organizations AS o ON o.id = w.org_id \
              WHERE w.id = ",
        )
        .bind(Id(workspace_id))
        .push_bind(" AND w.org_id = ", org.clone())
        .push(" AND w.deleted_at IS NULL AND o.deleted_at IS NULL")
        .push_lock(workspace_lock);
    let Some(is_personal_owner) = scope.first::<bool>(workspace_sql).await? else {
        return Err(StoreError::not_found("workspace"));
    };

    let member_key = format!("{workspace_id}:{user_id}");
    let member_lock = scope.row_lock(LockRank::WorkspaceMembers, &member_key, RowLock::KeyShare);
    let mut member_sql = scope.sql("SELECT user_id FROM workspace_members WHERE workspace_id = ");
    member_sql
        .bind(Id(workspace_id))
        .push_bind(" AND user_id = ", Id(user_id))
        .push_bind(" AND org_id = ", org)
        .push_lock(member_lock);
    if scope.fetch_optional(member_sql).await?.is_none() && !is_personal_owner {
        return Err(StoreError::not_found("workspace member"));
    }

    let user_lock = scope.row_lock(LockRank::Users, user_id, RowLock::NoKeyUpdate);
    let mut user_sql = scope.sql("SELECT id FROM users WHERE id = ");
    user_sql
        .bind(Id(user_id))
        .push(" AND deleted_at IS NULL AND erased_at IS NULL")
        .push_lock(user_lock);
    if scope.fetch_optional(user_sql).await?.is_none() {
        return Err(StoreError::not_found("user"));
    }
    Ok(())
}

pub(crate) async fn check_card_cap(
    scope: &mut Scope<'_>,
    workspace_id: &str,
    user_id: &str,
    org: Param,
    adding: usize,
) -> Result<(), StoreError> {
    let mut sql = scope.sql("SELECT COUNT(*)::BIGINT FROM fsrs_cards WHERE workspace_id = ");
    sql.bind(Id(workspace_id))
        .push_bind(" AND user_id = ", Id(user_id))
        .push_bind(" AND org_id = ", org);
    let raw_count = scope
        .first::<i64>(sql)
        .await?
        .ok_or_else(|| StoreError::Corrupt {
            column: "fsrs_cards.count",
            reason: "count query returned no row".to_owned(),
        })?;
    let existing = decode_u64(raw_count, "fsrs_cards.count")?;
    let adding_u64 = u64::try_from(adding).map_err(|_| StoreError::Corrupt {
        column: "fsrs_cards.adding",
        reason: "batch size out of u64 range".to_owned(),
    })?;
    if existing.saturating_add(adding_u64) > FSRS_MAX_CARDS_PER_USER_WORKSPACE {
        let mut refused = Refusals::new();
        refused.refuse(
            "cards",
            RefusalReason::TooLong,
            format!(
                "at most {FSRS_MAX_CARDS_PER_USER_WORKSPACE} flashcards are allowed per workspace"
            ),
        );
        return Err(StoreError::Refused(refused));
    }
    Ok(())
}

pub(crate) async fn insert_card_row(
    scope: &mut Scope<'_>,
    workspace_id: &str,
    user_id: &str,
    org: Param,
    new: &NewFsrsCard,
    now_ms: i64,
) -> Result<FsrsCard, StoreError> {
    let id = new_id();
    let deck_id = new.deck_container_id.as_deref().unwrap_or("");
    let (src_kind, src_container, src_target, src_page, src_section, src_quote) =
        match new.source.as_ref() {
            Some(anchor) => (
                Some(anchor.kind.as_str().to_owned()),
                anchor.container_id.as_deref().unwrap_or(""),
                Some(anchor.target_id.clone()),
                anchor.page_number.map(i64::from),
                anchor.section_anchor.as_str(),
                anchor.quote.as_str(),
            ),
            None => (None, "", None, None, "", ""),
        };

    let mut sql = scope.sql(
        "INSERT INTO fsrs_cards \
         (id, org_id, workspace_id, user_id, deck_container_id, card_kind, front, back, \
          cloze_index, tags, source_kind, source_container_id, source_target_id, \
          source_page_number, source_section_anchor, source_quote, state, stability, \
          difficulty, elapsed_days, scheduled_days, reps, lapses, due_at, last_review_at, \
          created_at, updated_at) VALUES (",
    );
    sql.changing_no_access()
        .bind(Id(&id))
        .push_bind(", ", org)
        .push_bind(", ", Id(workspace_id))
        .push_bind(", ", Id(user_id))
        .push_bind(", ", OptId(deck_id))
        .push_bind(", ", new.card_kind.as_str())
        .push_bind(", ", new.front.as_str())
        .push_bind(", ", new.back.as_str())
        .push_bind(", ", i64::from(new.cloze_index))
        .push_bind(", ", Param::jsonb(&new.tags)?)
        .push_bind(", ", Param::OptText(src_kind))
        .push_bind(", ", OptId(src_container))
        .push_bind(", ", Param::OptText(src_target))
        .push_bind(", ", Param::OptInt(src_page))
        .push_bind(", ", src_section)
        .push_bind(", ", src_quote)
        .push_bind(", ", i64::from(FsrsState::New.code()))
        .push(", 0, 0, 0, 0, 0, 0")
        .push_bind(", ", Time(now_ms))
        .push(", NULL")
        .push_bind(", ", Time(now_ms))
        .push_bind(", ", Time(now_ms))
        .push(")");
    scope
        .execute(sql)
        .await
        .map_err(|error| error.missing_reference("deck container"))?;

    Ok(FsrsCard {
        id,
        workspace_id: workspace_id.to_owned(),
        deck_container_id: new.deck_container_id.clone(),
        card_kind: new.card_kind,
        front: new.front.clone(),
        back: new.back.clone(),
        cloze_index: new.cloze_index,
        tags: new.tags.clone(),
        source: new.source.clone(),
        state: FsrsState::New,
        stability: 0.0,
        difficulty: 0.0,
        elapsed_days: 0.0,
        scheduled_days: 0.0,
        reps: 0,
        lapses: 0,
        due_at: now_ms,
        last_review_at: None,
        created_at: now_ms,
        updated_at: now_ms,
    })
}

async fn insert_review_log(
    scope: &mut Scope<'_>,
    before: &FsrsCard,
    user_id: &str,
    rating: FsrsRating,
    next: &FsrsSnapshot,
    org: Param,
    now_ms: i64,
) -> Result<FsrsReviewLog, StoreError> {
    let log_id = new_id();
    let mut sql = scope.sql(
        "INSERT INTO fsrs_review_logs \
         (id, org_id, card_id, user_id, rating, state_before, state_after, \
          stability_before, stability_after, difficulty_before, difficulty_after, \
          elapsed_days, scheduled_days, reviewed_at) VALUES (",
    );
    sql.changing_no_access()
        .bind(Id(&log_id))
        .push_bind(", ", org)
        .push_bind(", ", Id(&before.id))
        .push_bind(", ", Id(user_id))
        .push_bind(", ", i64::from(rating.code()))
        .push_bind(", ", i64::from(before.state.code()))
        .push_bind(", ", i64::from(next.state.code()))
        .push_bind(", ", before.stability)
        .push_bind(", ", next.stability)
        .push_bind(", ", before.difficulty)
        .push_bind(", ", next.difficulty)
        .push_bind(", ", next.elapsed_days)
        .push_bind(", ", next.scheduled_days)
        .push_bind(", ", Time(now_ms))
        .push(")");
    scope.execute(sql).await?;

    Ok(FsrsReviewLog {
        id: log_id,
        card_id: before.id.clone(),
        rating,
        state_before: before.state,
        state_after: next.state,
        stability_before: before.stability,
        stability_after: next.stability,
        difficulty_before: before.difficulty,
        difficulty_after: next.difficulty,
        elapsed_days: next.elapsed_days,
        scheduled_days: next.scheduled_days,
        reviewed_at: now_ms,
    })
}
