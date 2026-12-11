//! Inserting personal FSRS flashcards, new or with the schedule they start from (an
//! imported deck's cards keep where their reviews left them).

use fvoci_model::fsrs::{FsrsCard, FsrsSnapshot, FsrsState, NewFsrsCard, SeededFsrsCard};
use fvoci_model::{is_id, new_id};

use super::write::{check_card_cap, hold_live_learner};
use crate::Store;
use crate::db::{Id, OptId, OptTime, Param, Scope, Time};
use crate::entitlements::require_fsrs;
use crate::error::StoreError;

/// The schedule of a card that starts new: due now, never reviewed.
const fn new_schedule(now_ms: i64) -> FsrsSnapshot {
    FsrsSnapshot {
        state: FsrsState::New,
        stability: 0.0,
        difficulty: 0.0,
        elapsed_days: 0.0,
        scheduled_days: 0.0,
        reps: 0,
        lapses: 0,
        due_at: now_ms,
        last_review_at: None,
    }
}

impl Store {
    /// Creates a batch of personal FSRS flashcards atomically, each with the schedule it
    /// starts from (`None` starts new), enforcing `can_use_fsrs` and the per-user cap as
    /// [`Store::create_fsrs_cards_batch`] does: the learner is held first, so a batch and
    /// any other write of the same learner are one after the other.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::OverPlan`] (`Capability::CanUseFsrs`), [`StoreError::Refused`]
    /// past the cap, [`StoreError::NotFound`] when the learner is no longer live, a
    /// missing reference for a deck container that is gone, or [`StoreError::Database`].
    pub async fn create_seeded_fsrs_cards(
        &self,
        workspace_id: &str,
        user_id: &str,
        cards: &[SeededFsrsCard],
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
            for seeded in cards {
                let card = insert_card_row(
                    scope,
                    (workspace_id, user_id),
                    org.clone(),
                    &seeded.card,
                    seeded.schedule.as_ref(),
                    now_ms,
                )
                .await?;
                inserted.push(card);
            }
            Ok(inserted)
        })
        .await
    }
}

/// Inserts one card of `user_id` in `workspace_id`, starting from `schedule` (new when
/// `None`), made at `now_ms`.
pub(crate) async fn insert_card_row(
    scope: &mut Scope<'_>,
    (workspace_id, user_id): (&str, &str),
    org: Param,
    new: &NewFsrsCard,
    schedule: Option<&FsrsSnapshot>,
    now_ms: i64,
) -> Result<FsrsCard, StoreError> {
    let id = new_id();
    let start = schedule.copied().unwrap_or_else(|| new_schedule(now_ms));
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
        .push_bind(", ", i64::from(start.state.code()))
        .push_bind(", ", start.stability)
        .push_bind(", ", start.difficulty)
        .push_bind(", ", start.elapsed_days)
        .push_bind(", ", start.scheduled_days)
        .push_bind(", ", i64::from(start.reps))
        .push_bind(", ", i64::from(start.lapses))
        .push_bind(", ", Time(start.due_at))
        .push_bind(", ", OptTime(start.last_review_at))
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
        state: start.state,
        stability: start.stability,
        difficulty: start.difficulty,
        elapsed_days: start.elapsed_days,
        scheduled_days: start.scheduled_days,
        reps: start.reps,
        lapses: start.lapses,
        due_at: start.due_at,
        last_review_at: start.last_review_at,
        created_at: now_ms,
        updated_at: now_ms,
    })
}
