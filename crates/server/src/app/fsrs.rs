//! Personal FSRS flashcards, deterministic scheduling, source-anchor verification,
//! and bounded Anki `.tsv` import/export.
//!
//! Personal FSRS mutations emit no websocket broadcasts, no search index updates,
//! no webhooks, and no audit log entries so a learner's private review state never
//! leaks beyond their own session.

use fvoci_model::fsrs::{
    ANKI_TSV_MAX_BYTES, AnkiImportResult, AnkiTsvError, FsrsCard, FsrsCardFilter, FsrsCardList,
    FsrsCardView, FsrsExportCursor, FsrsRating, FsrsSourceAnchor, FsrsSourceJump, FsrsSourceKind,
    FsrsState, ImportAnkiTsvRequest, NewFsrsCard, PatchFsrsCard, ReviewedFsrsCard, parse_anki_tsv,
};
use fvoci_model::{BlockType, CleanFilename, ContainerKind, WorkspaceRole, is_id};

use super::App;
use crate::error::{AppError, ErrorKind};

const DEFAULT_EXPORT_NAME: &str = "fsrs-cards.tsv";

/// One learner's FSRS cards in a workspace, counted at one moment.
#[derive(Debug)]
pub(crate) struct FsrsCounts {
    pub(crate) due_count: u64,
    pub(crate) total_count: u64,
    pub(crate) can_use_fsrs: bool,
    /// Of the deck asked for, or of all: a state, the cards in it, and those of them due.
    pub(crate) by_state: Vec<(FsrsState, u64, u64)>,
}

impl App {
    /// Lists the caller's personal FSRS cards in `workspace_id`, attaching backend-computed
    /// next-interval previews for all four ratings (`again`, `hard`, `good`, `easy`).
    ///
    /// # Errors
    ///
    /// Returns the store's error if the query fails.
    pub async fn list_my_fsrs_cards(
        &self,
        workspace_id: &str,
        user_id: &str,
        filter: &FsrsCardFilter,
        now_ms: i64,
    ) -> Result<FsrsCardList, AppError> {
        let (rows, due_count, total_count, can_use_fsrs) = self
            .store()
            .list_my_fsrs_cards(workspace_id, user_id, filter, now_ms)
            .await?;
        let cards = rows
            .into_iter()
            .map(|card| card.into_view(now_ms))
            .collect();
        Ok(FsrsCardList {
            cards,
            due_count,
            total_count,
            can_use_fsrs,
        })
    }

    /// Counts the caller's personal FSRS cards in `workspace_id`, and by their state those
    /// of its deck `deck_container_id`, or all of them.
    ///
    /// # Errors
    ///
    /// Returns the store's error if the query fails.
    pub(crate) async fn count_my_fsrs_cards(
        &self,
        (workspace_id, user_id): (&str, &str),
        deck_container_id: Option<&str>,
        now_ms: i64,
    ) -> Result<FsrsCounts, AppError> {
        let (by_state, due_count, total_count, can_use_fsrs) = self
            .store()
            .count_my_fsrs_cards(workspace_id, user_id, deck_container_id, now_ms)
            .await?;
        Ok(FsrsCounts {
            due_count,
            total_count,
            can_use_fsrs,
            by_state,
        })
    }

    /// Creates one personal FSRS flashcard after verifying live read permission on any
    /// referenced deck container or source anchor (never allowing `Diary` sources).
    ///
    /// # Errors
    ///
    /// Returns 403 (`plan_limit`) when `can_use_fsrs` is disabled on the org's plan,
    /// 404 when a referenced deck container or source anchor is unreadable or missing,
    /// and 400 when validation or card caps fail.
    pub async fn create_fsrs_card(
        &self,
        workspace_id: &str,
        user_id: &str,
        new: &NewFsrsCard,
        now_ms: i64,
    ) -> Result<FsrsCardView, AppError> {
        if let Some(deck_id) = new.deck_container_id.as_deref() {
            require_readable_linked_container(self, user_id, deck_id, "deck container").await?;
        }
        if let Some(anchor) = new.source.as_ref() {
            verify_source_anchor_exists(self, (workspace_id, user_id), anchor).await?;
        }
        let card = self
            .store()
            .create_fsrs_card(workspace_id, user_id, new, now_ms)
            .await?;
        Ok(card.into_view(now_ms))
    }

    /// Edits an existing personal FSRS flashcard owned by `user_id`.
    ///
    /// # Errors
    ///
    /// Returns 403 (`plan_limit`) when `can_use_fsrs` is disabled, 404 when the card is
    /// not found for `user_id`, and 400 when the patch fails validation.
    pub async fn patch_fsrs_card(
        &self,
        workspace_id: &str,
        user_id: &str,
        card_id: &str,
        patch: &PatchFsrsCard,
        now_ms: i64,
    ) -> Result<FsrsCardView, AppError> {
        let existing = self
            .store()
            .get_my_fsrs_card(workspace_id, user_id, card_id)
            .await?;
        let change =
            patch.check_request(existing.card_kind, &existing.front, existing.cloze_index)?;
        let updated = self
            .store()
            .patch_fsrs_card(workspace_id, user_id, card_id, &change, now_ms)
            .await?;
        Ok(updated.into_view(now_ms))
    }

    /// Permanently deletes one personal FSRS flashcard owned by `user_id`. Allowed even
    /// after plan downgrade.
    ///
    /// # Errors
    ///
    /// Returns 404 when the card does not belong to `user_id` in `workspace_id`.
    pub async fn delete_fsrs_card(
        &self,
        workspace_id: &str,
        user_id: &str,
        card_id: &str,
    ) -> Result<(), AppError> {
        self.store()
            .delete_fsrs_card(workspace_id, user_id, card_id)
            .await?;
        Ok(())
    }

    /// Records one deterministic FSRS-5 recall rating (`again`, `hard`, `good`, `easy`),
    /// returning the updated card with recomputed next-interval previews and the review log.
    ///
    /// # Errors
    ///
    /// Returns 403 (`plan_limit`) when `can_use_fsrs` is disabled, or 404 when the card
    /// does not belong to `user_id` in `workspace_id`.
    pub async fn review_fsrs_card(
        &self,
        workspace_id: &str,
        user_id: &str,
        card_id: &str,
        rating: FsrsRating,
    ) -> Result<ReviewedFsrsCard, AppError> {
        let (card, log) = self
            .store()
            .review_fsrs_card(workspace_id, user_id, card_id, rating)
            .await?;
        let reviewed_at = log.reviewed_at;
        Ok(ReviewedFsrsCard {
            card: card.into_view(reviewed_at),
            log,
        })
    }

    /// Re-verifies live read permission on the flashcard's source anchor for 1-click jump.
    ///
    /// When the source was deleted or the caller's read access was revoked, returns a
    /// uniform `{ available: false, reason: "unavailable" }` without leaking hidden titles,
    /// quotes, or distinguishing deletion from revocation.
    ///
    /// # Errors
    ///
    /// Returns 404 when `card_id` is not owned by `user_id` in `workspace_id`.
    pub async fn resolve_fsrs_card_source(
        &self,
        workspace_id: &str,
        user_id: &str,
        card_id: &str,
    ) -> Result<FsrsSourceJump, AppError> {
        let card = self
            .store()
            .get_my_fsrs_card(workspace_id, user_id, card_id)
            .await?;
        let Some(anchor) = card.source.as_ref() else {
            return Ok(FsrsSourceJump::unavailable("no_source"));
        };
        resolve_live_anchor(self, (workspace_id, user_id), anchor).await
    }

    /// Parses and imports an Anki-compatible `.tsv` deck under hard byte/row/column bounds
    /// into personal FSRS cards for `user_id`.
    ///
    /// # Errors
    ///
    /// Returns 413 when the TSV exceeds 2 MiB, 400 on format/bound errors, 403 (`plan_limit`)
    /// when `can_use_fsrs` is disabled, or 404 when `deck_container_id` is unreadable.
    pub async fn import_anki_tsv(
        &self,
        workspace_id: &str,
        user_id: &str,
        request: ImportAnkiTsvRequest,
        now_ms: i64,
    ) -> Result<AnkiImportResult, AppError> {
        // Check `can_use_fsrs` before parsing or checking empty payloads so non-entitled
        // plans cannot spend server CPU on 2 MiB TSV bodies or bypass gating on empty files.
        self.store().check_can_use_fsrs().await?;
        let deck_id = request
            .deck_container_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        if let Some(cid) = deck_id.as_deref() {
            if !is_id(cid) {
                return Err(AppError::bad_request("deckContainerId must be a UUID")
                    .with_field("deckContainerId"));
            }
            require_readable_linked_container(self, user_id, cid, "deck container").await?;
        }
        if request.content.len() > ANKI_TSV_MAX_BYTES {
            return Err(anki_tsv_error(AnkiTsvError::TooLarge {
                limit: ANKI_TSV_MAX_BYTES,
            }));
        }
        let content = request.content;
        let parsed =
            tokio::task::spawn_blocking(move || parse_anki_tsv(&content, deck_id.as_deref()))
                .await
                .map_err(|error| {
                    AppError::internal(format_args!("Anki TSV parser task failed: {error}"))
                })?
                .map_err(anki_tsv_error)?;
        let created = self
            .store()
            .create_fsrs_cards_batch(workspace_id, user_id, &parsed.cards, now_ms)
            .await?;
        let views: Vec<FsrsCardView> = created
            .into_iter()
            .map(|card| card.into_view(now_ms))
            .collect();
        Ok(AnkiImportResult {
            imported_count: views.len(),
            skipped_count: parsed.skipped_count,
            warnings: parsed.warnings,
            cards: views,
        })
    }

    /// Validates `deck_container_id` and resolves the download filename before starting a
    /// streamed Anki `.tsv` export. Always allowed even after plan downgrade.
    ///
    /// # Errors
    ///
    /// Returns 400 if `deck_container_id` is malformed, or the store's error on read failure.
    pub async fn prepare_anki_tsv_export(
        &self,
        user_id: &str,
        deck_container_id: Option<&str>,
    ) -> Result<CleanFilename, AppError> {
        let filename_raw = if let Some(cid) = deck_container_id {
            if !is_id(cid) {
                return Err(AppError::bad_request("deckContainerId must be a UUID")
                    .with_parameter("deckContainerId"));
            }
            match self.container_read(user_id, cid).await? {
                Some(container) if !container.title.trim().is_empty() => {
                    format!("{}.tsv", container.title.trim())
                }
                _ => DEFAULT_EXPORT_NAME.to_owned(),
            }
        } else {
            DEFAULT_EXPORT_NAME.to_owned()
        };
        CleanFilename::parse(&filename_raw)
            .or_else(|_| CleanFilename::parse(DEFAULT_EXPORT_NAME))
            .map_err(|error| AppError::internal(format_args!("invalid export filename: {error}")))
    }

    /// Reads one keyset-paginated slice of the caller's personal FSRS flashcards for
    /// bounded-memory streaming `.tsv` export.
    ///
    /// # Errors
    ///
    /// Returns the store's error on read failure.
    pub async fn export_anki_tsv_page(
        &self,
        workspace_id: &str,
        user_id: &str,
        deck_container_id: Option<&str>,
        after: Option<&FsrsExportCursor>,
        limit: i64,
    ) -> Result<Vec<FsrsCard>, AppError> {
        Ok(self
            .store()
            .list_exportable_fsrs_cards_page(workspace_id, user_id, deck_container_id, after, limit)
            .await?)
    }

    /// Lists the caller's personal FSRS cards anchored to a specific `source_kind` and
    /// `target_ids`, returning views with backend-computed next-interval previews.
    ///
    /// # Errors
    ///
    /// Returns the store's error if the query fails.
    pub async fn list_my_fsrs_cards_for_targets(
        &self,
        workspace_id: &str,
        user_id: &str,
        source_kind: FsrsSourceKind,
        target_ids: &[String],
        now_ms: i64,
    ) -> Result<Vec<FsrsCardView>, AppError> {
        let cards = self
            .store()
            .list_my_fsrs_cards_for_targets(workspace_id, user_id, source_kind, target_ids)
            .await?;
        Ok(cards
            .into_iter()
            .map(|card| card.into_view(now_ms))
            .collect())
    }
}

pub(super) async fn require_readable_linked_container(
    app: &App,
    user_id: &str,
    container_id: &str,
    what: &'static str,
) -> Result<fvoci_model::Container, AppError> {
    let container = app
        .container_read(user_id, container_id)
        .await?
        .ok_or_else(|| AppError::not_found(what))?;
    if container.kind == ContainerKind::Diary {
        return Err(AppError::not_found(what));
    }
    Ok(container)
}

async fn verify_source_anchor_exists(
    app: &App,
    (workspace_id, user_id): (&str, &str),
    anchor: &FsrsSourceAnchor,
) -> Result<(), AppError> {
    let jump = resolve_live_anchor(app, (workspace_id, user_id), anchor).await?;
    if jump.available {
        Ok(())
    } else {
        Err(AppError::not_found("source"))
    }
}

async fn resolve_live_anchor(
    app: &App,
    (workspace_id, user_id): (&str, &str),
    anchor: &FsrsSourceAnchor,
) -> Result<FsrsSourceJump, AppError> {
    match anchor.kind {
        // An item of the workspace's reader, which a guest does not reach.
        FsrsSourceKind::Reader => {
            let role = app.actor(user_id, workspace_id).await?.workspace;
            if role.is_none_or(|role| role == WorkspaceRole::Guest) {
                return Ok(FsrsSourceJump::unavailable("unavailable"));
            }
            let store = app.store();
            let title = store.reader_item_title(workspace_id, &anchor.target_id);
            let Some(title) = title.await? else {
                return Ok(FsrsSourceJump::unavailable("unavailable"));
            };
            Ok(available_jump(anchor, None, Some(title), None))
        }
        FsrsSourceKind::Wiki | FsrsSourceKind::Card | FsrsSourceKind::Unit => {
            let Some(cid) = anchor.container_id.as_deref() else {
                return Ok(FsrsSourceJump::unavailable("unavailable"));
            };
            let Some(container) = app.container_read(user_id, cid).await? else {
                return Ok(FsrsSourceJump::unavailable("unavailable"));
            };
            let (expected_kind, expected_block) = match anchor.kind {
                FsrsSourceKind::Wiki => (ContainerKind::Wiki, BlockType::Page),
                FsrsSourceKind::Card => (ContainerKind::Board, BlockType::Card),
                FsrsSourceKind::Unit => (ContainerKind::Course, BlockType::Unit),
                FsrsSourceKind::File | FsrsSourceKind::Paper | FsrsSourceKind::Reader => {
                    unreachable!()
                }
            };
            if container.kind != expected_kind {
                return Ok(FsrsSourceJump::unavailable("unavailable"));
            }
            let block = match app
                .block_of_board(cid, &anchor.target_id, expected_block)
                .await
            {
                Ok(block) => block,
                Err(error)
                    if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::Forbidden) =>
                {
                    return Ok(FsrsSourceJump::unavailable("unavailable"));
                }
                Err(error) => return Err(error),
            };
            Ok(available_jump(
                anchor,
                Some(container.title),
                Some(block.title),
                None,
            ))
        }
        FsrsSourceKind::File => {
            let Some(cid) = anchor.container_id.as_deref() else {
                return Ok(FsrsSourceJump::unavailable("unavailable"));
            };
            let Some(container) = app.container_read(user_id, cid).await? else {
                return Ok(FsrsSourceJump::unavailable("unavailable"));
            };
            if container.kind == ContainerKind::Diary {
                return Ok(FsrsSourceJump::unavailable("unavailable"));
            }
            let Some(record) = app.file_record(cid, &anchor.target_id).await? else {
                return Ok(FsrsSourceJump::unavailable("unavailable"));
            };
            Ok(available_jump(
                anchor,
                Some(container.title),
                Some(record.name),
                Some(record.size),
            ))
        }
        FsrsSourceKind::Paper => {
            let container_title = if let Some(cid) = anchor.container_id.as_deref() {
                let Some(container) = app.container_read(user_id, cid).await? else {
                    return Ok(FsrsSourceJump::unavailable("unavailable"));
                };
                if container.kind == ContainerKind::Diary {
                    return Ok(FsrsSourceJump::unavailable("unavailable"));
                }
                Some(container.title)
            } else {
                None
            };
            Ok(available_jump(anchor, container_title, None, None))
        }
    }
}

fn available_jump(
    anchor: &FsrsSourceAnchor,
    container_title: Option<String>,
    target_title: Option<String>,
    file_size: Option<i64>,
) -> FsrsSourceJump {
    FsrsSourceJump {
        available: true,
        reason: None,
        source_kind: Some(anchor.kind),
        container_id: anchor.container_id.clone(),
        target_id: Some(anchor.target_id.clone()),
        container_title,
        target_title,
        file_size,
        page_number: anchor.page_number,
        section_anchor: (!anchor.section_anchor.is_empty()).then(|| anchor.section_anchor.clone()),
        quote: (!anchor.quote.is_empty()).then(|| anchor.quote.clone()),
    }
}

fn anki_tsv_error(error: AnkiTsvError) -> AppError {
    match error {
        AnkiTsvError::TooLarge { .. } => {
            AppError::payload_too_large(u64::try_from(ANKI_TSV_MAX_BYTES).unwrap_or(u64::MAX))
        }
        other => AppError::bad_request(other.to_string()).with_field("content"),
    }
}
