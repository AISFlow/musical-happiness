//! The AI assistant of an organization: org settings, key checks, block assist,
//! workspace-wide cited Q&A (`ask`), and board property autofill (`autofill`).
//!
//! Nothing reaches the provider before the checks of the request, of what it names, of
//! the settings and of the limits have passed; every request asks for no more tokens
//! than its answer takes (`Anthropic::ask`'s `max_tokens`).
//!
//! Requests enter through shared/board walls (`InShared` / `InWorkspace`), excluding
//! diaries and personal spaces. Org keys are sealed with the server's key and take
//! precedence over the operator key.

mod ask;
mod assisting;
mod autofill;
mod terms;

pub use assisting::{Assisting, Suggesting};

use fvoci_model::{
    AI_MAX_ATTACHMENTS_BYTES, AI_MAX_OUTPUT_TOKENS, AiAction, AiAssistRequest, AiAssistResult,
    AiKeySource, AiStatus, AiTestOutcome, Block, BlockType, OrgAiSettingsChange, OrgAiSettingsView,
    OrgAiTestRequest, OrgAiTestResult, OrgKind, RefusalReason, Refusals, ai_key_hint,
};
use fvoci_store::{ApiKeyChange, OrgAiChange, OrgAiSettings};

use tokio::time::Instant;

use super::App;
use crate::ai::{Ask, Attachment, Failure, Prompt, check_context_length};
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
enum Effective {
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
    fn source(&self) -> AiKeySource {
        match self {
            Self::Org(_) | Self::Unreadable => AiKeySource::Org,
            Self::Operator(_) => AiKeySource::Operator,
            Self::None => AiKeySource::None,
        }
    }
}

fn ai_disabled() -> AppError {
    AppError::forbidden("the organization has the AI assistant turned off")
        .with_reason(Reason::AiDisabled)
}

fn ai_not_configured() -> AppError {
    AppError::service_unavailable("no API key is set for the AI assistant")
        .with_reason(Reason::AiNotConfigured)
}

fn ai_key_unreadable() -> AppError {
    AppError::service_unavailable(
        "the organization's API key does not open with the server's key; store it again",
    )
    .with_reason(Reason::AiKeyUnreadable)
}

/// The error of a request the provider gave no whole answer to: logged by its name.
fn ai_failure(failure: &Failure) -> AppError {
    tracing::warn!(failure = failure.kind(), "the AI provider gave no answer");
    match failure {
        Failure::Refused => {
            AppError::conflict("the model declined to answer").with_reason(Reason::AiRefused)
        }
        _ => AppError::service_unavailable("the AI assistant did not answer; try again later")
            .with_reason(Reason::AiUnavailable),
    }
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
    fn effective_key(&self, org_id: &str, stored: &OrgAiSettings) -> Effective {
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
            .operator_key
            .clone()
            .map_or(Effective::None, Effective::Operator)
    }

    /// The model the organization's settings ask for.
    fn model_of(&self, stored: &OrgAiSettings) -> String {
        if stored.model.is_empty() {
            self.inner.assistant.service().default_model.clone()
        } else {
            stored.model.clone()
        }
    }

    fn view_of(&self, org_id: &str, stored: &OrgAiSettings) -> OrgAiSettingsView {
        let service = self.inner.assistant.service();
        OrgAiSettingsView {
            enabled: stored.enabled,
            provider: stored.provider.clone(),
            model: stored.model.clone(),
            default_model: service.default_model.clone(),
            has_org_api_key: stored.sealed_api_key.is_some(),
            key_hint: stored.key_hint.clone(),
            operator_key_available: service.operator_key.is_some(),
            effective_source: self.effective_key(org_id, stored).source(),
            updated_at: stored.updated_at,
        }
    }

    /// Settings of the organization's AI assistant for its administrators.
    ///
    /// # Errors
    ///
    /// Returns the store's error.
    pub async fn org_ai_settings(&self, org_id: &str) -> Result<OrgAiSettingsView, AppError> {
        let stored = self.store().org_ai_settings().await?;
        Ok(self.view_of(org_id, &stored))
    }

    /// Stores the organization's AI settings as administrator `actor_id`.
    ///
    /// # Errors
    ///
    /// Returns 400 for refused members, 409 (`secret_key_required`), 404 if missing, or store errors.
    pub async fn put_org_ai_settings(
        &self,
        org_id: &str,
        actor_id: &str,
        change: &OrgAiSettingsChange,
    ) -> Result<OrgAiSettingsView, AppError> {
        change.validate()?;
        let api_key = match (&change.api_key, change.clear_api_key) {
            (Some(plain), _) => {
                let Some(key) = &self.config().secret_key else {
                    return Err(AppError::conflict(
                        "the server has no secret_key to seal the API key with",
                    )
                    .with_reason(Reason::SecretKeyRequired));
                };
                ApiKeyChange::Set {
                    sealed: key.seal(plain, &ai_key_context(org_id)),
                    hint: ai_key_hint(plain),
                }
            }
            (None, true) => ApiKeyChange::Clear,
            (None, false) => ApiKeyChange::Keep,
        };
        let stored = self
            .store()
            .put_org_ai_settings(
                &OrgAiChange {
                    enabled: change.enabled,
                    model: change.model.clone(),
                    api_key,
                },
                actor_id,
            )
            .await
            .or_missing("organization")?;
        Ok(self.view_of(org_id, &stored))
    }

    /// Tries a key with the provider for an administrator of `org_id`.
    ///
    /// # Errors
    ///
    /// Returns 400 for refused members, 429 (`ai_rate_limited`), 503 (`ai_key_unreadable`), or store errors.
    pub async fn test_org_ai(
        &self,
        org_id: &str,
        user_id: &str,
        request: &OrgAiTestRequest,
    ) -> Result<OrgAiTestResult, AppError> {
        request.validate()?;
        let stored = self.store().org_ai_settings().await?;
        let model = request
            .model
            .clone()
            .filter(|model| !model.is_empty())
            .unwrap_or_else(|| self.model_of(&stored));
        let (source, key) = match &request.api_key {
            Some(plain) => (AiKeySource::Org, ApiKey::new(plain)),
            None => match self.effective_key(org_id, &stored) {
                Effective::Org(key) => (AiKeySource::Org, Some(key)),
                Effective::Operator(key) => (AiKeySource::Operator, Some(key)),
                Effective::None => (AiKeySource::None, None),
                Effective::Unreadable => return Err(ai_key_unreadable()),
            },
        };
        let Some(key) = key else {
            return Ok(OrgAiTestResult {
                outcome: AiTestOutcome::NoKey,
                source,
                model,
            });
        };
        self.take_ai_turn(user_id, org_id)?;
        let outcome = self.inner.assistant.anthropic().check(&key, &model).await;
        Ok(OrgAiTestResult {
            outcome,
            source,
            model,
        })
    }

    /// Counts a request of `user_id` in `org_id` against the hourly limits; returns when,
    /// for [`App::give_back_ai_turn`].
    fn take_ai_turn(&self, user_id: &str, org_id: &str) -> Result<Instant, AppError> {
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

    /// Resolves key, model, and provider for the handle's organization (`kind`).
    /// Returns 403 (`ai_disabled`) for disabled or personal orgs, 503 for missing/unreadable keys.
    async fn ai_key_model_and_provider(
        &self,
        kind: OrgKind,
    ) -> Result<(ApiKey, String, String), AppError> {
        if kind == OrgKind::Personal {
            return Err(ai_disabled());
        }
        let stored = self.store().org_ai_settings().await?;
        if !stored.enabled {
            return Err(ai_disabled());
        }
        match self.effective_key(&self.handle_org_id()?, &stored) {
            Effective::Org(key) | Effective::Operator(key) => {
                Ok((key, self.model_of(&stored), stored.provider))
            }
            Effective::None => Err(ai_not_configured()),
            Effective::Unreadable => Err(ai_key_unreadable()),
        }
    }

    async fn ai_key_and_model(&self, kind: OrgKind) -> Result<(ApiKey, String), AppError> {
        let (key, model, _) = self.ai_key_model_and_provider(kind).await?;
        Ok((key, model))
    }

    /// Asks Anthropic for one completion of at most `max_tokens`, to be read.
    async fn assisting(
        &self,
        key: &ApiKey,
        model: &str,
        prompt: &Prompt,
        max_tokens: u32,
    ) -> Result<Assisting, AppError> {
        let answering = self
            .inner
            .assistant
            .anthropic()
            .ask(key, model, prompt, max_tokens)
            .await
            .map_err(|failure| ai_failure(&failure))?;
        Ok(Assisting::new(
            answering,
            model.to_owned(),
            self.inner.assistant.service().keep_alive,
        ))
    }

    /// Runs one non-streaming prompt completion against Anthropic, of at most
    /// `max_tokens`, and collects the whole text.
    async fn complete_prompt(
        &self,
        key: &ApiKey,
        model: &str,
        prompt: &Prompt,
        max_tokens: u32,
    ) -> Result<AiAssistResult, AppError> {
        self.assisting(key, model, prompt, max_tokens)
            .await?
            .whole()
            .await
    }

    /// [`App::complete_prompt`] by `by`: what was written by then, marked `truncated`,
    /// if the answer is not done; 503 (`ai_unavailable`) if nothing was.
    async fn complete_prompt_by(
        &self,
        key: &ApiKey,
        model: &str,
        prompt: &Prompt,
        max_tokens: u32,
        by: Instant,
    ) -> Result<AiAssistResult, AppError> {
        let asked = tokio::time::timeout_at(by, self.assisting(key, model, prompt, max_tokens));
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
    pub async fn ai_status(&self, kind: OrgKind) -> Result<AiStatus, AppError> {
        let unavailable = [
            Reason::AiDisabled,
            Reason::AiNotConfigured,
            Reason::AiKeyUnreadable,
        ];
        let available = match self.ai_key_and_model(kind).await {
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

    /// The card, page, or course unit `request` names, as `user_id` reads it through this
    /// handle: a block of another container, of another type (a chapter, comment, or
    /// entry), or of a container that is not there for the handle (a diary, behind its
    /// `InShared` wall) is not found.
    async fn ai_block(&self, user_id: &str, request: &AiAssistRequest) -> Result<Block, AppError> {
        const WHAT: &str = "block";
        let on = self.reach(user_id, &request.container_id).await?;
        on.require_through(ContainerPermission::View, READ_DENIED, WHAT)?;
        let block = self.block(&request.block_id).await.or_missing(WHAT)?;
        if !on.holds(&block)
            || !matches!(
                block.block_type,
                BlockType::Card | BlockType::Page | BlockType::Unit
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
        let (key, model) = self.ai_key_and_model(kind).await?;
        self.collab()
            .write_bodies(self, std::slice::from_ref(&block.id))
            .await?;
        let block = self.block(&block.id).await.or_missing("block")?;
        if block.container_id != request.container_id {
            return Err(AppError::not_found("block"));
        }
        let text = block.body.as_ref().map_or_default(fvoci_model::Body::text);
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
        }
        .prompt()?;
        self.take_ai_turn(user_id, &self.handle_org_id()?)?;
        let answering = self
            .inner
            .assistant
            .anthropic()
            .ask(&key, &model, &prompt, AI_MAX_OUTPUT_TOKENS)
            .await
            .map_err(|failure| ai_failure(&failure))?;
        tracing::debug!(
            user_id,
            block_id = %block.id,
            action = ?request.action,
            include_attachments = request.include_attachments,
            attachment_count = attachments.len(),
            "AiAssist"
        );
        Ok(Assisting::new(
            answering,
            model,
            self.inner.assistant.service().keep_alive,
        ))
    }
}
