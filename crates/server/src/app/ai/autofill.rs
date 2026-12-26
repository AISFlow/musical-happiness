//! Board DB AI property autofill (`App::ai_autofill_board`).
//!
//! Verifies `ContainerPermission::ManageCards` on a live non-template board, validates that
//! `propertyId` names a writable `text` or `multiSelect` property, reads each card's bounded
//! body and recent comments, and generates bounded values via the organization's AI
//! provider: [`CARDS_AT_ONCE`] cards at a time, each answer within the tokens its
//! property's value takes, all of them within the deadline of an autofill
//! (`AiService::autofill_deadline`). A card not done by then is reported `failed`
//! (`timed_out`); a failure of the provider rather than of one card (anything but
//! `ai_refused`) starts no further card. It then re-verifies edit permissions and the live
//! schema, leaves out a card whose value changed meanwhile or would no longer fit, and
//! commits all the other values atomically via [`App::patch_blocks`]. A run whose client
//! gave it up (Stop, a closed dialog) begins no further card, drops the requests under way
//! and writes nothing; a commit that had begun is completed and told.

mod commit;

use std::collections::HashMap;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use futures_util::StreamExt as _;
use futures_util::stream::FuturesUnordered;
use fvoci_model::ai::{
    AI_AUTOFILL_COMMENTS_MAX, BoardAiAutofillItem, BoardAiAutofillRequest, BoardAiAutofillResult,
    BoardAiAutofillStatus, BoardAiAutofillValue,
};
use fvoci_model::{
    Block, CARD_VALUES_FIELD, CardPropertyDefinition, Container, ContainerKind, OrgKind,
    PropertyOption, PropertyType, RefusalReason, Refusals,
};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use super::{App, ResolvedAi};
use crate::ai::{
    AutofillAsk, AutofillTarget, offered_options, parse_multi_select_value, parse_text_value,
};
use crate::error::{AppError, Reason};
use crate::permissions::ContainerPermission;

/// Denial message returned when a board reader lacks edit permission for AI autofill.
const AUTOFILL_DENIED: &str = "access denied to autofill board properties";

/// How many cards are generated at once: each is one request to the provider.
const CARDS_AT_ONCE: usize = 4;

/// Context carried into per-card generation after initial authorization and validation.
struct GenerationContext<'a> {
    user_id: &'a str,
    org_id: &'a str,
    resolved: &'a ResolvedAi,
    property: &'a CardPropertyDefinition,
    /// The options of a choice as its prompt offers them ([`offered_options`]).
    options: &'a [PropertyOption],
    request: &'a BoardAiAutofillRequest,
    comments_by_card: &'a HashMap<String, Vec<String>>,
    /// Cancelled once the client gave up the run.
    given_up: &'a CancellationToken,
}

/// What became of one card's generation.
enum Generated {
    /// Done without the provider's answer: skipped, or failed before it was asked.
    Item(BoardAiAutofillItem),
    /// The provider answered, as the model it names.
    Answered(BoardAiAutofillItem, String),
    /// The provider, or the limits, refused it.
    Failed(AppError),
}

/// Why no further card is started, once a failure is not one card's alone.
#[derive(Default)]
struct Stop {
    stopped: AtomicBool,
    reason: OnceLock<&'static str>,
}

impl App {
    /// Reaches `board_id` as autofill does, before its request is read: a container
    /// that is no live board the caller may edit answers alike whatever is sent.
    ///
    /// # Errors
    ///
    /// Returns 404 for what is no board of the handle's reach or a template, and 403
    /// for a caller who may not edit its cards.
    pub async fn reach_autofill_board(
        &self,
        user_id: &str,
        board_id: &str,
    ) -> Result<(), AppError> {
        let on = self.reach(user_id, board_id).await?;
        ensure_live_board(on.require(ContainerPermission::ManageCards, AUTOFILL_DENIED)?)
    }

    /// Generates and atomically writes values for one writable `text` or `multiSelect`
    /// property across `1..=20` cards on `board_id`.
    ///
    /// # Errors
    ///
    /// Returns 404 for unknown/hidden/non-board/template containers or missing cards, 403
    /// when the caller lacks edit permission or AI is disabled, 400 for invalid requests or
    /// unsupported properties, and, when no card got an answer, the first failure: 429
    /// (`ai_rate_limited`), 409 (`ai_refused`), or 503 for unconfigured/unavailable
    /// provider errors. Returns 409 when `given_up` was cancelled before the commit
    /// began: nothing was written.
    pub async fn ai_autofill_board(
        &self,
        user_id: &str,
        kind: OrgKind,
        board_id: &str,
        request: &BoardAiAutofillRequest,
        given_up: &CancellationToken,
    ) -> Result<BoardAiAutofillResult, AppError> {
        let on = self.reach(user_id, board_id).await?;
        let board = on.require(ContainerPermission::ManageCards, AUTOFILL_DENIED)?;
        ensure_live_board(board)?;
        request.validate()?;
        let property = resolve_writable_property(board, &request.property_id)?;

        let initial_cards = self.cards_of_board(board_id, &request.card_ids).await?;
        ensure_no_template_cards(&initial_cards)?;

        let batch_session = fvoci_model::new_id();
        let resolved = self.resolve_ai(user_id, kind, Some(&batch_session)).await?;
        let org_id = self.handle_org_id()?;

        self.collab().write_bodies(self, &request.card_ids).await?;
        let cards = self.cards_of_board(board_id, &request.card_ids).await?;
        let comments_by_card = self
            .store()
            .recent_card_comments(board_id, &request.card_ids, AI_AUTOFILL_COMMENTS_MAX)
            .await?;

        let options = offered_options(&property.options);
        let ctx = GenerationContext {
            user_id,
            org_id: &org_id,
            resolved: &resolved,
            property,
            options: &options,
            request,
            comments_by_card: &comments_by_card,
            given_up,
        };
        let (mut items, resolved_model) = self.generate_autofill_items(&ctx, &cards).await?;

        // Once begun, the commit is not given up: this request's task completes it.
        if given_up.is_cancelled() {
            return Err(run_given_up());
        }
        // The cards as they were read: a value written over one while the values were
        // generated is not overwritten.
        self.commit_autofill_updates(user_id, board_id, property, &cards, &mut items)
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
            provider: resolved.provider.as_str().to_owned(),
            items,
        })
    }

    /// The item of every card, in their order: [`CARDS_AT_ONCE`] generated at once,
    /// until the deadline of an autofill. A card not done by then, begun or not, is
    /// `failed` (`timed_out`); its request is given up.
    ///
    /// # Errors
    ///
    /// Returns the first failure when no card got an answer and one failed, and 409
    /// once the client gave the run up: no card is begun after that, and the requests
    /// under way are dropped.
    async fn generate_autofill_items(
        &self,
        ctx: &GenerationContext<'_>,
        cards: &[Block],
    ) -> Result<(Vec<BoardAiAutofillItem>, String), AppError> {
        let deadline = Instant::now() + self.inner.assistant.service().autofill_deadline;
        let stop = Stop::default();
        let mut items: Vec<Option<BoardAiAutofillItem>> = cards.iter().map(|_| None).collect();
        let mut resolved_model = ctx.resolved.model.clone();
        let mut answered = false;
        let mut first_failure: Option<AppError> = None;

        let mut waiting = cards.iter().enumerate();
        let mut running = FuturesUnordered::new();
        loop {
            // A card begun takes a turn of the hour: none is begun for a client gone.
            if ctx.given_up.is_cancelled() {
                return Err(run_given_up());
            }
            // Started in the order of the cards, as places free up: after a failure that
            // stops the generation, the next card started is one that is not asked.
            while running.len() < CARDS_AT_ONCE
                && let Some((index, card)) = waiting.next()
            {
                running.push(self.generate_card(ctx, index, card, &stop));
            }
            let next = tokio::select! {
                biased;
                () = ctx.given_up.cancelled() => return Err(run_given_up()),
                next = tokio::time::timeout_at(deadline, running.next()) => next,
            };
            let Ok(Some((index, generated))) = next else {
                break;
            };
            let card_id = &cards[index].id;
            items[index] = Some(match generated {
                Generated::Item(item) => item,
                Generated::Answered(item, model) => {
                    answered = true;
                    resolved_model = model;
                    item
                }
                Generated::Failed(error) => {
                    let reason = error.reason().map_or("ai_unavailable", Reason::as_str);
                    if error.reason() != Some(Reason::AiRefused) {
                        stop.reason.get_or_init(|| reason);
                        stop.stopped.store(true, Ordering::Release);
                    }
                    first_failure.get_or_insert(error);
                    failed_item(card_id, reason)
                }
            });
        }
        drop(running);

        if !answered && let Some(error) = first_failure {
            return Err(error);
        }
        let items = items
            .into_iter()
            .zip(cards)
            .map(|(item, card)| item.unwrap_or_else(|| failed_item(&card.id, "timed_out")))
            .collect();
        Ok((items, resolved_model))
    }

    /// The generation of the card `index` of the request. What needs no request (an
    /// empty card, one after the generation stopped) and the turn of the hourly limits
    /// are decided when it is started, in the order of the cards; the request is what
    /// the future then waits for.
    fn generate_card<'a>(
        &'a self,
        ctx: &'a GenerationContext<'a>,
        index: usize,
        card: &'a Block,
        stop: &Stop,
    ) -> impl Future<Output = (usize, Generated)> + 'a {
        let body_text = card.body.as_ref().map_or_default(fvoci_model::Body::text);
        let comments: Vec<&str> = ctx
            .comments_by_card
            .get(&card.id)
            .map_or_else(Vec::new, |list| list.iter().map(String::as_str).collect());
        let started =
            if card.title.trim().is_empty() && body_text.trim().is_empty() && comments.is_empty() {
                Err(Generated::Item(skipped_item(&card.id, "empty_card")))
            } else if stop.stopped.load(Ordering::Acquire) {
                let reason = stop.reason.get().copied().unwrap_or("ai_unavailable");
                Err(Generated::Item(failed_item(&card.id, reason)))
            } else if let Err(error) = self.take_ai_turn(ctx.user_id, ctx.org_id) {
                Err(Generated::Failed(error))
            } else {
                Ok(build_card_prompt(ctx, card, &body_text, &comments))
            };
        async move {
            let (prompt, max_tokens) = match started {
                Ok(started) => started,
                Err(generated) => return (index, generated),
            };
            let generated = match self
                .complete_prompt(ctx.resolved, &prompt, max_tokens)
                .await
            {
                // An answer cut at its length is a beginning, not a value.
                Ok(completed) if completed.truncated => {
                    Generated::Answered(skipped_item(&card.id, "too_long"), completed.model)
                }
                Ok(completed) => Generated::Answered(
                    parse_card_outcome(&card.id, ctx, &completed.result),
                    completed.model,
                ),
                Err(error) => Generated::Failed(error),
            };
            (index, generated)
        }
    }
}

/// What `card` holds of the property `property_id`, if anything.
fn property_value(card: &Block, property_id: &str) -> Option<serde_json::Value> {
    card.fields
        .0
        .get(CARD_VALUES_FIELD)
        .and_then(|values| values.get(property_id))
        .cloned()
}

/// What a run its client gave up answers, though no one reads it: nothing was written.
fn run_given_up() -> AppError {
    AppError::conflict("the autofill was given up by its client; nothing was written")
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

/// The prompt of `card`, and the most tokens its answer may take.
fn build_card_prompt(
    ctx: &GenerationContext<'_>,
    card: &Block,
    body_text: &str,
    comments: &[&str],
) -> (crate::ai::Prompt, u32) {
    let target = match ctx.property.property_type {
        PropertyType::MultiSelect => AutofillTarget::MultiSelect {
            options: ctx.options,
        },
        _ => AutofillTarget::Text,
    };
    let prompt = AutofillAsk {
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
    .prompt();
    (prompt, target.max_tokens())
}

fn parse_card_outcome(
    card_id: &str,
    ctx: &GenerationContext<'_>,
    raw: &str,
) -> BoardAiAutofillItem {
    match ctx.property.property_type {
        PropertyType::MultiSelect => {
            let matched = parse_multi_select_value(raw, ctx.options);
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
