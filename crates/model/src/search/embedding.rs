//! The embeddings of what the search finds: who makes them ([`Provider`]), the model
//! every vector is kept with ([`ModelId`]), and a vector as a model answered it, parsed
//! before anything stores it ([`Embedding`]): 1,024 finite components that are not all
//! zero, made to length 1. What is embedded is a [`Chunk`] of at most
//! [`MAX_CHUNK_TOKENS`] tokens of a source's text (`chunk`).
//!
//! 1,024 dimensions serve `BAAI/bge-m3`, `multilingual-e5-large`, `OpenAI`'s
//! `text-embedding-3-*` with `dimensions = 1024`, Gemini with `outputDimensionality =
//! 1024` and Voyage's `voyage-3*` alike: a change of model changes no column.

mod chunk;
mod wire;

pub use chunk::{
    Chunk, MAX_CHUNK_TOKENS, MAX_CHUNKS, MAX_QUERY_TOKENS, TokenUnit, chunks, query_text,
};
pub use wire::{
    EmbeddingsProgress, EmbeddingsServing, OrgEmbeddingsChange, OrgEmbeddingsTestResult,
    OrgEmbeddingsView, SimilarPapers, VectorsUsed,
};

use std::fmt;

use serde::{Deserialize, Serialize};

/// The dimensions of every vector kept: those of the column (`halfvec(1024)`).
pub const DIMENSIONS: usize = 1024;

/// The most characters of a model's name.
pub const MAX_MODEL_CHARS: usize = 128;

/// The most characters of a custom embedding endpoint URL.
pub const MAX_ENDPOINT_CHARS: usize = 512;

/// The most characters of an embedding provider API key.
pub const MAX_KEY_CHARS: usize = 512;

/// Who makes an organization's embeddings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum Provider {
    /// The platform's own model, on the operator's lanes (`FVOCI_EMBED_*_URL`).
    Hosted,
    /// `OpenAI`'s embeddings API, with the organization's key.
    #[serde(rename = "openai")]
    OpenAi,
    /// Google's Gemini API, with the organization's key.
    Gemini,
    /// Voyage AI's API, with the organization's key.
    Voyage,
    /// An HTTPS endpoint of the organization's own (a TEI or `llama-server` it runs),
    /// with its key: an organization whose plan lets it keep its embeddings private.
    Custom,
}

words!(
    Provider,
    ParseProviderError,
    Hosted => "hosted",
    OpenAi => "openai",
    Gemini => "gemini",
    Voyage => "voyage",
    Custom => "custom",
);

/// A word that names no provider.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0:?} is no provider of embeddings")]
pub struct ParseProviderError(String);

impl Provider {
    /// Whether it cannot be asked without the organization's own key: the public
    /// providers. The platform's has the operator's, and an endpoint of the
    /// organization's own (`custom`, a TEI or a `llama-server` of its own) may ask for
    /// none.
    #[must_use]
    pub const fn takes_a_key(self) -> bool {
        matches!(self, Self::OpenAi | Self::Gemini | Self::Voyage)
    }
}

/// The name of a model, as its provider spells it: 1 to [`MAX_MODEL_CHARS`] ASCII
/// letters, digits and `.-_:/@`, such as `BAAI/bge-m3` or `text-embedding-3-large`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
#[serde(transparent)]
pub struct ModelName(String);

/// A model's name that is none.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("a model's name is 1 to {MAX_MODEL_CHARS} ASCII letters, digits and .-_:/@")]
pub struct ParseModelNameError;

impl std::str::FromStr for ModelName {
    type Err = ParseModelNameError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let fits = |c: char| c.is_ascii_alphanumeric() || ".-_:/@".contains(c);
        if text.is_empty() || text.len() > MAX_MODEL_CHARS || !text.chars().all(fits) {
            return Err(ParseModelNameError);
        }
        Ok(Self(text.to_owned()))
    }
}

impl ModelName {
    /// The name as its provider spells it.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for ModelName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// The model a vector was made by: its provider, its name and its dimensions (always
/// [`DIMENSIONS`]). Vectors of two models are never compared.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ModelId {
    /// Who made it.
    pub provider: Provider,
    /// Which of the provider's models.
    pub model: ModelName,
}

impl ModelId {
    /// The dimensions of the model's vectors as the column keeps them.
    #[must_use]
    pub const fn dimensions(&self) -> i16 {
        // [`DIMENSIONS`], as a test holds.
        1024
    }

    /// How the model's tokenizer counts what is sent: by characters for the
    /// `SentencePiece` models of XLM-RoBERTa (`bge-m3`, `multilingual-e5`), whose every
    /// token covers a character at least, and by bytes for every other, whose tokens may
    /// be single bytes (byte-level BPE, or `SentencePiece` that falls back to bytes).
    #[must_use]
    pub fn token_unit(&self) -> TokenUnit {
        let name = self.model.as_str().to_ascii_lowercase();
        if name.contains("bge-m3") || name.contains("multilingual-e5") {
            TokenUnit::Char
        } else {
            TokenUnit::Byte
        }
    }
}

impl fmt::Display for ModelId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}@{}", self.provider, self.model, DIMENSIONS)
    }
}

/// Why a vector a model answered is not kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum VectorRefusal {
    /// It has another number of dimensions than [`DIMENSIONS`].
    #[error("the vector has {0} dimensions, not {DIMENSIONS}")]
    Dimensions(usize),
    /// A component is not a finite number (`NaN`, or infinite), at this index.
    #[error("the vector's component {0} is not a finite number")]
    NotFinite(usize),
    /// Every component is zero: it has no direction to compare.
    #[error("the vector is zero")]
    Zero,
}

impl VectorRefusal {
    /// The word a failure of the job records for it.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Dimensions(_) => "vector_dimensions",
            Self::NotFinite(_) => "vector_not_finite",
            Self::Zero => "vector_zero",
        }
    }
}

/// A vector as it is kept: [`DIMENSIONS`] finite components of length 1 together, each
/// within `[-1, 1]` and so within what `halfvec` holds.
#[derive(Clone, PartialEq)]
pub struct Embedding(Box<[f32]>);

impl Embedding {
    /// The vector a model answered, checked and made of length 1.
    ///
    /// # Errors
    ///
    /// Refuses one of another length, with a component that is not finite, or whose
    /// components are all zero (or so small that its length is not a finite positive
    /// number).
    pub fn parse(components: &[f32]) -> Result<Self, VectorRefusal> {
        if components.len() != DIMENSIONS {
            return Err(VectorRefusal::Dimensions(components.len()));
        }
        if let Some(at) = components.iter().position(|c| !c.is_finite()) {
            return Err(VectorRefusal::NotFinite(at));
        }
        // Scaled by the largest first, the squares sum to no more than 1,024 and no less
        // than 1: no component overflows, and none that counts underflows.
        let largest = components.iter().fold(0.0_f32, |most, c| most.max(c.abs()));
        if largest <= 0.0 {
            return Err(VectorRefusal::Zero);
        }
        let length = components
            .iter()
            .map(|c| (c / largest) * (c / largest))
            .sum::<f32>()
            .sqrt();
        let unit: Box<[f32]> = components
            .iter()
            .map(|c| (c / largest / length).clamp(-1.0, 1.0))
            .collect();
        Ok(Self(unit))
    }

    /// The components, of length 1 together.
    #[must_use]
    pub fn components(&self) -> &[f32] {
        &self.0
    }

    /// The vector as pgvector reads it (`[0.1,-0.2,…]`), to be cast to `halfvec(1024)`.
    #[must_use]
    pub fn to_sql_text(&self) -> String {
        let mut text = String::with_capacity(self.0.len() * 12 + 2);
        text.push('[');
        for (at, component) in self.0.iter().enumerate() {
            if at > 0 {
                text.push(',');
            }
            text.push_str(&component.to_string());
        }
        text.push(']');
        text
    }
}

impl fmt::Debug for Embedding {
    /// The length alone: a vector says something of the text it was made of.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Embedding({} dimensions)", self.0.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(first: f32, rest: f32) -> Vec<f32> {
        let mut components = vec![rest; DIMENSIONS];
        components[0] = first;
        components
    }

    #[test]
    fn a_vector_is_kept_of_length_one_and_of_1024_dimensions_alone() {
        let kept = Embedding::parse(&of(3.0, 0.0)).expect("a vector");
        assert_eq!(kept.components()[0], 1.0);
        let kept = Embedding::parse(&of(1.0, 1.0)).expect("a vector");
        let length: f32 = kept.components().iter().map(|c| c * c).sum::<f32>().sqrt();
        assert!((length - 1.0).abs() < 1e-4, "{length}");
        for refused in [vec![1.0; 768], vec![1.0; 1025], Vec::new()] {
            let length = refused.len();
            assert_eq!(
                Embedding::parse(&refused),
                Err(VectorRefusal::Dimensions(length))
            );
        }
    }

    #[test]
    fn a_vector_that_is_not_finite_or_is_zero_is_refused() {
        assert_eq!(
            Embedding::parse(&of(f32::NAN, 0.1)),
            Err(VectorRefusal::NotFinite(0))
        );
        let mut infinite = of(0.1, 0.1);
        infinite[700] = f32::NEG_INFINITY;
        assert_eq!(
            Embedding::parse(&infinite),
            Err(VectorRefusal::NotFinite(700))
        );
        assert_eq!(Embedding::parse(&of(0.0, 0.0)), Err(VectorRefusal::Zero));
        let large = Embedding::parse(&of(f32::MAX, f32::MAX)).expect("large components");
        assert!(
            (large.components()[0] - 1.0 / 32.0).abs() < 1e-6,
            "large components overflow no sum: {}",
            large.components()[0]
        );
    }

    #[test]
    fn a_vector_is_written_as_pgvector_reads_it() {
        let kept = Embedding::parse(&of(2.0, 0.0)).expect("a vector");
        let text = kept.to_sql_text();
        assert!(text.starts_with("[1,0,0,"), "{text:.20}");
        assert_eq!(text.matches(',').count(), DIMENSIONS - 1);
        assert!(!format!("{kept:?}").contains('['), "{kept:?}");
    }

    #[test]
    fn a_model_is_named_by_its_provider_its_name_and_its_dimensions() {
        let model: ModelName = "BAAI/bge-m3".parse().expect("a name");
        let id = ModelId {
            provider: Provider::Hosted,
            model,
        };
        assert_eq!(id.to_string(), "hosted:BAAI/bge-m3@1024");
        assert_eq!(usize::try_from(id.dimensions()), Ok(DIMENSIONS));
        assert_eq!(id.token_unit(), TokenUnit::Char);
        let id = ModelId {
            provider: Provider::OpenAi,
            model: "text-embedding-3-large".parse().expect("a name"),
        };
        assert_eq!(id.token_unit(), TokenUnit::Byte);
        for refused in ["", "a b", "모델", &"m".repeat(MAX_MODEL_CHARS + 1)] {
            assert!(refused.parse::<ModelName>().is_err(), "{refused:?}");
        }
        assert_eq!("openai".parse(), Ok(Provider::OpenAi));
        assert!(!Provider::Hosted.takes_a_key() && !Provider::Custom.takes_a_key());
        assert!(Provider::OpenAi.takes_a_key() && Provider::Voyage.takes_a_key());
    }
}
