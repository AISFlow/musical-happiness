//! The AI assistant of an organization: org settings, key checks, block assist,
//! workspace-wide cited Q&A (`ask`), and board property autofill (`autofill`).
//!
//! Nothing reaches the provider before the checks of the request, of what it names, of
//! the settings and of the limits have passed; every request asks for no more tokens
//! than its answer takes (`Assistant::ask`'s `max_tokens`).
//!
//! Requests enter through shared/board walls (`InShared` / `InWorkspace`), excluding
//! diaries and personal spaces. Org keys are sealed with the server's key and take
//! precedence over the operator key.

mod ask;
mod assisting;
mod autofill;
mod operator_opencode;
mod org_settings;
mod sources;
mod terms;

pub use assisting::{Assisting, Suggesting};

use fvoci_model::ai::{OpencodeApprovalRecord, excerpt_of};
use fvoci_model::{
    AI_MAX_ATTACHMENTS_BYTES, AI_MAX_OUTPUT_TOKENS, AiAction, AiAssistRequest, AiAssistResult,
    AiKeySource, AiProvider, AiStatus, Block, BlockType, OrgKind, RefusalReason, Refusals,
    is_model_name_for, utc_date,
};
use fvoci_store::OrgAiSettings;

use tokio::time::Instant;

use super::App;
use crate::ai::{Ask, Attachment, Failure, Prompt, Target, check_context_length};
use crate::config::ai::ApiKey;
use crate::error::{AppError, OrMissing as _, Reason};
use crate::permissions::ContainerPermission;

/// What is said to who may not read a block the assistant is asked about.
const READ_DENIED: &str = "access denied to the block";

/// The context an organization's API key is sealed under: bound to the organization,
/// so that a key sealed for one does not open as another's.
#[must_use]
pub fn ai_key_context(org_id: &str) -> Vec<u8> {
    let mut context = b"org ai api key".to_vec();
    let length = u64::try_from(org_id.len()).unwrap_or(u64::MAX);
    context.extend_from_slice(&length.to_be_bytes());
    context.extend_from_slice(org_id.as_bytes());
    context
}

/// Whose key a request of the organization uses.
pub(super) enum Effective {
    /// The organization's own, opened.
    Org(ApiKey),
    /// The operator's.
    Operator(ApiKey),
    /// Nobody's.
    None,
    /// The organization's, which does not open: it is not replaced by the operator's.
    Unreadable,
}

impl Effective {
    pub(super) fn source(&self) -> AiKeySource {
        match self {
            Self::Org(_) | Self::Unreadable => AiKeySource::Org,
            Self::Operator(_) => AiKeySource::Operator,
            Self::None => AiKeySource::None,
        }
    }
}

/// Whether an organization is currently allowed to use `OpenCode`, and any stored written
/// approval record.
pub(super) struct OpencodeEligibility {
    pub(super) allowed: bool,
    pub(super) approval: Option<OpencodeApprovalRecord>,
}

/// Resolved provider target, provider identity, key, and model ID for one AI call.
pub(super) struct ResolvedAi {
    pub(super) target: Target,
    pub(super) provider: AiProvider,
    pub(super) key: ApiKey,
    pub(super) model: String,
}

pub(super) fn ai_disabled() -> AppError {
    AppError::forbidden("the organization has the AI assistant turned off")
        .with_reason(Reason::AiDisabled)
}

pub(super) fn ai_not_configured() -> AppError {
    AppError::service_unavailable("no API key is set for the AI assistant")
        .with_reason(Reason::AiNotConfigured)
}

pub(super) fn ai_key_unreadable() -> AppError {
    AppError::service_unavailable(
        "the organization's API key does not open with the server's key; store it again",
    )
    .with_reason(Reason::AiKeyUnreadable)
}

pub(super) fn ai_provider_not_allowed() -> AppError {
    AppError::forbidden(
        "OpenCode is only allowed for the instance organization or organizations with an active \
         written approval",
    )
    .with_reason(Reason::AiProviderNotAllowed)
}

fn ai_member_required() -> AppError {
    AppError::forbidden("only members of this organization may use OpenCode")
        .with_reason(Reason::AiMemberRequired)
}

/// The error of a request the provider gave no whole answer to: logged by its name.
pub(super) fn ai_failure(failure: &Failure) -> AppError {
    tracing::warn!(failure = failure.kind(), "the AI provider gave no answer");
    match failure {
        Failure::Refused => {
            AppError::conflict("the model declined to answer").with_reason(Reason::AiRefused)
        }
        Failure::ModelNotAllowed => AppError::forbidden("this model cannot be used from here")
            .with_reason(Reason::AiModelNotAllowed),
        Failure::RateLimited(Some(wait)) => {
            AppError::service_unavailable("the AI assistant did not answer; try again later")
                .with_reason(Reason::AiUnavailable)
                .with_retry_after(*wait)
        }
        _ => AppError::service_unavailable("the AI assistant did not answer; try again later")
            .with_reason(Reason::AiUnavailable),
    }
}

pub(super) fn refuse_base_url(message: impl std::fmt::Display) -> AppError {
    AppError::bad_request(message)
        .with_field("baseUrl")
        .with_reason(Reason::AiUrlRefused)
}

pub(super) fn refuse_model(reason: RefusalReason, message: &str) -> AppError {
    let mut refused = Refusals::new();
    refused.refuse("model", reason, message);
    refused.into()
}

/// The refusal of an excerpt the block's body does not hold.
fn not_of_the_body() -> Refusals {
    let mut refused = Refusals::new();
    refused.refuse(
        "excerpt",
        RefusalReason::Invalid,
        "the excerpt is not of the block's body",
    );
    refused
}

impl App {
    /// The identifier of the handle's organization.
    fn handle_org_id(&self) -> Result<String, AppError> {
        self.store()
            .tenant()
            .org_id()
            .ok_or_else(|| AppError::internal("the handle names no organization"))
    }

    /// Whose key the organization `org_id`, with its stored settings, uses.
    pub(super) fn effective_key(&self, org_id: &str, stored: &OrgAiSettings) -> Effective {
        if let Some(sealed) = &stored.sealed_api_key {
            let opened = self
                .config()
                .secret_key
                .as_ref()
                .and_then(|key| key.open(sealed, &ai_key_context(org_id)).ok())
                .and_then(|plain| ApiKey::new(&plain));
            return opened.map_or(Effective::Unreadable, Effective::Org);
        }
        self.inner
            .assistant
            .service()
            .operator_key()
            .cloned()
            .map_or(Effective::None, Effective::Operator)
    }

    /// Counts a request of `user_id` in `org_id` against the hourly limits; returns when,
    /// for [`App::give_back_ai_turn`].
    pub(super) fn take_ai_turn(&self, user_id: &str, org_id: &str) -> Result<Instant, AppError> {
        self.inner
            .assistant
            .limits()
            .take(user_id, org_id)
            .map_err(|wait| {
                AppError::quota_reached(
                    "too many requests to the AI assistant in the hour",
                    Reason::AiRateLimited,
                    wait,
                )
            })
    }

    /// Uncounts the request [`App::take_ai_turn`] counted at `taken`: it asked nothing.
    fn give_back_ai_turn(&self, user_id: &str, org_id: &str, taken: Instant) {
        self.inner
            .assistant
            .limits()
            .give_back(user_id, org_id, taken);
    }

    /// Returns `OpenCode` eligibility for the handle's organization: allowed for the
    /// instance's own organization (with `approval = None`) or when an active written
    /// approval holds today.
    pub(super) async fn opencode_eligibility(&self) -> Result<OpencodeEligibility, AppError> {
        if self.store().is_instance_own_organization().await? {
            return Ok(OpencodeEligibility {
                allowed: true,
                approval: None,
            });
        }
        let approval = self.store().org_opencode_approval().await?;
        let allowed = approval.as_ref().is_some_and(|record| record.active);
        Ok(OpencodeEligibility { allowed, approval })
    }

    /// Resolves the provider target, key, and model for the handle's organization (`kind`).
    /// Returns 403 (`ai_disabled`, `ai_provider_not_allowed`, `ai_member_required`) or 503
    /// (`ai_not_configured`, `ai_key_unreadable`).
    pub(super) async fn resolve_ai(
        &self,
        user_id: &str,
        kind: OrgKind,
        conversation_id: Option<&str>,
    ) -> Result<ResolvedAi, AppError> {
        if kind == OrgKind::Personal {
            return Err(ai_disabled());
        }
        let stored = self.store().org_ai_settings().await?;
        if !stored.enabled {
            return Err(ai_disabled());
        }
        let org_id = self.handle_org_id()?;
        let service = self.inner.assistant.service();
        match self.effective_key(&org_id, &stored) {
            Effective::Org(key) => {
                if stored.provider.is_opencode() {
                    if !self.opencode_eligibility().await?.allowed {
                        return Err(ai_provider_not_allowed());
                    }
                    if !self.store().is_org_member(user_id).await? {
                        return Err(ai_member_required());
                    }
                }
                let target = self
                    .inner
                    .assistant
                    .org_target(
                        stored.provider,
                        stored.base_url.as_deref(),
                        stored.opencode_plan,
                        conversation_id,
                    )
                    .ok_or_else(ai_not_configured)?;
                let model = if !stored.model.is_empty() {
                    stored.model
                } else if stored.provider.is_anthropic() {
                    service.anthropic_default_model.clone()
                } else {
                    return Err(ai_not_configured());
                };
                Ok(ResolvedAi {
                    target,
                    provider: stored.provider,
                    key,
                    model,
                })
            }
            Effective::Operator(key) => {
                let target = self
                    .inner
                    .assistant
                    .operator_target()
                    .ok_or_else(ai_not_configured)?;
                let provider = service.operator_provider();
                let model = if !stored.model.is_empty()
                    && stored.provider == provider
                    && is_model_name_for(provider, &stored.model)
                {
                    stored.model
                } else {
                    service.default_model().to_owned()
                };
                Ok(ResolvedAi {
                    target,
                    provider,
                    key,
                    model,
                })
            }
            Effective::None => Err(ai_not_configured()),
            Effective::Unreadable => Err(ai_key_unreadable()),
        }
    }

    /// Asks the resolved provider for one completion of at most `max_tokens`, to be read.
    /// Each request to `OpenCode` checks again that the organization may still use it:
    /// a request resolved before a withdrawal, as the cards of an autofill are, is not
    /// sent after it (403 `ai_provider_not_allowed`).
    async fn assisting(
        &self,
        resolved: &ResolvedAi,
        prompt: &Prompt,
        max_tokens: u32,
    ) -> Result<Assisting, AppError> {
        if resolved.provider.is_opencode() && !self.store().opencode_dispatch_allowed().await? {
            return Err(ai_provider_not_allowed());
        }
        let answering = self
            .inner
            .assistant
            .ask(
                &resolved.target,
                &resolved.key,
                &resolved.model,
                prompt,
                max_tokens,
            )
            .await
            .map_err(|failure| ai_failure(&failure))?;
        Ok(Assisting::new(
            answering,
            resolved.model.clone(),
            self.inner.assistant.service().keep_alive,
        ))
    }

    /// Runs one non-streaming prompt completion against the resolved provider, of at most
    /// `max_tokens`, and collects the whole text.
    async fn complete_prompt(
        &self,
        resolved: &ResolvedAi,
        prompt: &Prompt,
        max_tokens: u32,
    ) -> Result<AiAssistResult, AppError> {
        self.assisting(resolved, prompt, max_tokens)
            .await?
            .whole()
            .await
    }

    /// [`App::complete_prompt`] by `by`: what was written by then, marked `truncated`,
    /// if the answer is not done; 503 (`ai_unavailable`) if nothing was.
    async fn complete_prompt_by(
        &self,
        resolved: &ResolvedAi,
        prompt: &Prompt,
        max_tokens: u32,
        by: Instant,
    ) -> Result<AiAssistResult, AppError> {
        let asked = tokio::time::timeout_at(by, self.assisting(resolved, prompt, max_tokens));
        let Ok(assisting) = asked.await else {
            return Err(ai_failure(&Failure::Unreachable));
        };
        assisting?.whole_by(by).await
    }

    /// Whether a member of the handle's organization (`kind`) may use the assistant.
    ///
    /// # Errors
    ///
    /// Returns the store's error.
    pub async fn ai_status(&self, user_id: &str, kind: OrgKind) -> Result<AiStatus, AppError> {
        let unavailable = [
            Reason::AiDisabled,
            Reason::AiNotConfigured,
            Reason::AiKeyUnreadable,
            Reason::AiProviderNotAllowed,
            Reason::AiMemberRequired,
        ];
        let available = match self.resolve_ai(user_id, kind, None).await {
            Ok(_) => true,
            Err(error)
                if error
                    .reason()
                    .is_some_and(|reason| unavailable.contains(&reason)) =>
            {
                false
            }
            Err(error) => return Err(error),
        };
        Ok(AiStatus { available })
    }

    /// The card, page, unit or journal entry `request` names (diaries are hidden by `InShared`).
    async fn ai_block(&self, user_id: &str, request: &AiAssistRequest) -> Result<Block, AppError> {
        const WHAT: &str = "block";
        let on = self.reach(user_id, &request.container_id).await?;
        on.require_through(ContainerPermission::View, READ_DENIED, WHAT)?;
        let block = self.block(&request.block_id).await.or_missing(WHAT)?;
        if !on.holds(&block)
            || !matches!(
                block.block_type,
                BlockType::Card | BlockType::Page | BlockType::Unit | BlockType::JournalEntry
            )
        {
            return Err(AppError::not_found(WHAT));
        }
        Ok(block)
    }

    /// Streams an assistant suggestion for a readable card, page, or course unit.
    ///
    /// # Errors
    ///
    /// Returns 400 for invalid requests, 404/403 for access/settings refusals, 429
    /// (`ai_rate_limited`), 409 (`ai_refused`), or 503 (`ai_unavailable`).
    pub async fn ai_assist(
        &self,
        user_id: &str,
        kind: OrgKind,
        request: &AiAssistRequest,
    ) -> Result<Assisting, AppError> {
        request.validate()?;
        let block = self.ai_block(user_id, request).await?;
        if request.action == AiAction::Quiz && block.block_type != BlockType::Unit {
            let mut refused = Refusals::new();
            refused.refuse(
                "action",
                RefusalReason::Invalid,
                "quiz is only available for course units",
            );
            return Err(refused.into());
        }
        let resolved = self
            .resolve_ai(user_id, kind, request.conversation_id.as_deref())
            .await?;
        self.collab()
            .write_bodies(self, std::slice::from_ref(&block.id))
            .await?;
        let block = self.block(&block.id).await.or_missing("block")?;
        if block.container_id != request.container_id {
            return Err(AppError::not_found("block"));
        }
        let body = block.body.as_ref().map_or_default(fvoci_model::Body::text);
        let text = match &request.excerpt {
            Some(excerpt) => excerpt_of(&body, excerpt).ok_or_else(not_of_the_body)?,
            None => body,
        };
        check_context_length(request.action, &block.title, &text)?;
        let stored_attachments = if request.include_attachments {
            self.store()
                .block_attachment_texts(
                    &block.container_id,
                    &block.id,
                    self.reach.kinds,
                    AI_MAX_ATTACHMENTS_BYTES + 4,
                )
                .await?
        } else {
            Vec::new()
        };
        let attachments: Vec<Attachment<'_>> = stored_attachments
            .iter()
            .map(|item| Attachment {
                name: &item.original_name,
                text: &item.search_text,
                truncated: item.truncated,
            })
            .collect();
        let prompt = Ask {
            action: request.action,
            title: &block.title,
            text: &text,
            attachments: &attachments,
            request: request.prompt.as_deref(),
            language: request.language.as_deref(),
            today: &utc_date(self.store().now_millis()).unwrap_or_default(),
        }
        .prompt()?;
        self.take_ai_turn(user_id, &self.handle_org_id()?)?;
        let assisting = self
            .assisting(&resolved, &prompt, AI_MAX_OUTPUT_TOKENS)
            .await?
            .drafting(request.action.draft_kind());
        tracing::debug!(
            user_id,
            block_id = %block.id,
            action = ?request.action,
            provider = resolved.provider.as_str(),
            include_attachments = request.include_attachments,
            attachment_count = attachments.len(),
            "AiAssist"
        );
        Ok(assisting)
    }
}
