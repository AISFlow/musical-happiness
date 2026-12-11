//! One call of a provider: the chunks sent, at most [`MAX_INPUTS`] of them and of
//! [`MAX_ASKED_BYTES`] together, checked before anything is sent; the answer read under
//! a bound of its size ([`answer_cap`]), refused by its declared length before a byte of
//! it is read, and all of it by the deadline; decoded as the provider's shape
//! ([`super::codec`]).

use std::fmt;
use std::time::{Duration, Instant};

use fvoci_model::search::embedding::{Embedding, ModelName, Provider, VectorRefusal};

use super::breaker::Whose;
pub(crate) use super::codec::Purpose;
use super::codec::{self, Undecoded};
use super::route::{Route, TenantEndpoint};
use crate::config::search::{EmbedKey, EmbedService, PlatformLane};
use crate::egress::is_refused_address;

/// The most chunks one call sends: the index lane's micro-batch.
pub(crate) const MAX_INPUTS: usize = 8;

/// The most bytes of text one call sends, its chunks together: eight chunks of at most
/// 512 tokens, each at most four bytes a character, with room to spare. Under the
/// 256 KiB the platform's proxy takes.
pub(crate) const MAX_ASKED_BYTES: usize = 64 * 1024;

/// How long a call of an organization's own provider may take, at most.
const TENANT_TIMEOUT: Duration = Duration::from_secs(30);

/// The most bytes of an answer of `inputs` vectors: about 22 bytes a component in JSON,
/// 1,024 of them each, and what the shape adds.
pub(crate) const fn answer_cap(inputs: usize) -> usize {
    inputs * 48 * 1024 + 16 * 1024
}

/// Why a call gave no vectors.
/// Whose a failure is ([`Failure::blame`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Blame {
    /// The provider's, whatever was sent.
    Provider,
    /// The text sent.
    Text,
    /// Either: what the other sources of the turn came to tells.
    Either,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Failure {
    /// What was to be sent is more than a call sends.
    TooMuchAsked,
    /// No answer by the deadline.
    Timeout,
    /// The guard refused the provider's address (a private one, through its name).
    RefusedAddress,
    /// No connection, or the connection broke.
    Network,
    /// An answer of this status: a redirect is one, as no redirect is followed.
    Status(u16),
    /// An answer longer than its bound.
    TooLarge,
    /// An answer that is not the provider's vectors.
    Undecoded(Undecoded),
}

impl Failure {
    /// The word the queue records it by.
    pub(crate) fn as_str(&self) -> &'static str {
        match self {
            Self::TooMuchAsked => "too_much_asked",
            Self::Timeout => "timeout",
            Self::RefusedAddress => "refused_address",
            Self::Network => "network",
            Self::Status(401 | 403) => "key_refused",
            Self::Status(429) => "rate_limited",
            Self::Status(300..=399) => "redirected",
            Self::Status(500..=599) => "provider_error",
            Self::Status(_) => "refused",
            Self::TooLarge => "answer_too_large",
            Self::Undecoded(Undecoded::Shape) => "answer_shape",
            Self::Undecoded(Undecoded::Count) => "vector_count",
            Self::Undecoded(Undecoded::Vector(refusal)) => refusal.as_str(),
        }
    }

    /// Whose it is: of the provider, the organization left alone for a while rather
    /// than a source given up on, or of one source's text. An answer that is not the
    /// provider's shape, has another number of vectors, or vectors of other dimensions is
    /// the provider's (or its model's) whatever was sent; a vector that is not a number,
    /// or has no direction, is of the text it was made of; a refusal of what was sent
    /// (400, 413, 422: a text longer than the provider takes, or a model it does not
    /// serve) may be either.
    pub(crate) const fn blame(&self) -> Blame {
        match self {
            Self::Status(400 | 413 | 422) => Blame::Either,
            Self::Timeout
            | Self::RefusedAddress
            | Self::Network
            | Self::Status(_)
            | Self::TooLarge
            | Self::Undecoded(
                Undecoded::Shape
                | Undecoded::Count
                | Undecoded::Vector(VectorRefusal::Dimensions(_)),
            ) => Blame::Provider,
            Self::TooMuchAsked
            | Self::Undecoded(Undecoded::Vector(
                VectorRefusal::NotFinite(_) | VectorRefusal::Zero,
            )) => Blame::Text,
        }
    }
}

impl fmt::Display for Failure {
    /// The word alone: never the provider's answer, which may repeat what was sent.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Whom a call goes to.
#[derive(Debug, Clone)]
pub(crate) enum Target<'a> {
    /// A lane of the platform's service.
    Platform {
        lane: &'a PlatformLane,
        key: Option<&'a EmbedKey>,
        model: &'a ModelName,
    },
    /// A provider of an organization's own.
    Tenant {
        #[cfg_attr(
            not(test),
            expect(
                dead_code,
                reason = "the searches ask the query lane from the next layer of the stack, hybrid-search-t2"
            )
        )]
        org_id: &'a str,
        provider: Provider,
        endpoint: &'a TenantEndpoint,
        key: Option<&'a EmbedKey>,
        model: &'a ModelName,
        timeout: Duration,
    },
}

impl<'a> Target<'a> {
    /// The query lane of `route`, `org_id`'s; `None` for none.
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "the searches ask the query lane from the next layer of the stack, hybrid-search-t2"
        )
    )]
    pub(crate) fn query(
        route: &'a Route,
        service: &'a EmbedService,
        org_id: &'a str,
    ) -> Option<Self> {
        Self::lane(
            route,
            service,
            service.query.as_ref(),
            service.query_timeout,
            org_id,
        )
    }

    /// The index lane of `route`, `org_id`'s; `None` for none.
    pub(crate) fn index(
        route: &'a Route,
        service: &'a EmbedService,
        org_id: &'a str,
    ) -> Option<Self> {
        Self::lane(
            route,
            service,
            service.index.as_ref(),
            TENANT_TIMEOUT,
            org_id,
        )
    }

    /// `route`'s target: the platform's `lane`, or the organization's own provider,
    /// which is no lane of the platform's.
    fn lane(
        route: &'a Route,
        service: &'a EmbedService,
        lane: Option<&'a PlatformLane>,
        tenant_timeout: Duration,
        org_id: &'a str,
    ) -> Option<Self> {
        match route {
            Route::Platform { model } => Some(Self::Platform {
                lane: lane?,
                key: service.key.as_ref(),
                model: &model.model,
            }),
            Route::Tenant {
                model,
                endpoint,
                key,
            } => Some(Self::Tenant {
                org_id,
                provider: model.provider,
                endpoint,
                key: key.as_ref(),
                model: &model.model,
                timeout: tenant_timeout,
            }),
            Route::Lexical(_) => None,
        }
    }

    /// Whether it is the platform's.
    pub(crate) const fn is_platform(&self) -> bool {
        matches!(self, Self::Platform { .. })
    }

    /// Whose breaker it answers to.
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "the searches ask the query lane from the next layer of the stack, hybrid-search-t2"
        )
    )]
    pub(crate) fn whose(&self) -> Whose {
        match self {
            Self::Platform { .. } => Whose::Platform,
            Self::Tenant { org_id, .. } => Whose::Org((*org_id).to_owned()),
        }
    }

    /// How long one call of it may take.
    pub(crate) const fn timeout(&self) -> Duration {
        match self {
            Self::Platform { lane, .. } => lane.timeout,
            Self::Tenant { timeout, .. } => *timeout,
        }
    }

    fn provider(&self) -> Provider {
        match self {
            Self::Platform { .. } => Provider::Hosted,
            Self::Tenant { provider, .. } => *provider,
        }
    }

    fn url(&self) -> String {
        match self {
            Self::Platform { lane, .. } => format!("{}/v1/embeddings", lane.url),
            Self::Tenant { endpoint, .. } => endpoint.url().as_str().to_owned(),
        }
    }
}

/// The vectors of `inputs` from `target`, by `client`, by `by` and within the target's
/// own time, as the module says.
pub(crate) async fn embed(
    client: &reqwest::Client,
    target: &Target<'_>,
    inputs: &[&str],
    purpose: Purpose,
    by: Instant,
) -> Result<Vec<Embedding>, Failure> {
    let asked_bytes: usize = inputs.iter().map(|input| input.len()).sum();
    if inputs.is_empty() || inputs.len() > MAX_INPUTS || asked_bytes > MAX_ASKED_BYTES {
        return Err(Failure::TooMuchAsked);
    }
    let (provider, model) = match target {
        Target::Platform { model, .. } | Target::Tenant { model, .. } => {
            (target.provider(), *model)
        }
    };
    let body = codec::asked(provider, model.as_str(), inputs, purpose)
        .map_err(|_| Failure::TooMuchAsked)?;
    let by = by.min(Instant::now() + target.timeout());
    let answer = tokio::time::timeout_at(by.into(), send(client, target, body, inputs.len())).await;
    let body = answer.map_err(|_| Failure::Timeout)??;
    codec::answered(provider, &body, inputs.len()).map_err(Failure::Undecoded)
}

/// Sends `body` to `target` and reads the answer of `inputs` vectors under its bound.
async fn send(
    client: &reqwest::Client,
    target: &Target<'_>,
    body: Vec<u8>,
    inputs: usize,
) -> Result<Vec<u8>, Failure> {
    let mut request = client
        .post(target.url())
        .header("content-type", "application/json")
        .body(body);
    let key = match target {
        Target::Platform { key, .. } | Target::Tenant { key, .. } => *key,
    };
    // The key is the one place its text is reached; no request is written to the log,
    // nor its headers. A bearer's is marked sensitive by `reqwest`; Gemini's is not:
    // that takes a type of HTTP, which this layer does not name (`cargo xtask check`,
    // layers), as `ai::anthropic` does not for its key. A key no header can carry fails
    // the call before it is sent, as the network would.
    if let Some(key) = key {
        request = if target.provider() == Provider::Gemini {
            request.header("x-goog-api-key", key.expose())
        } else {
            request.bearer_auth(key.expose())
        };
    }
    let mut response = request.send().await.map_err(|error| sent_failure(&error))?;
    let status = response.status();
    if !status.is_success() {
        return Err(Failure::Status(status.as_u16()));
    }
    let cap = answer_cap(inputs);
    if response
        .content_length()
        .is_some_and(|length| usize::try_from(length).map_or(true, |length| length > cap))
    {
        return Err(Failure::TooLarge);
    }
    let mut read = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|error| sent_failure(&error))?
    {
        if read.len() + chunk.len() > cap {
            return Err(Failure::TooLarge);
        }
        read.extend_from_slice(&chunk);
    }
    Ok(read)
}

/// What a request that failed failed of, said without its error, which may name the
/// address.
fn sent_failure(error: &reqwest::Error) -> Failure {
    if is_refused_address(error) {
        Failure::RefusedAddress
    } else if error.is_timeout() {
        Failure::Timeout
    } else {
        Failure::Network
    }
}
