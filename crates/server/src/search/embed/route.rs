//! Whose lane an organization's text goes to ([`route`]), by its plan's resolved
//! capabilities alone (never a tier's name), its kind, and its administrators' choice:
//!
//! - a space of a person: nowhere, whatever else is so;
//! - a provider of its own (`openai`, `gemini`, `voyage`) with its key: where its plan
//!   lets it bring a key (`can_use_byok_embeddings`), and `custom`, an endpoint of its
//!   own, where its plan lets it keep its text private too
//!   (`can_enforce_private_embeddings`);
//! - the platform's: where its plan lets it (`can_use_hosted_embeddings`), the service
//!   is there, and its administrators did not refuse it (`private_only`, where the plan
//!   lets them);
//! - else nowhere: its search is by its words alone.
//!
//! A provider of its own that cannot be reached as it was given (no key, an endpoint the
//! guard refuses) is no reason to send its text to the platform's instead.

use fvoci_model::Entitlements;
use fvoci_model::search::embedding::{ModelId, ModelName, Provider};
use fvoci_store::embeddings::EmbeddingOrg;
use reqwest::Url;

use crate::app::App;
use crate::config::search::{EmbedKey, EmbedService};
use crate::egress::{Addresses, check_target};
use crate::error::AppError;

/// The most characters of an organization's own endpoint.
pub(crate) use fvoci_model::search::embedding::MAX_ENDPOINT_CHARS;

/// Where an organization's text goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Route {
    /// The platform's service, by its model.
    Platform {
        /// The platform's model, as the organization's vectors keep it.
        model: ModelId,
    },
    /// A provider of the organization's own.
    Tenant {
        /// Its model.
        model: ModelId,
        /// Where it is asked.
        endpoint: TenantEndpoint,
        /// The organization's key, opened; `None` for an endpoint of its own that
        /// asks for none.
        key: Option<EmbedKey>,
    },
    /// Nowhere.
    Lexical(Lexical),
}

impl Route {
    /// The model of the organization's vectors under this route; `None` for none.
    pub(crate) const fn model(&self) -> Option<&ModelId> {
        match self {
            Self::Platform { model } | Self::Tenant { model, .. } => Some(model),
            Self::Lexical(_) => None,
        }
    }
}

/// Why an organization's text goes nowhere.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Lexical {
    /// A space of a person sends nothing out.
    PersonalSpace,
    /// Its plan lets it use no such lane.
    NotEntitled,
    /// Its administrators refused the platform's lane, and chose no provider of their
    /// own.
    PrivateOnly,
    /// The platform's service is not there.
    NoService,
    /// Its provider asks for a key, and it gave none (or the server cannot open it).
    NoKey,
    /// Its own endpoint is no address the guard lets the server reach.
    BadEndpoint,
}

impl Lexical {
    /// The word the settings say it by.
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::PersonalSpace => "personal_space",
            Self::NotEntitled => "not_entitled",
            Self::PrivateOnly => "private_only",
            Self::NoService => "no_service",
            Self::NoKey => "no_key",
            Self::BadEndpoint => "bad_endpoint",
        }
    }
}

/// Where a provider of an organization's own is asked: an HTTPS address the egress
/// guard checked, the host a name with a dot or a public address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TenantEndpoint(Url);

impl TenantEndpoint {
    /// Where `provider` is asked for `model`'s embeddings; `custom` is `endpoint`, an
    /// OpenAI-compatible embeddings endpoint of the organization's own.
    ///
    /// # Errors
    ///
    /// Refuses an endpoint that is not `https`, carries credentials, a query or a
    /// fragment, is longer than [`MAX_ENDPOINT_CHARS`], names a host without a dot (the
    /// name of a service beside the server) or an address that is not public; and
    /// [`Provider::Hosted`], which is no organization's.
    pub(crate) fn of(
        provider: Provider,
        model: &ModelName,
        endpoint: Option<&str>,
    ) -> Result<Self, Lexical> {
        let url = match provider {
            Provider::Hosted => return Err(Lexical::BadEndpoint),
            Provider::OpenAi => fixed("https://api.openai.com/v1/embeddings"),
            Provider::Voyage => fixed("https://api.voyageai.com/v1/embeddings"),
            Provider::Gemini => {
                let mut url = fixed("https://generativelanguage.googleapis.com/v1beta/models");
                url.path_segments_mut()
                    .map_err(|()| Lexical::BadEndpoint)?
                    .push(&format!("{}:batchEmbedContents", model.as_str()));
                url
            }
            Provider::Custom => {
                let raw = endpoint.ok_or(Lexical::BadEndpoint)?;
                if raw.len() > MAX_ENDPOINT_CHARS {
                    return Err(Lexical::BadEndpoint);
                }
                let url = Url::parse(raw).map_err(|_| Lexical::BadEndpoint)?;
                if url.as_str().len() > MAX_ENDPOINT_CHARS {
                    return Err(Lexical::BadEndpoint);
                }
                url
            }
        };
        check(&url)?;
        Ok(Self(url))
    }

    /// The address.
    pub(crate) const fn url(&self) -> &Url {
        &self.0
    }

    /// `url` unchecked: for the tests that reach a receiver on a loopback address
    /// through a resolver of their own.
    #[cfg(test)]
    pub(crate) fn unchecked(url: &str) -> Self {
        Self(Url::parse(url).expect("an address"))
    }
}

/// A provider's own address, which parses.
fn fixed(text: &str) -> Url {
    Url::parse(text).unwrap_or_else(|_| unreachable!("{text} is an address"))
}

/// What the guard checks of an address before it is resolved, and more: `https` alone,
/// no query or fragment, a host that is a public address or a name with a dot.
fn check(url: &Url) -> Result<(), Lexical> {
    check_target(url, Addresses::PublicOnly).map_err(|_| Lexical::BadEndpoint)?;
    let host = url.host_str().unwrap_or_default();
    let named = crate::egress::literal_address(url).is_none();
    if url.scheme() != "https"
        || url.query().is_some()
        || url.fragment().is_some()
        || (named && !host.trim_end_matches('.').contains('.'))
    {
        return Err(Lexical::BadEndpoint);
    }
    Ok(())
}

/// The model of `provider` an organization chose, or the provider's own default.
pub(crate) fn model_of(
    provider: Provider,
    chosen: Option<&ModelName>,
    service: &EmbedService,
) -> ModelName {
    if provider == Provider::Hosted {
        return service.model.clone();
    }
    if let Some(chosen) = chosen {
        return chosen.clone();
    }
    let default = match provider {
        Provider::Hosted => unreachable!("handled above"),
        Provider::OpenAi => "text-embedding-3-large",
        Provider::Gemini => "gemini-embedding-001",
        Provider::Voyage => "voyage-3.5",
        Provider::Custom => crate::config::search::DEFAULT_EMBED_MODEL,
    };
    default
        .parse()
        .unwrap_or_else(|_| unreachable!("{default} is a model's name"))
}

/// Where the text of `org`, of these `entitlements`, goes, with its key `opened` (the
/// server opened what it sealed; `None` for none), as the module says.
pub(crate) fn route(
    entitlements: &Entitlements,
    org: &EmbeddingOrg,
    service: &EmbedService,
    opened: Option<EmbedKey>,
) -> Route {
    let settings = &org.settings;
    if !org.shared {
        return Route::Lexical(Lexical::PersonalSpace);
    }
    let provider = settings.provider;
    let model = ModelId {
        provider,
        model: model_of(provider, settings.model.as_ref(), service),
    };
    if provider == Provider::Hosted {
        if settings.private_only && entitlements.can_enforce_private_embeddings {
            return Route::Lexical(Lexical::PrivateOnly);
        }
        if !entitlements.can_use_hosted_embeddings {
            return Route::Lexical(Lexical::NotEntitled);
        }
        if !service.serves() {
            return Route::Lexical(Lexical::NoService);
        }
        return Route::Platform { model };
    }
    let entitled = entitlements.can_use_byok_embeddings
        && (provider != Provider::Custom || entitlements.can_enforce_private_embeddings);
    if !entitled {
        return Route::Lexical(Lexical::NotEntitled);
    }
    if opened.is_none() && provider.takes_a_key() {
        return Route::Lexical(Lexical::NoKey);
    }
    match TenantEndpoint::of(provider, &model.model, settings.endpoint.as_deref()) {
        Ok(endpoint) => Route::Tenant {
            model,
            endpoint,
            key: opened,
        },
        Err(why) => Route::Lexical(why),
    }
}

/// The context an organization's key of its embeddings is sealed in: its own, apart
/// from the assistant's key.
pub(crate) fn key_context(org_id: &str) -> Vec<u8> {
    let mut context = b"org embeddings api key".to_vec();
    let length = u64::try_from(org_id.len()).unwrap_or(u64::MAX);
    context.extend_from_slice(&length.to_be_bytes());
    context.extend_from_slice(org_id.as_bytes());
    context
}

impl App {
    /// Where the text of `org`, this handle's organization, goes now, as [`route`] says
    /// with its plan's resolved capabilities and its key as the server opens it. A key
    /// stored that the server cannot open is said in the log, and sends nothing: not
    /// even to an endpoint of the organization's own that may take none.
    ///
    /// # Errors
    ///
    /// Returns the store's error if the plan cannot be read.
    pub(crate) async fn embedding_route(&self, org: &EmbeddingOrg) -> Result<Route, AppError> {
        let entitlements = self.entitlements().await?;
        let opened = match (&org.settings.sealed_api_key, &self.config().secret_key) {
            // The platform's service takes the operator's key, not the one kept from before.
            _ if org.settings.provider == Provider::Hosted => None,
            (None, _) => None,
            (Some(_), None) => {
                tracing::warn!(org_id = %org.org_id, "the server has no secret_key to open an organization's key of its embeddings");
                return Ok(Route::Lexical(Lexical::NoKey));
            }
            (Some(sealed), Some(secret)) => {
                let opened = secret
                    .open(sealed, &key_context(&org.org_id))
                    .ok()
                    .and_then(|plain| EmbedKey::new(&plain));
                if opened.is_none() {
                    tracing::warn!(org_id = %org.org_id, "an organization's key of its embeddings could not be opened");
                    return Ok(Route::Lexical(Lexical::NoKey));
                }
                opened
            }
        };
        let service = self.search().embedder().service();
        Ok(route(&entitlements, org, service, opened))
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use fvoci_store::embeddings::OrgEmbeddings;

    use super::*;
    use crate::config::search::PlatformLane;

    const FREE: Entitlements = Entitlements {
        can_use_byok_embeddings: false,
        can_use_hosted_embeddings: false,
        can_enforce_private_embeddings: false,
        ..Entitlements::UNLIMITED
    };
    const EDU: Entitlements = Entitlements {
        can_use_byok_embeddings: true,
        ..FREE
    };
    const PAID: Entitlements = Entitlements {
        can_use_hosted_embeddings: true,
        ..EDU
    };
    const ENTERPRISE: Entitlements = Entitlements {
        can_enforce_private_embeddings: true,
        ..PAID
    };

    /// The platform's service, at `url` for both lanes; none without one.
    fn service(url: Option<&str>) -> EmbedService {
        let lane = url.map(|url| PlatformLane {
            url: url.to_owned(),
            timeout: Duration::from_secs(1),
        });
        EmbedService {
            query: lane.clone(),
            index: lane,
            query_timeout: Duration::from_secs(1),
            key: None,
            model: crate::config::search::DEFAULT_EMBED_MODEL
                .parse()
                .expect("a model"),
        }
    }

    fn settings(provider: Provider, endpoint: Option<&str>) -> EmbeddingOrg {
        EmbeddingOrg {
            org_id: "org".to_owned(),
            shared: true,
            settings: OrgEmbeddings {
                provider,
                endpoint: endpoint.map(str::to_owned),
                ..OrgEmbeddings::default()
            },
        }
    }

    fn key() -> Option<EmbedKey> {
        EmbedKey::new("sk-test-0000")
    }

    #[test]
    fn each_plan_goes_where_its_capabilities_alone_let_it() {
        let (free, edu, paid, enterprise) = (FREE, EDU, PAID, ENTERPRISE);
        let hosted = settings(Provider::Hosted, None);
        let openai = settings(Provider::OpenAi, None);
        let on = service(Some("https://embed.example.com"));
        assert_eq!(
            route(&free, &hosted, &on, None),
            Route::Lexical(Lexical::NotEntitled)
        );
        assert_eq!(
            route(&free, &openai, &on, key()),
            Route::Lexical(Lexical::NotEntitled)
        );
        assert_eq!(
            route(&edu, &hosted, &on, None),
            Route::Lexical(Lexical::NotEntitled),
            "EDU is never hosted"
        );
        assert!(
            matches!(route(&edu, &openai, &on, key()), Route::Tenant { .. }),
            "EDU brings its key"
        );
        assert!(matches!(
            route(&paid, &hosted, &on, None),
            Route::Platform { .. }
        ));
        assert!(
            matches!(route(&paid, &openai, &on, key()), Route::Tenant { .. }),
            "a key of its own wins"
        );
        assert_eq!(
            route(&paid, &openai, &on, None),
            Route::Lexical(Lexical::NoKey),
            "and without it, not the platform's"
        );
        assert_eq!(
            route(&paid, &hosted, &service(None), None),
            Route::Lexical(Lexical::NoService)
        );
        let custom = settings(
            Provider::Custom,
            Some("https://embed.example.com/v1/embeddings"),
        );
        assert_eq!(
            route(&paid, &custom, &on, key()),
            Route::Lexical(Lexical::NotEntitled),
            "an endpoint of its own is ENTERPRISE's"
        );
        assert!(matches!(
            route(&enterprise, &custom, &on, None),
            Route::Tenant { key: None, .. }
        ));
        let mut private = settings(Provider::Hosted, None);
        private.settings.private_only = true;
        assert_eq!(
            route(&enterprise, &private, &on, None),
            Route::Lexical(Lexical::PrivateOnly)
        );
        assert!(
            matches!(route(&paid, &private, &on, None), Route::Platform { .. }),
            "the flag is ENTERPRISE's to set"
        );
        for entitlements in [free, edu, paid, enterprise, Entitlements::UNLIMITED] {
            for chosen in [&hosted, &openai, &custom] {
                let personal = EmbeddingOrg {
                    shared: false,
                    ..chosen.clone()
                };
                assert_eq!(
                    route(&entitlements, &personal, &on, key()),
                    Route::Lexical(Lexical::PersonalSpace),
                    "a space of a person sends nothing out"
                );
            }
        }
    }

    #[test]
    fn an_endpoint_of_its_own_is_https_to_a_public_name_or_address() {
        let model: ModelName = "m".parse().expect("a model");
        let custom = |url: &str| TenantEndpoint::of(Provider::Custom, &model, Some(url));
        assert!(custom("https://embed.example.com/v1/embeddings").is_ok());
        assert!(custom("https://8.8.8.8/v1/embeddings").is_ok());
        for refused in [
            "https://169.254.169.254/latest/meta-data",
            "https://127.0.0.1/v1/embeddings",
            "https://0x7f000001/v1/embeddings",
            "https://[::1]/v1/embeddings",
            "https://10.0.0.8/v1/embeddings",
            "https://172.16.0.1/v1/embeddings",
            "https://192.168.1.1/v1/embeddings",
            "https://100.64.0.1/v1/embeddings",
            "https://[fe80::1]/v1/embeddings",
            "https://[fd00::1]/v1/embeddings",
            "https://[::ffff:127.0.0.1]/v1/embeddings",
            "https://[::ffff:a9fe:a9fe]/v1/embeddings",
            "https://postgres/v1/embeddings",
            "https://embed-index:8080/v1/embeddings",
            "https://localhost/v1/embeddings",
            "http://embed.example.com/v1/embeddings",
            "https://user:pass@embed.example.com/v1/embeddings",
            "https://embed.example.com/v1/embeddings?next=http://10.0.0.1",
            "file:///etc/passwd",
        ] {
            assert_eq!(custom(refused), Err(Lexical::BadEndpoint), "{refused}");
        }
        assert_eq!(
            custom(&format!(
                "https://embed.example.com/{}",
                "a".repeat(MAX_ENDPOINT_CHARS)
            )),
            Err(Lexical::BadEndpoint)
        );
        // Unicode path shorter than 512 bytes raw, but > 512 bytes once percent-encoded.
        let unicode_expanded = format!("https://embed.example.com/{}", "가".repeat(60));
        assert!(unicode_expanded.len() <= MAX_ENDPOINT_CHARS);
        assert_eq!(custom(&unicode_expanded), Err(Lexical::BadEndpoint));
        let svc = service(Some("https://embed.example.com"));
        let stored_other: ModelName = "old-hosted-model".parse().expect("a model");
        assert_eq!(
            model_of(Provider::Hosted, Some(&stored_other), &svc),
            svc.model,
            "Hosted always uses the platform service model"
        );
        assert_eq!(
            TenantEndpoint::of(Provider::Custom, &model, None),
            Err(Lexical::BadEndpoint)
        );
        assert_eq!(
            TenantEndpoint::of(Provider::Hosted, &model, None),
            Err(Lexical::BadEndpoint)
        );
        let gemini = TenantEndpoint::of(
            Provider::Gemini,
            &"gemini-embedding-001".parse().expect("a model"),
            Some("https://10.0.0.1"),
        )
        .expect("the provider's own address, whatever was given");
        assert_eq!(
            gemini.url().as_str(),
            "https://generativelanguage.googleapis.com/v1beta/models/gemini-embedding-001:batchEmbedContents"
        );
    }
}
