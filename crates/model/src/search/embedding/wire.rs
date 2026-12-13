//! What the API says of an organization's embeddings and takes for them, and what a
//! search says of its vectors.

use std::fmt;

use serde::{Deserialize, Serialize};

use super::Provider;
use crate::paper::PaperSearchHit;

/// Whether a search ranked by vectors too, and why not where it did not: it never
/// fails for them, and goes on by its words alone.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, utoipa::ToSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum VectorsUsed {
    /// By its words and by vectors, the two joined by their ranks.
    On,
    /// The organization has no vectors: a space of a person, a plan without them, no
    /// service, or a search they do not serve (a card's number).
    #[default]
    VectorsOff,
    /// Its text is still being embedded by a model it just changed to.
    Indexing,
    /// The searches by vectors that may run at once were all running.
    Busy,
    /// The provider was failing, and is left alone for a while.
    BreakerOpen,
    /// The provider, or the database, did not answer in time.
    Timeout,
    /// The provider said to come back later.
    RateLimited,
    /// The provider failed otherwise.
    ProviderFailed,
}

impl VectorsUsed {
    /// The word it is said by.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::On => "on",
            Self::VectorsOff => "vectors_off",
            Self::Indexing => "indexing",
            Self::Busy => "busy",
            Self::BreakerOpen => "breaker_open",
            Self::Timeout => "timeout",
            Self::RateLimited => "rate_limited",
            Self::ProviderFailed => "provider_failed",
        }
    }
}

/// Where an organization's text goes now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum EmbeddingsServing {
    /// The platform's own service.
    Platform,
    /// The provider the organization chose, with its key.
    Own,
    /// Nowhere: its search is by its words alone (`whyNone` says why).
    None,
}

/// How far an organization's embeddings have come, each count up to `cap`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct EmbeddingsProgress {
    /// Chunks embedded by the active model.
    pub embedded_chunks: i64,
    /// Sources still owed an embedding.
    pub owed: i64,
    /// Sources given up on after their text failed too often; a change of the
    /// settings gives them another go.
    pub failed: i64,
    /// Whether its text is still being queued again after a change of model.
    pub backfilling: bool,
    /// The most each count says.
    pub cap: i64,
}

/// The embeddings of an organization, for its administrators.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct OrgEmbeddingsView {
    /// Who makes them, as its administrators chose.
    pub provider: Provider,
    /// The provider's model they chose; empty for its default.
    pub model: String,
    /// The organization's own endpoint, for `custom`.
    pub endpoint: Option<String>,
    /// Whether a key of the organization's own is stored; it is never answered.
    pub has_api_key: bool,
    /// The last characters of that key behind an ellipsis; empty for none.
    pub key_hint: String,
    /// Whether the platform's service is refused to it.
    pub private_only: bool,
    /// The providers its plan lets it choose.
    pub providers: Vec<Provider>,
    /// Whether its plan lets it refuse the platform's service (`privateOnly`) and use
    /// an endpoint of its own.
    pub can_enforce_private: bool,
    /// Where its text goes now.
    pub serving: EmbeddingsServing,
    /// Why it goes nowhere, where it does not: `personal_space`, `not_entitled`,
    /// `private_only`, `no_service`, `no_key` or `bad_endpoint`.
    pub why_none: Option<String>,
    /// The model of its vectors now (`provider:model@1024`); `null` for none.
    pub active_model: Option<String>,
    /// How far its embeddings have come.
    pub progress: EmbeddingsProgress,
    /// Until when its provider is left alone, after it failed (milliseconds since the
    /// epoch); `null` while it is not.
    pub paused_until: Option<i64>,
    /// Why, in a word, while it is.
    pub pause_reason: Option<String>,
    /// When its administrators last changed them; 0 for never.
    pub updated_at: i64,
}

/// A change of an organization's embeddings, whole: what is not changed is given as
/// it is, but the key, which is never answered.
#[derive(Clone, PartialEq, Eq, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OrgEmbeddingsChange {
    /// Who is to make them.
    pub provider: Provider,
    /// The provider's model; left out or empty for its default.
    #[serde(default)]
    #[schema(max_length = 128)]
    pub model: Option<String>,
    /// An HTTPS endpoint of the organization's own, for `custom` alone.
    #[serde(default)]
    #[schema(max_length = 512)]
    pub endpoint: Option<String>,
    /// A key of the organization's own to store, sealed; left out, the stored key
    /// stays, for the same provider and endpoint.
    #[serde(default)]
    #[schema(max_length = 512)]
    pub api_key: Option<String>,
    /// Whether to remove the stored key.
    #[serde(default)]
    pub clear_api_key: bool,
    /// Whether to refuse the platform's service.
    #[serde(default)]
    pub private_only: bool,
}

impl fmt::Debug for OrgEmbeddingsChange {
    /// Says whether a key is given, never the key.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OrgEmbeddingsChange")
            .field("provider", &self.provider)
            .field("model", &self.model)
            .field("endpoint", &self.endpoint)
            .field("has_api_key", &self.api_key.is_some())
            .field("clear_api_key", &self.clear_api_key)
            .field("private_only", &self.private_only)
            .finish()
    }
}

/// How a try of the organization's embeddings went: a vector of 1,024 finite
/// dimensions asked of where its text goes now, for a text of no member's.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct OrgEmbeddingsTestResult {
    /// `ok` for a vector as it must be; else why not, in a word: one of `whyNone`'s
    /// where the text goes nowhere, or of the search's `vectors`.
    pub outcome: String,
    /// The model asked; `null` where none was.
    pub model: Option<String>,
}

/// The papers most like one, by the vectors their pages already have.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SimilarPapers {
    /// Up to five papers, the likest first, each at its likest page.
    pub hits: Vec<PaperSearchHit>,
    /// Whether vectors answered: `vectors_off` where the organization has none.
    pub vectors: VectorsUsed,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_never_says_its_key() {
        let change: OrgEmbeddingsChange = serde_json::from_value(serde_json::json!({
            "provider": "openai", "apiKey": "sk-secret-value"
        }))
        .expect("a change");
        assert_eq!(change.api_key.as_deref(), Some("sk-secret-value"));
        let said = format!("{change:?}");
        assert!(!said.contains("sk-secret"), "{said}");
        assert!(said.contains("has_api_key: true"), "{said}");
    }

    #[test]
    fn what_a_search_says_of_its_vectors_is_a_word_of_its_own() {
        let all = [
            VectorsUsed::On,
            VectorsUsed::VectorsOff,
            VectorsUsed::Indexing,
            VectorsUsed::Busy,
            VectorsUsed::BreakerOpen,
            VectorsUsed::Timeout,
            VectorsUsed::RateLimited,
            VectorsUsed::ProviderFailed,
        ];
        for used in all {
            assert_eq!(
                serde_json::to_value(used).expect("a word"),
                serde_json::json!(used.as_str())
            );
        }
    }
}
