//! The AI assistant's way to the providers: one provider-neutral seam (`Assistant`,
//! `Target`, `Answering`, `Piece`, `Finished`, `Failure`) backed by the native Anthropic
//! Messages client and the `OpenAI` Chat Completions client, plus prompts and hourly limits.
//! Who may ask what, and about which block, is the application's (`app::ai`).

mod anthropic;
mod autofill_prompt;
#[cfg(test)]
mod client_tests;
mod events;
#[cfg(test)]
mod guard_tests;
mod instructions;
mod limits;
#[cfg(test)]
mod loopback_http;
mod openai;
#[cfg(test)]
mod openai_tests;
mod prompt;
mod sse;
mod stream;
mod workspace_prompt;

pub(crate) use autofill_prompt::{
    AutofillAsk, AutofillTarget, offered_options, parse_multi_select_value, parse_text_value,
};
pub(crate) use limits::HourlyLimits;
pub(crate) use openai::UrlRefusal;
pub(crate) use prompt::{Ask, Attachment, Prompt, check_context_length};
pub(crate) use stream::{CUT_SHORT, Failure, Finished, Piece, Target};
pub(crate) use workspace_prompt::{WORKSPACE_ANSWER_MAX_TOKENS, WorkspaceAsk, WorkspaceSource};

use fvoci_model::ai::OpencodePlan;
use fvoci_model::{AiProvider, AiTestOutcome, new_id};

use crate::config::ai::{AiService, ApiKey, OperatorProvider};
use crate::egress::Addresses;
use stream::{Endpoint, TokenLimitField};

/// A provider-neutral streamed answer: read piece by piece with [`Answering::next`].
#[derive(Debug)]
pub(crate) enum Answering {
    Anthropic(anthropic::Answering),
    OpenAi(openai::Answering),
}

impl Answering {
    /// The next piece of the answer; `None` after [`Piece::Done`].
    ///
    /// # Errors
    ///
    /// Returns [`Failure`] when the model declines or the stream breaks off.
    pub(crate) async fn next(&mut self) -> Result<Option<Piece>, Failure> {
        match self {
            Self::Anthropic(inner) => inner.next().await,
            Self::OpenAi(inner) => inner.next().await,
        }
    }
}

/// The assistant of the server: the wire clients, the checked configuration, and the
/// hourly request limits.
#[derive(Debug)]
pub(crate) struct Assistant {
    anthropic: anthropic::Anthropic,
    openai_org: openai::OpenAiCompatible,
    openai_operator: openai::OpenAiCompatible,
    service: AiService,
    limits: HourlyLimits,
}

impl Assistant {
    /// The assistant the checked keys describe.
    ///
    /// # Errors
    ///
    /// Returns an error if the TLS of any wire client cannot be set up.
    pub(crate) fn new(service: AiService) -> anyhow::Result<Self> {
        let anthropic = anthropic::Anthropic::new(&service)?;
        let openai_org = openai::OpenAiCompatible::new(&service, service.org_addresses)?;
        let openai_operator = openai::OpenAiCompatible::new(&service, Addresses::Any)?;
        let limits = HourlyLimits::new(service.per_user_hour, service.per_org_hour);
        Ok(Self {
            anthropic,
            openai_org,
            openai_operator,
            service,
            limits,
        })
    }

    /// The keys the assistant was configured with.
    pub(crate) fn service(&self) -> &AiService {
        &self.service
    }

    /// The limits of the requests.
    pub(crate) fn limits(&self) -> &HourlyLimits {
        &self.limits
    }

    /// Validates and normalizes an organization-typed `openai_compatible` base URL.
    ///
    /// # Errors
    ///
    /// Returns [`UrlRefusal`] if the URL is not an allowed public HTTPS endpoint.
    pub(crate) async fn check_org_base_url(&self, raw: &str) -> Result<String, UrlRefusal> {
        self.openai_org.check_org_base_url(raw).await
    }

    /// Builds the outbound [`Target`] for an organization's chosen `provider`, optional
    /// `base_url` (used only for `openai_compatible`), optional `opencode_plan` (used
    /// only for `opencode`), and optional `conversation_id` (used for `x-opencode-session`).
    pub(crate) fn org_target(
        &self,
        provider: AiProvider,
        base_url: Option<&str>,
        opencode_plan: Option<OpencodePlan>,
        conversation_id: Option<&str>,
    ) -> Option<Target> {
        match provider {
            AiProvider::Anthropic => Some(Target::Anthropic),
            AiProvider::Openai | AiProvider::Gemini | AiProvider::Openrouter => {
                let token_limit = if provider == AiProvider::Openai {
                    TokenLimitField::MaxCompletionTokens
                } else {
                    TokenLimitField::MaxTokens
                };
                let preset = provider.preset_base_url()?;
                if let Some(origin) = &self.service.preset_origin {
                    let parsed = reqwest::Url::parse(preset).ok()?;
                    let rewritten = format!("{}{}", origin.trim_end_matches('/'), parsed.path());
                    return Some(Target::OpenAiCompatible(Endpoint {
                        base_url: rewritten,
                        addresses: Addresses::Any,
                        token_limit,
                        opencode_session: None,
                    }));
                }
                Some(Target::OpenAiCompatible(Endpoint {
                    base_url: preset.to_owned(),
                    addresses: Addresses::PublicOnly,
                    token_limit,
                    opencode_session: None,
                }))
            }
            AiProvider::OpenaiCompatible => {
                let url = base_url?.trim();
                (!url.is_empty()).then(|| {
                    Target::OpenAiCompatible(Endpoint {
                        base_url: url.trim_end_matches('/').to_owned(),
                        addresses: self.service.org_addresses,
                        token_limit: TokenLimitField::MaxTokens,
                        opencode_session: None,
                    })
                })
            }
            AiProvider::Opencode => {
                let plan = opencode_plan?;
                let session = conversation_id
                    .filter(|id| !id.is_empty())
                    .map_or_else(new_id, str::to_owned);
                Some(Target::OpenAiCompatible(Endpoint {
                    base_url: format!("{}{}", self.service.opencode_url, plan.path_suffix()),
                    addresses: self.service.opencode_addresses,
                    token_limit: TokenLimitField::MaxTokens,
                    opencode_session: Some(session),
                }))
            }
        }
    }

    /// Builds the outbound [`Target`] for the operator's default provider.
    pub(crate) fn operator_target(&self) -> Option<Target> {
        match &self.service.operator {
            OperatorProvider::Anthropic { .. } => Some(Target::Anthropic),
            OperatorProvider::OpenAiCompatible { url, .. } => (!url.is_empty()).then(|| {
                Target::OpenAiCompatible(Endpoint {
                    base_url: url.clone(),
                    addresses: Addresses::Any,
                    token_limit: TokenLimitField::MaxTokens,
                    opencode_session: None,
                })
            }),
        }
    }

    /// Sends `prompt` to `target` with `key` and `model`, returning a provider-neutral
    /// streamed [`Answering`] handle.
    ///
    /// # Errors
    ///
    /// Returns [`Failure`] if the provider rejects or cannot fulfill the request.
    pub(crate) async fn ask(
        &self,
        target: &Target,
        key: &ApiKey,
        model: &str,
        prompt: &Prompt,
        max_tokens: u32,
    ) -> Result<Answering, Failure> {
        match target {
            Target::Anthropic => self
                .anthropic
                .ask(key, model, prompt, max_tokens)
                .await
                .map(Answering::Anthropic),
            Target::OpenAiCompatible(endpoint) => self
                .openai_client(endpoint.addresses)
                .ask(endpoint, key, model, prompt, max_tokens)
                .await
                .map(Answering::OpenAi),
        }
    }

    /// Verifies `key` and `model` against `target`.
    pub(crate) async fn check(&self, target: &Target, key: &ApiKey, model: &str) -> AiTestOutcome {
        match target {
            Target::Anthropic => self.anthropic.check(key, model).await,
            Target::OpenAiCompatible(endpoint) => {
                self.openai_client(endpoint.addresses)
                    .check(endpoint, key, model)
                    .await
            }
        }
    }

    fn openai_client(&self, addresses: Addresses) -> &openai::OpenAiCompatible {
        match addresses {
            Addresses::PublicOnly => &self.openai_org,
            Addresses::Any => &self.openai_operator,
        }
    }
}
