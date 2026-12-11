//! Organization AI assistant settings (`org_ai_settings`, `put_org_ai_settings`, and
//! `test_org_ai`) for organization administrators.

use fvoci_model::ai::OpencodePlan;
use fvoci_model::{
    AiKeySource, AiProvider, AiTestOutcome, OrgAiSettingsChange, OrgAiSettingsView,
    OrgAiTestRequest, OrgAiTestResult, RefusalReason, Refusals, ai_key_hint, is_model_name_for,
};
use fvoci_store::{ApiKeyChange, OrgAiChange, OrgAiSettings, OrgAiWriteOutcome};

use super::{
    App, Effective, OpencodeEligibility, ai_key_context, ai_key_unreadable, ai_not_configured,
    ai_provider_not_allowed, refuse_base_url, refuse_model,
};
use crate::ai::Target;
use crate::config::ai::ApiKey;
use crate::error::{AppError, OrMissing as _, Reason};

/// Resolved parameters for one `test_org_ai` check.
struct TestPlan {
    source: AiKeySource,
    key: Option<ApiKey>,
    target: Option<Target>,
    effective_provider: AiProvider,
}

impl App {
    pub(super) fn view_of(
        &self,
        org_id: &str,
        stored: &OrgAiSettings,
        opencode: OpencodeEligibility,
    ) -> OrgAiSettingsView {
        let service = self.inner.assistant.service();
        let effective_source = self.effective_key(org_id, stored).source();
        let default_model = match effective_source {
            AiKeySource::Operator => service.default_model().to_owned(),
            AiKeySource::Org | AiKeySource::None => {
                if stored.provider.is_anthropic() {
                    service.anthropic_default_model.clone()
                } else {
                    String::new()
                }
            }
        };
        OrgAiSettingsView {
            enabled: stored.enabled,
            provider: stored.provider,
            base_url: stored.base_url.clone(),
            opencode_plan: stored.opencode_plan,
            opencode_allowed: opencode.allowed,
            opencode_approval: opencode.approval,
            model: stored.model.clone(),
            default_model,
            has_org_api_key: stored.sealed_api_key.is_some(),
            key_hint: stored.key_hint.clone(),
            operator_key_available: service.operator_key().is_some(),
            operator_provider: service.operator_provider(),
            effective_source,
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
        let opencode = self.opencode_eligibility().await?;
        Ok(self.view_of(org_id, &stored, opencode))
    }

    /// Stores the organization's AI settings as administrator `actor_id`.
    ///
    /// # Errors
    ///
    /// Returns 400 for refused members (`ai_url_refused` for disallowed `baseUrl`), 403
    /// (`ai_provider_not_allowed` for unapproved `OpenCode`), 409 (`secret_key_required`),
    /// 404 if missing, or store errors.
    pub async fn put_org_ai_settings(
        &self,
        org_id: &str,
        actor_id: &str,
        change: &OrgAiSettingsChange,
    ) -> Result<OrgAiSettingsView, AppError> {
        change.validate()?;
        let opencode = self.opencode_eligibility().await?;
        if change.provider.is_opencode() && !opencode.allowed {
            return Err(ai_provider_not_allowed());
        }
        let base_url = if change.provider.requires_base_url() {
            let raw = change.base_url.as_deref().unwrap_or_default();
            let normalized = self
                .inner
                .assistant
                .check_org_base_url(raw)
                .await
                .map_err(refuse_base_url)?;
            Some(normalized)
        } else {
            None
        };
        let opencode_plan = if change.provider.is_opencode() {
            change.opencode_plan
        } else {
            None
        };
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
        let outcome = self
            .store()
            .put_org_ai_settings(
                &OrgAiChange {
                    enabled: change.enabled,
                    provider: change.provider,
                    base_url,
                    opencode_plan,
                    model: change.model.clone(),
                    api_key,
                },
                actor_id,
            )
            .await
            .or_missing("organization")?;
        let stored = match outcome {
            OrgAiWriteOutcome::Saved(stored) => stored,
            OrgAiWriteOutcome::KeyRequiredForDestinationChange => {
                let mut refused = Refusals::new();
                refused.refuse(
                    "apiKey",
                    RefusalReason::Required,
                    "enter a new apiKey or set clearApiKey when changing provider or baseUrl",
                );
                return Err(refused.into());
            }
            OrgAiWriteOutcome::ProviderNotAllowed => return Err(ai_provider_not_allowed()),
        };
        Ok(self.view_of(org_id, &stored, opencode))
    }

    /// Resolves and validates the optional base URL for a `test_org_ai` request.
    async fn resolve_test_base_url(
        &self,
        provider: AiProvider,
        request: &OrgAiTestRequest,
        stored: &OrgAiSettings,
    ) -> Result<Option<String>, AppError> {
        if provider.requires_base_url() {
            let raw = request
                .base_url
                .as_deref()
                .or_else(|| {
                    stored
                        .provider
                        .requires_base_url()
                        .then_some(stored.base_url.as_deref())
                        .flatten()
                })
                .ok_or_else(|| {
                    let mut refused = Refusals::new();
                    refused.refuse(
                        "baseUrl",
                        RefusalReason::Required,
                        "baseUrl is required for openai_compatible",
                    );
                    AppError::from(refused)
                })?;
            let normalized = self
                .inner
                .assistant
                .check_org_base_url(raw)
                .await
                .map_err(refuse_base_url)?;
            return Ok(Some(normalized));
        }
        if request
            .base_url
            .as_deref()
            .is_some_and(|url| !url.trim().is_empty())
        {
            let mut refused = Refusals::new();
            refused.refuse(
                "baseUrl",
                RefusalReason::Invalid,
                "baseUrl is only allowed for openai_compatible",
            );
            return Err(refused.into());
        }
        Ok(None)
    }

    fn resolve_test_opencode_plan(
        provider: AiProvider,
        request: &OrgAiTestRequest,
        stored: &OrgAiSettings,
    ) -> Result<Option<OpencodePlan>, AppError> {
        if provider.is_opencode() {
            let plan = request
                .opencode_plan
                .or_else(|| {
                    stored
                        .provider
                        .is_opencode()
                        .then_some(stored.opencode_plan)
                        .flatten()
                })
                .ok_or_else(|| {
                    let mut refused = Refusals::new();
                    refused.refuse(
                        "opencodePlan",
                        RefusalReason::Required,
                        "opencodePlan is required for opencode",
                    );
                    AppError::from(refused)
                })?;
            return Ok(Some(plan));
        }
        if request.opencode_plan.is_some() {
            let mut refused = Refusals::new();
            refused.refuse(
                "opencodePlan",
                RefusalReason::Invalid,
                "opencodePlan is only allowed for opencode",
            );
            return Err(refused.into());
        }
        Ok(None)
    }

    /// Resolves the key, target, and effective provider for `test_org_ai`.
    /// Never sends an existing org or operator key to a different provider or URL.
    fn resolve_test_plan(
        &self,
        org_id: &str,
        requested_provider: AiProvider,
        normalized_url: Option<&str>,
        opencode_plan: Option<OpencodePlan>,
        request: &OrgAiTestRequest,
        stored: &OrgAiSettings,
    ) -> Result<TestPlan, AppError> {
        if let Some(plain) = &request.api_key {
            let target = self
                .inner
                .assistant
                .org_target(requested_provider, normalized_url, opencode_plan, None)
                .ok_or_else(ai_not_configured)?;
            return Ok(TestPlan {
                source: AiKeySource::Org,
                key: ApiKey::new(plain),
                target: Some(target),
                effective_provider: requested_provider,
            });
        }
        let same_as_stored = request.provider.is_none_or(|p| p == stored.provider)
            && normalized_url == stored.base_url.as_deref()
            && opencode_plan == stored.opencode_plan;
        if !same_as_stored {
            return Ok(TestPlan {
                source: AiKeySource::None,
                key: None,
                target: None,
                effective_provider: requested_provider,
            });
        }
        let service = self.inner.assistant.service();
        match self.effective_key(org_id, stored) {
            Effective::Org(key) => Ok(TestPlan {
                source: AiKeySource::Org,
                key: Some(key),
                target: self.inner.assistant.org_target(
                    stored.provider,
                    stored.base_url.as_deref(),
                    stored.opencode_plan,
                    None,
                ),
                effective_provider: stored.provider,
            }),
            Effective::Operator(key) => Ok(TestPlan {
                source: AiKeySource::Operator,
                key: Some(key),
                target: self.inner.assistant.operator_target(),
                effective_provider: service.operator_provider(),
            }),
            Effective::None => Ok(TestPlan {
                source: AiKeySource::None,
                key: None,
                target: None,
                effective_provider: requested_provider,
            }),
            Effective::Unreadable => Err(ai_key_unreadable()),
        }
    }

    /// Tries a provider/URL/plan/key/model for an administrator of `org_id` without saving.
    ///
    /// # Errors
    ///
    /// Returns 400 for refused members (`ai_url_refused`), 403 (`ai_provider_not_allowed`
    /// for unapproved `OpenCode`), 429 (`ai_rate_limited`), 503 (`ai_key_unreadable`), or
    /// store errors.
    pub async fn test_org_ai(
        &self,
        org_id: &str,
        user_id: &str,
        request: &OrgAiTestRequest,
    ) -> Result<OrgAiTestResult, AppError> {
        request.validate()?;
        let stored = self.store().org_ai_settings().await?;
        let requested_provider = request.provider.unwrap_or(stored.provider);
        if requested_provider.is_opencode() && !self.opencode_eligibility().await?.allowed {
            return Err(ai_provider_not_allowed());
        }
        let normalized_url = self
            .resolve_test_base_url(requested_provider, request, &stored)
            .await?;
        let opencode_plan = Self::resolve_test_opencode_plan(requested_provider, request, &stored)?;
        let plan = self.resolve_test_plan(
            org_id,
            requested_provider,
            normalized_url.as_deref(),
            opencode_plan,
            request,
            &stored,
        )?;
        let service = self.inner.assistant.service();
        let model = match request.model.as_deref().filter(|m| !m.is_empty()) {
            Some(explicit) => explicit.to_owned(),
            None if plan.effective_provider == stored.provider && !stored.model.is_empty() => {
                stored.model.clone()
            }
            None if plan.source == AiKeySource::Operator => service.default_model().to_owned(),
            None if plan.effective_provider.is_anthropic() => {
                service.anthropic_default_model.clone()
            }
            None => String::new(),
        };
        if !model.is_empty() && !is_model_name_for(plan.effective_provider, &model) {
            return Err(refuse_model(
                RefusalReason::InvalidFormat,
                "model is not a valid model ID for this provider",
            ));
        }
        let (Some(key), Some(target)) = (plan.key, plan.target) else {
            return Ok(OrgAiTestResult {
                outcome: AiTestOutcome::NoKey,
                source: plan.source,
                model,
            });
        };
        if model.is_empty() {
            return Err(refuse_model(
                RefusalReason::Required,
                "model is required for this provider",
            ));
        }
        self.take_ai_turn(user_id, org_id)?;
        let outcome = self.inner.assistant.check(&target, &key, &model).await;
        Ok(OrgAiTestResult {
            outcome,
            source: plan.source,
            model,
        })
    }
}
