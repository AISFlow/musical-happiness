//! Board DB AI property autofill (`App::ai_autofill_board`).
//!
//! Verifies `ContainerPermission::ManageCards` on a live non-template board, validates that
//! `propertyId` names a writable `text` or `multiSelect` property, reads each card's bounded
//! body and recent comments, generates bounded values via the organization's AI provider,
//! re-verifies edit permissions and live schema before committing all updated card values
//! atomically via [`App::patch_blocks`].

use std::collections::{HashMap, HashSet};

use fvoci_model::ai::{
    AI_AUTOFILL_COMMENTS_MAX, BoardAiAutofillItem, BoardAiAutofillRequest, BoardAiAutofillResult,
    BoardAiAutofillStatus, BoardAiAutofillValue,
};
use fvoci_model::{
    Block, BlockPatchBatch, CardPatch, CardPropertyDefinition, Container, ContainerKind, JsonMap,
    OrgKind, PropertyType, RefusalReason, Refusals,
};

use super::App;
use crate::ai::{AutofillAsk, AutofillTarget, parse_multi_select_value, parse_text_value};
use crate::app::ChangeNotification;
use crate::config::ai::ApiKey;
use crate::error::AppError;
use crate::permissions::ContainerPermission;

/// Denial message returned when a board reader lacks edit permission for AI autofill.
const AUTOFILL_DENIED: &str = "access denied to autofill board properties";

/// Context carried into per-card generation after initial authorization and validation.
struct GenerationContext<'a> {
    user_id: &'a str,
    org_id: &'a str,
    key: &'a ApiKey,
    model: &'a str,
    property: &'a CardPropertyDefinition,
    request: &'a BoardAiAutofillRequest,
    comments_by_card: &'a HashMap<String, Vec<String>>,
}

impl App {
    /// Generates and atomically writes values for one writable `text` or `multiSelect`
    /// property across `1..=20` cards on `board_id`.
    ///
    /// # Errors
    ///
    /// Returns 404 for unknown/hidden/non-board/template containers or missing cards, 403
    /// when the caller lacks edit permission or AI is disabled, 400 for invalid requests or
    /// unsupported properties, 429 (`ai_rate_limited`), 409 (`ai_refused`), or 503 for
    /// unconfigured/unavailable provider errors.
    pub async fn ai_autofill_board(
        &self,
        user_id: &str,
        kind: OrgKind,
        board_id: &str,
        request: &BoardAiAutofillRequest,
    ) -> Result<BoardAiAutofillResult, AppError> {
        let on = self.reach(user_id, board_id).await?;
        let board = on.require(ContainerPermission::ManageCards, AUTOFILL_DENIED)?;
        ensure_live_board(board)?;
        request.validate()?;
        let property = resolve_writable_property(board, &request.property_id)?;

        let initial_cards = self.cards_of_board(board_id, &request.card_ids).await?;
        ensure_no_template_cards(&initial_cards)?;

        let (key, model, provider) = self.ai_key_model_and_provider(kind).await?;
        let org_id = self.handle_org_id()?;

        self.collab().write_bodies(self, &request.card_ids).await?;
        let cards = self.cards_of_board(board_id, &request.card_ids).await?;
        let comments_by_card = self
            .store()
            .recent_card_comments(board_id, &request.card_ids, AI_AUTOFILL_COMMENTS_MAX)
            .await?;

        let ctx = GenerationContext {
            user_id,
            org_id: &org_id,
            key: &key,
            model: &model,
            property,
            request,
            comments_by_card: &comments_by_card,
        };
        let (mut items, resolved_model) = self.generate_autofill_items(&ctx, &cards).await?;

        self.commit_autofill_updates(user_id, board_id, property, &mut items)
            .await?;

        tracing::debug!(
            user_id,
            board_id,
            property_id = %request.property_id,
            preset = ?request.preset,
            card_count = items.len(),
            "AiAutofillBoard"
        );
        Ok(BoardAiAutofillResult {
            property_id: request.property_id.clone(),
            model: resolved_model,
            provider,
            items,
        })
    }

    async fn generate_autofill_items(
        &self,
        ctx: &GenerationContext<'_>,
        cards: &[Block],
    ) -> Result<(Vec<BoardAiAutofillItem>, String), AppError> {
        let mut items = Vec::with_capacity(cards.len());
        let mut resolved_model = ctx.model.to_owned();
        let mut attempted = 0usize;

        for card in cards {
            let body_text = card.body.as_ref().map_or_default(fvoci_model::Body::text);
            let comment_refs: Vec<&str> = ctx
                .comments_by_card
                .get(&card.id)
                .map_or_else(Vec::new, |list| list.iter().map(String::as_str).collect());
            if card.title.trim().is_empty()
                && body_text.trim().is_empty()
                && comment_refs.is_empty()
            {
                items.push(skipped_item(&card.id, "empty_card"));
                continue;
            }

            if let Err(error) = self.take_ai_turn(ctx.user_id, ctx.org_id) {
                if attempted == 0 {
                    return Err(error);
                }
                items.push(failed_item(&card.id, "ai_rate_limited"));
                continue;
            }
            attempted += 1;

            let prompt = build_card_prompt(ctx, card, &body_text, &comment_refs);
            match self.complete_prompt(ctx.key, ctx.model, &prompt).await {
                Ok(completed) => {
                    resolved_model = completed.model;
                    items.push(parse_card_outcome(
                        &card.id,
                        ctx.property,
                        &completed.result,
                    ));
                }
                Err(error) => {
                    if cards.len() == 1 {
                        return Err(error);
                    }
                    let reason = error
                        .reason()
                        .map_or("ai_unavailable", crate::error::Reason::as_str);
                    items.push(failed_item(&card.id, reason));
                }
            }
        }
        Ok((items, resolved_model))
    }

    /// Re-verifies board edit permission, live property definition, and live cards before
    /// writing all generated property values in one atomic transaction (TOCTOU-safe).
    async fn commit_autofill_updates(
        &self,
        user_id: &str,
        board_id: &str,
        initial_property: &CardPropertyDefinition,
        items: &mut [BoardAiAutofillItem],
    ) -> Result<(), AppError> {
        if !items
            .iter()
            .any(|item| item.status == BoardAiAutofillStatus::Updated && item.value.is_some())
        {
            return Ok(());
        }

        let live_on = self.reach(user_id, board_id).await?;
        let live_board = live_on.require(ContainerPermission::ManageCards, AUTOFILL_DENIED)?;
        ensure_live_board(live_board)?;
        let live_property = resolve_writable_property(live_board, &initial_property.id)?;
        if live_property.property_type != initial_property.property_type {
            return Err(refuse_property(
                "property type changed while autofill was running",
            ));
        }

        let live_option_ids: HashSet<&str> = live_property
            .options
            .iter()
            .map(|opt| opt.id.as_str())
            .collect();
        let candidate_ids: Vec<String> = items
            .iter()
            .filter(|item| item.status == BoardAiAutofillStatus::Updated)
            .map(|item| item.card_id.clone())
            .collect();
        let live_blocks = self.store().get_blocks_by_ids(&candidate_ids).await?;
        let live_card_ids: HashSet<String> = live_blocks
            .into_iter()
            .filter(|block| {
                block.container_id == board_id
                    && block.block_type == fvoci_model::BlockType::Card
                    && !block.is_template()
            })
            .map(|block| block.id)
            .collect();

        let mut block_ids = Vec::new();
        let mut block_patches = Vec::new();
        for item in items.iter_mut() {
            if item.status != BoardAiAutofillStatus::Updated {
                continue;
            }
            if !live_card_ids.contains(&item.card_id) {
                *item = skipped_item(&item.card_id, "card_deleted");
                continue;
            }
            if let Some(BoardAiAutofillValue::Options(ids)) = &mut item.value {
                ids.retain(|id| live_option_ids.contains(id.as_str()));
                if ids.is_empty() {
                    *item = skipped_item(&item.card_id, "no_matching_options");
                    continue;
                }
            }
            let Some(value) = &item.value else {
                continue;
            };
            let mut updated_properties = JsonMap::new();
            updated_properties.insert(live_property.id.clone(), autofill_value_to_json(value));
            let patch = CardPatch {
                updated_properties,
                ..CardPatch::default()
            }
            .to_block_patch()?;
            block_ids.push(item.card_id.clone());
            block_patches.push(patch);
        }

        if block_ids.is_empty() {
            return Ok(());
        }
        let batch = BlockPatchBatch {
            block_ids,
            block_patches,
        };
        self.patch_blocks(
            &live_board.workspace_id,
            &batch,
            user_id,
            ChangeNotification::Send,
        )
        .await?;
        Ok(())
    }
}

fn autofill_value_to_json(value: &BoardAiAutofillValue) -> serde_json::Value {
    match value {
        BoardAiAutofillValue::Text(text) => serde_json::Value::String(text.clone()),
        BoardAiAutofillValue::Options(ids) => {
            serde_json::Value::Array(ids.iter().cloned().map(serde_json::Value::String).collect())
        }
    }
}

fn ensure_live_board(board: &Container) -> Result<(), AppError> {
    if board.kind != ContainerKind::Board || board.is_template || board.is_builtin {
        return Err(AppError::not_found("board"));
    }
    Ok(())
}

fn ensure_no_template_cards(cards: &[Block]) -> Result<(), AppError> {
    if let Some(index) = cards.iter().position(Block::is_template) {
        return Err(
            AppError::bad_request("a template of the board's cards cannot be autofilled")
                .with_pointer(format!("/cardIds/{index}")),
        );
    }
    Ok(())
}

fn resolve_writable_property<'a>(
    board: &'a Container,
    property_id: &str,
) -> Result<&'a CardPropertyDefinition, AppError> {
    let Some(property) = board
        .card_properties
        .iter()
        .find(|def| def.id == property_id)
    else {
        return Err(refuse_property(
            "propertyId does not name a property on this board",
        ));
    };
    match property.property_type {
        PropertyType::MultiSelect if property.options.is_empty() => Err(refuse_property(
            "multiSelect property must define at least one option before autofill",
        )),
        PropertyType::Text | PropertyType::MultiSelect => Ok(property),
        _ => Err(refuse_property(
            "AI autofill supports only text and multiSelect properties",
        )),
    }
}

fn refuse_property(message: &str) -> AppError {
    let mut refused = Refusals::new();
    refused.refuse("propertyId", RefusalReason::Invalid, message);
    refused.into()
}

fn build_card_prompt(
    ctx: &GenerationContext<'_>,
    card: &Block,
    body_text: &str,
    comments: &[&str],
) -> crate::ai::Prompt {
    let target = match ctx.property.property_type {
        PropertyType::MultiSelect => AutofillTarget::MultiSelect {
            options: &ctx.property.options,
        },
        _ => AutofillTarget::Text,
    };
    AutofillAsk {
        property_name: if ctx.property.name.trim().is_empty() {
            &ctx.property.id
        } else {
            &ctx.property.name
        },
        target,
        preset: ctx.request.preset,
        custom_instruction: ctx.request.custom_instruction.as_deref(),
        card_title: &card.title,
        card_body: body_text,
        comments,
        language: ctx.request.language.as_deref(),
    }
    .prompt()
}

fn parse_card_outcome(
    card_id: &str,
    property: &CardPropertyDefinition,
    raw: &str,
) -> BoardAiAutofillItem {
    match property.property_type {
        PropertyType::MultiSelect => {
            let matched = parse_multi_select_value(raw, &property.options);
            if matched.is_empty() {
                skipped_item(card_id, "no_matching_options")
            } else {
                BoardAiAutofillItem {
                    card_id: card_id.to_owned(),
                    status: BoardAiAutofillStatus::Updated,
                    value: Some(BoardAiAutofillValue::Options(matched)),
                    reason: None,
                }
            }
        }
        _ => match parse_text_value(raw) {
            Some(text) => BoardAiAutofillItem {
                card_id: card_id.to_owned(),
                status: BoardAiAutofillStatus::Updated,
                value: Some(BoardAiAutofillValue::Text(text)),
                reason: None,
            },
            None => skipped_item(card_id, "empty_result"),
        },
    }
}

fn skipped_item(card_id: &str, reason: &str) -> BoardAiAutofillItem {
    BoardAiAutofillItem {
        card_id: card_id.to_owned(),
        status: BoardAiAutofillStatus::Skipped,
        value: None,
        reason: Some(reason.to_owned()),
    }
}

fn failed_item(card_id: &str, reason: &str) -> BoardAiAutofillItem {
    BoardAiAutofillItem {
        card_id: card_id.to_owned(),
        status: BoardAiAutofillStatus::Failed,
        value: None,
        reason: Some(reason.to_owned()),
    }
}
