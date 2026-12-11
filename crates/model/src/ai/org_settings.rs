//! Organization AI assistant settings and key-test wire types.

use std::fmt;

use serde::{Deserialize, Serialize};

use super::opencode::{OpencodeApprovalRecord, OpencodePlan};
use super::provider::{
    AI_MAX_BASE_URL_CHARS, AiProvider, is_ai_api_key, is_ai_model_name, is_model_name_for,
    is_openai_model_name,
};
use super::{AI_MAX_API_KEY_CHARS, AI_MAX_MODEL_CHARS};
use crate::refusal::{RefusalReason, Refusals};

/// Whose API key the assistant of an organization uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum AiKeySource {
    /// The organization's own, which its administrators stored.
    Org,
    /// The server operator's, for the organizations that store none.
    Operator,
    /// Nobody's: the assistant cannot be used.
    None,
}

/// An organization's settings of the AI assistant, as its administrators read them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each boolean is an independent JSON wire field of OrgAiSettingsView"
)]
pub struct OrgAiSettingsView {
    /// Whether the members may use the assistant.
    pub enabled: bool,
    /// The provider chosen by the organization.
    pub provider: AiProvider,
    /// Base URL for `openai_compatible`; omitted for all other providers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub base_url: Option<String>,
    /// `OpenCode` plan (`pay_as_you_go` or `go`); omitted for all other providers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub opencode_plan: Option<OpencodePlan>,
    /// Whether this organization is allowed to select `OpenCode` (instance org or active approval).
    pub opencode_allowed: bool,
    /// Active or stored written approval for `OpenCode`, when applicable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub opencode_approval: Option<OpencodeApprovalRecord>,
    /// The model the organization asks for; empty for `defaultModel` (Anthropic).
    pub model: String,
    /// The server's default model when the organization names none.
    pub default_model: String,
    /// Whether the organization stored an API key of its own.
    pub has_org_api_key: bool,
    /// What the organization's key is shown by (`…abcd`); empty without one.
    pub key_hint: String,
    /// Whether the server's operator gives a key the organization may use without one.
    pub operator_key_available: bool,
    /// The provider format of the operator's default (`anthropic` or `openai_compatible`).
    pub operator_provider: AiProvider,
    /// Whose key a request uses now: the organization's before the operator's.
    pub effective_source: AiKeySource,
    /// When the settings were last changed, in milliseconds since the Unix epoch; 0 if never.
    pub updated_at: i64,
}

/// Redacts a base URL in `Debug` output if it might contain credentials.
fn shown_base_url(url: Option<&str>) -> Option<&str> {
    url.map(|u| if u.contains('@') { "<hidden>" } else { u })
}

/// Validates an optional API key member into `refused`.
fn validate_api_key(api_key: Option<&str>, refused: &mut Refusals) {
    let Some(key) = api_key else {
        return;
    };
    let reason = if key.trim().is_empty() {
        Some(RefusalReason::Required)
    } else if key.len() > AI_MAX_API_KEY_CHARS {
        Some(RefusalReason::TooLong)
    } else if !is_ai_api_key(key) {
        Some(RefusalReason::InvalidCharacters)
    } else {
        None
    };
    if let Some(reason) = reason {
        refused.refuse(
            "apiKey",
            reason,
            format!(
                "apiKey must be 1 to {AI_MAX_API_KEY_CHARS} printable characters \
                 without spaces"
            ),
        );
    }
}

#[derive(Clone, Copy)]
enum ModelRequirement {
    Optional,
    Required,
}

/// Validates a model ID against `provider` into `refused`.
fn validate_model(
    provider: AiProvider,
    model: &str,
    requirement: ModelRequirement,
    refused: &mut Refusals,
) {
    if model.is_empty() {
        if matches!(requirement, ModelRequirement::Required) {
            refused.refuse(
                "model",
                RefusalReason::Required,
                "model is required for this provider",
            );
        }
        return;
    }
    if !is_model_name_for(provider, model) {
        let reason = if model.len() > AI_MAX_MODEL_CHARS {
            RefusalReason::TooLong
        } else {
            RefusalReason::InvalidFormat
        };
        let detail = if provider.is_anthropic() {
            "model must be a model's name: lower-case letters, digits, '-', '.' and '_', \
             not an API key"
        } else {
            "model must be a short model ID of ASCII letters, digits, '-', '.', '_', '/' or ':', \
             not an API key"
        };
        refused.refuse("model", reason, detail);
    }
}

/// What an administrator sets of the organization's AI assistant.
#[derive(Clone, PartialEq, Eq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OrgAiSettingsChange {
    /// Whether the members may use the assistant.
    pub enabled: bool,
    /// The provider to use; defaults to `anthropic`.
    #[serde(default)]
    pub provider: AiProvider,
    /// Base URL for `openai_compatible` (`https://...`); omitted for all other providers.
    #[serde(default)]
    #[schema(nullable = false, max_length = 512)]
    pub base_url: Option<String>,
    /// `OpenCode` plan (`pay_as_you_go` or `go`); required when `provider` is `opencode`,
    /// omitted for all other providers.
    #[serde(default)]
    #[schema(nullable = false)]
    pub opencode_plan: Option<OpencodePlan>,
    /// The model to ask for; empty for the server's default (Anthropic only).
    #[serde(default)]
    #[schema(max_length = 100)]
    pub model: String,
    /// A new API key of the organization's own, stored sealed. Left out, the stored key stays.
    #[serde(default)]
    #[schema(nullable = false, max_length = 512)]
    pub api_key: Option<String>,
    /// `true` removes the organization's key. Not together with `apiKey`.
    #[serde(default)]
    pub clear_api_key: bool,
}

impl OrgAiSettingsChange {
    /// Checks the members.
    ///
    /// # Errors
    ///
    /// Returns every member that is refused: `baseUrl`, `model`, `apiKey`, or `clearApiKey`.
    pub fn validate(&self) -> Result<(), Refusals> {
        let mut refused = Refusals::new();
        validate_model(
            self.provider,
            &self.model,
            if self.provider.is_anthropic() {
                ModelRequirement::Optional
            } else {
                ModelRequirement::Required
            },
            &mut refused,
        );
        let trimmed_url = self.base_url.as_deref().map(str::trim);
        if self.provider.requires_base_url() {
            match trimmed_url {
                None | Some("") => refused.refuse(
                    "baseUrl",
                    RefusalReason::Required,
                    "baseUrl is required for openai_compatible",
                ),
                Some(url) if url.len() > AI_MAX_BASE_URL_CHARS => refused.refuse(
                    "baseUrl",
                    RefusalReason::TooLong,
                    format!("baseUrl must be at most {AI_MAX_BASE_URL_CHARS} characters"),
                ),
                Some(_) => {}
            }
        } else if trimmed_url.is_some_and(|url| !url.is_empty()) {
            refused.refuse(
                "baseUrl",
                RefusalReason::Invalid,
                "baseUrl is only allowed for openai_compatible",
            );
        }
        if self.provider.is_opencode() {
            if self.opencode_plan.is_none() {
                refused.refuse(
                    "opencodePlan",
                    RefusalReason::Required,
                    "opencodePlan is required for opencode",
                );
            }
        } else if self.opencode_plan.is_some() {
            refused.refuse(
                "opencodePlan",
                RefusalReason::Invalid,
                "opencodePlan is only allowed for opencode",
            );
        }
        validate_api_key(self.api_key.as_deref(), &mut refused);
        if self.api_key.is_some() && self.clear_api_key {
            refused.refuse(
                "clearApiKey",
                RefusalReason::Invalid,
                "clearApiKey is not given together with apiKey",
            );
        }
        refused.into_result()
    }
}

impl fmt::Debug for OrgAiSettingsChange {
    /// Leaves out the key (and any URL credentials), saying only whether a key is given.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OrgAiSettingsChange")
            .field("enabled", &self.enabled)
            .field("provider", &self.provider)
            .field("base_url", &shown_base_url(self.base_url.as_deref()))
            .field("opencode_plan", &self.opencode_plan)
            .field("model", &self.model)
            .field("sets_api_key", &self.api_key.is_some())
            .field("clear_api_key", &self.clear_api_key)
            .finish()
    }
}

/// What an administrator tries: a provider, URL, key and model before storing, or what is stored.
#[derive(Clone, PartialEq, Eq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OrgAiTestRequest {
    /// A provider to try in place of the organization's stored provider.
    #[serde(default)]
    #[schema(nullable = false)]
    pub provider: Option<AiProvider>,
    /// A base URL to try when testing `openai_compatible`.
    #[serde(default)]
    #[schema(nullable = false, max_length = 512)]
    pub base_url: Option<String>,
    /// An `OpenCode` plan to try when testing `opencode`.
    #[serde(default)]
    #[schema(nullable = false)]
    pub opencode_plan: Option<OpencodePlan>,
    /// A key to try in place of the one a request would use now.
    #[serde(default)]
    #[schema(nullable = false, max_length = 512)]
    pub api_key: Option<String>,
    /// A model to try in place of the organization's.
    #[serde(default)]
    #[schema(nullable = false, max_length = 100)]
    pub model: Option<String>,
}

impl OrgAiTestRequest {
    /// Checks the members.
    ///
    /// # Errors
    ///
    /// Returns refused members for `apiKey`, `baseUrl`, or `model`.
    pub fn validate(&self) -> Result<(), Refusals> {
        let mut refused = Refusals::new();
        validate_api_key(self.api_key.as_deref(), &mut refused);
        let trimmed_url = self.base_url.as_deref().map(str::trim);
        if let Some(url) = trimmed_url {
            if url.len() > AI_MAX_BASE_URL_CHARS {
                refused.refuse(
                    "baseUrl",
                    RefusalReason::TooLong,
                    format!("baseUrl must be at most {AI_MAX_BASE_URL_CHARS} characters"),
                );
            } else if self.provider.is_some_and(|p| !p.requires_base_url()) && !url.is_empty() {
                refused.refuse(
                    "baseUrl",
                    RefusalReason::Invalid,
                    "baseUrl is only allowed for openai_compatible",
                );
            } else if self.provider == Some(AiProvider::OpenaiCompatible) && url.is_empty() {
                refused.refuse(
                    "baseUrl",
                    RefusalReason::Required,
                    "baseUrl is required for openai_compatible",
                );
            }
        }
        if self.provider.is_some_and(|p| !p.is_opencode()) && self.opencode_plan.is_some() {
            refused.refuse(
                "opencodePlan",
                RefusalReason::Invalid,
                "opencodePlan is only allowed for opencode",
            );
        }
        if let Some(model) = self.model.as_deref()
            && !model.is_empty()
        {
            let provider = self.provider.unwrap_or(AiProvider::OpenaiCompatible);
            if self.provider.is_some() {
                validate_model(provider, model, ModelRequirement::Optional, &mut refused);
            } else if !is_ai_model_name(model) && !is_openai_model_name(model) {
                validate_model(
                    AiProvider::OpenaiCompatible,
                    model,
                    ModelRequirement::Optional,
                    &mut refused,
                );
            }
        }
        refused.into_result()
    }
}

impl fmt::Debug for OrgAiTestRequest {
    /// Leaves out the key (and any URL credentials), saying only whether one is given.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OrgAiTestRequest")
            .field("provider", &self.provider)
            .field("base_url", &shown_base_url(self.base_url.as_deref()))
            .field("opencode_plan", &self.opencode_plan)
            .field("tries_api_key", &self.api_key.is_some())
            .field("model", &self.model)
            .finish()
    }
}

/// How a try of a key ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum AiTestOutcome {
    /// The provider took the key, and knows the model.
    Ok,
    /// The provider refused the key.
    KeyRejected,
    /// The provider took the key, but knows no such model.
    ModelNotFound,
    /// The provider refused the model from this client (for example `OpenCode` free-tier models).
    ModelNotAllowed,
    /// The provider asks to try later.
    RateLimited,
    /// The provider could not be reached, or answered with an error of its own.
    Unreachable,
    /// There is no key to try: neither one given, nor the organization's, nor the operator's.
    NoKey,
}

/// What a try of a key found. The key is not in it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct OrgAiTestResult {
    /// How it ended.
    pub outcome: AiTestOutcome,
    /// Whose key was tried; `none` for [`AiTestOutcome::NoKey`].
    pub source: AiKeySource,
    /// The model tried.
    pub model: String,
}
