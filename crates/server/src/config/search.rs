//! How a search of the database is held: how often one user may search, and how long a
//! search may take, neither a key of the configuration file or of the environment (the
//! search is the database's, and only the tests change them); and where the platform's
//! own embedding service is (`embed_*`), for the organizations whose plan lets them use
//! it.
//!
//! The service has two lanes, each an operator's upstream that the server trusts as it
//! trusts its own configuration: the query lane embeds what is typed while a search
//! waits (`embed_query_url`), the index lane what the embedding job reads
//! (`embed_index_url`); `embed_url` serves for either that is not set. Each is checked
//! when the server starts: `https://host[:port]`, or plain `http` to a loopback address.
//! The key (`embed_api_key`) goes as a bearer token to both, and never appears in
//! diagnostics.

use std::fmt;
use std::time::Duration;

use anyhow::{anyhow, bail};
use fvoci_model::search::embedding::ModelName;
use serde::Deserialize;

use super::outbound;

pub(super) const ENV_KEYS: [(&str, super::EnvKind); 5] = [
    ("embed_url", super::EnvKind::Text),
    ("embed_query_url", super::EnvKind::Text),
    ("embed_index_url", super::EnvKind::Text),
    ("embed_api_key", super::EnvKind::Text),
    ("embed_model", super::EnvKind::Text),
];

/// The keys whose values are secrets.
pub(super) const SECRET_KEYS: [&str; 1] = ["embed_api_key"];

/// The model the platform's service serves unless `embed_model` says otherwise.
pub const DEFAULT_EMBED_MODEL: &str = "BAAI/bge-m3";

/// How long a search may take ([`SearchSettings::timeout`]).
const SEARCH_TIMEOUT: Duration = Duration::from_secs(3);

/// How many searches a user may make in a second
/// ([`SearchSettings::search_requests_per_second`]).
const SEARCHES_PER_SECOND: u32 = 5;

/// The most containers a search names in its statement
/// ([`SearchSettings::most_listed_containers`]): one bound value each, well within what
/// the database binds.
pub(crate) const MOST_LISTED_CONTAINERS: usize = 10_000;

/// How long the query lane may take to embed what was typed: past it the search goes on
/// by its words alone.
const QUERY_TIMEOUT: Duration = Duration::from_millis(1_000);

/// How long the index lane may take to embed a batch of chunks.
const INDEX_TIMEOUT: Duration = Duration::from_secs(60);

/// The most characters of a key: what a header carries.
const MAX_KEY_CHARS: usize = 512;

/// How searches are held, flattened into the configuration with no key of its own but
/// those of the platform's embedding service.
#[derive(Clone, Deserialize)]
#[cfg_attr(test, derive(serde::Serialize))]
#[serde(default)]
pub struct SearchSettings {
    /// How many searches a user, or an address searching a site, may make in a second,
    /// and twice as many at once after a pause; 0 for no limit. Five. Not a key: the
    /// tests set it.
    #[serde(skip)]
    pub search_requests_per_second: u32,
    /// How long a search may take, all its statements together: three seconds. Not a
    /// key: the tests shorten it.
    #[serde(skip)]
    pub timeout: Duration,
    /// The most containers a search names in its statement: a user who reads more is
    /// searched for in the whole workspace, and every hit is then checked against what
    /// they read. 10,000. Not a key: the tests lower it, to reach that path.
    #[serde(skip)]
    pub most_listed_containers: usize,
    /// The platform's embedding service for both lanes, where a lane of its own is not
    /// set; empty for none.
    pub embed_url: String,
    /// The query lane; empty for `embed_url`.
    pub embed_query_url: String,
    /// The index lane; empty for `embed_url`.
    pub embed_index_url: String,
    /// The bearer token of the platform's service; empty for none. Omitted from debug
    /// output.
    pub embed_api_key: String,
    /// The model the platform's service serves.
    pub embed_model: String,
    /// How long the query lane may take. Not a key: the tests shorten it.
    #[serde(skip)]
    pub embed_query_timeout: Duration,
    /// How long the index lane may take a batch. Not a key: the tests shorten it.
    #[serde(skip)]
    pub embed_index_timeout: Duration,
}

impl Default for SearchSettings {
    fn default() -> Self {
        Self {
            search_requests_per_second: SEARCHES_PER_SECOND,
            timeout: SEARCH_TIMEOUT,
            most_listed_containers: MOST_LISTED_CONTAINERS,
            embed_url: String::new(),
            embed_query_url: String::new(),
            embed_index_url: String::new(),
            embed_api_key: String::new(),
            embed_model: DEFAULT_EMBED_MODEL.to_owned(),
            embed_query_timeout: QUERY_TIMEOUT,
            embed_index_timeout: INDEX_TIMEOUT,
        }
    }
}

impl fmt::Debug for SearchSettings {
    /// Says whether there is a key of the embedding service, never the key.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SearchSettings")
            .field(
                "search_requests_per_second",
                &self.search_requests_per_second,
            )
            .field("timeout", &self.timeout)
            .field("most_listed_containers", &self.most_listed_containers)
            .field("embed_url", &outbound::shown_address(&self.embed_url))
            .field(
                "embed_query_url",
                &outbound::shown_address(&self.embed_query_url),
            )
            .field(
                "embed_index_url",
                &outbound::shown_address(&self.embed_index_url),
            )
            .field("has_embed_api_key", &!self.embed_api_key.is_empty())
            .field("embed_model", &self.embed_model)
            .finish_non_exhaustive()
    }
}

/// A bearer token of an embedding service: the platform's, or an organization's as the
/// server opened it. Its text is reached through [`EmbedKey::expose`] alone, where a
/// request is made.
#[derive(Clone, PartialEq, Eq)]
pub struct EmbedKey(String);

impl EmbedKey {
    /// The key, if it is one a header carries: printable ASCII without spaces, 1 to 512
    /// characters.
    #[must_use]
    pub fn new(text: &str) -> Option<Self> {
        let fits = (1..=MAX_KEY_CHARS).contains(&text.len())
            && text.bytes().all(|byte| byte.is_ascii_graphic());
        fits.then(|| Self(text.to_owned()))
    }

    /// The key's text, for the header of a request.
    #[must_use]
    pub fn expose(&self) -> &str {
        &self.0
    }

    /// What is shown of the key: its last four characters behind an ellipsis, or the
    /// ellipsis alone for a key too short to show any of it safely.
    #[must_use]
    pub fn hint(&self) -> String {
        const HINT_CHARS: usize = 4;
        let count = self.0.chars().count();
        if count < 4 * HINT_CHARS {
            return "…".to_owned();
        }
        format!(
            "…{}",
            self.0.chars().skip(count - HINT_CHARS).collect::<String>()
        )
    }
}

impl fmt::Debug for EmbedKey {
    /// Never the key.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("EmbedKey(..)")
    }
}

/// A lane of the platform's service, checked: `scheme://host[:port]` without a trailing
/// slash.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlatformLane {
    /// Where it is.
    pub url: String,
    /// How long a request of it may take.
    pub timeout: Duration,
}

/// The platform's embedding service as the check found it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmbedService {
    /// The query lane; `None` without one: searches go by their words alone.
    pub query: Option<PlatformLane>,
    /// The index lane; `None` without one: nothing is embedded by the platform.
    pub index: Option<PlatformLane>,
    /// Hard per-call timeout on the query lane for both platform and organization-chosen
    /// providers.
    pub query_timeout: Duration,
    /// The bearer token of both; `None` for none.
    pub key: Option<EmbedKey>,
    /// The model it serves.
    pub model: ModelName,
}

impl EmbedService {
    /// Whether both lanes are there: an organization is given the platform's model only
    /// if its text can be embedded and its searches too.
    #[must_use]
    pub const fn serves(&self) -> bool {
        self.query.is_some() && self.index.is_some()
    }
}

impl SearchSettings {
    /// The platform's embedding service, checked.
    ///
    /// # Errors
    ///
    /// Returns an error naming the key, never the token's value, if an address is not
    /// `https://host[:port]` (or plain `http` to a loopback address), if the token is
    /// no text a header carries, or if the model is no model's name.
    pub fn embed_service(&self) -> anyhow::Result<EmbedService> {
        let lane =
            |key: &str, own: &str, timeout: Duration| -> anyhow::Result<Option<PlatformLane>> {
                let (key, raw) = match own.trim() {
                    "" => ("embed_url", self.embed_url.trim()),
                    own => (key, own),
                };
                if raw.is_empty() {
                    return Ok(None);
                }
                let (url, _) = outbound::checked_address(key, raw)?;
                Ok(Some(PlatformLane { url, timeout }))
            };
        let key = match self.embed_api_key.trim() {
            "" => None,
            // Said without the key, as of every secret.
            key => Some(EmbedKey::new(key).ok_or_else(|| {
                anyhow!("embed_api_key has a character it cannot have, or is too long")
            })?),
        };
        let Ok(model) = self.embed_model.trim().parse::<ModelName>() else {
            bail!(
                "embed_model must be a model's name: 1 to 128 ASCII letters, digits and \
                 '.', '-', '_', ':', '/', '@'"
            );
        };
        Ok(EmbedService {
            query: lane(
                "embed_query_url",
                &self.embed_query_url,
                self.embed_query_timeout,
            )?,
            index: lane(
                "embed_index_url",
                &self.embed_index_url,
                self.embed_index_timeout,
            )?,
            query_timeout: self.embed_query_timeout,
            key,
            model,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(url: &str, query: &str, index: &str) -> SearchSettings {
        SearchSettings {
            embed_url: url.to_owned(),
            embed_query_url: query.to_owned(),
            embed_index_url: index.to_owned(),
            ..SearchSettings::default()
        }
    }

    #[test]
    fn each_lane_is_its_own_url_or_the_shared_one_and_none_without_either() {
        let none = SearchSettings::default().embed_service().expect("checked");
        assert!(!none.serves() && none.query.is_none() && none.index.is_none());
        let shared = settings("https://embed.example.com/", "", "")
            .embed_service()
            .expect("checked");
        assert_eq!(
            shared.query.map(|lane| lane.url).as_deref(),
            Some("https://embed.example.com")
        );
        assert_eq!(
            shared.index.map(|lane| lane.url).as_deref(),
            Some("https://embed.example.com")
        );
        let own = settings(
            "https://embed.example.com",
            "",
            "https://embed.example.com:8443",
        )
        .embed_service()
        .expect("checked");
        assert_eq!(
            own.index.as_ref().map(|lane| lane.url.as_str()),
            Some("https://embed.example.com:8443")
        );
        assert_eq!(own.index.map(|lane| lane.timeout), Some(INDEX_TIMEOUT));
        assert_eq!(own.query.map(|lane| lane.timeout), Some(QUERY_TIMEOUT));
        assert_eq!(own.model.as_str(), DEFAULT_EMBED_MODEL);
    }

    #[test]
    fn a_lane_that_is_not_https_or_has_a_path_or_credentials_is_refused_by_its_key() {
        for (url, query, index, key) in [
            ("http://embed.example.com", "", "", "embed_url"),
            ("", "https://embed.example.com/v1", "", "embed_query_url"),
            (
                "",
                "",
                "https://user:pass@embed.example.com",
                "embed_index_url",
            ),
            ("", "ftp://embed.example.com", "", "embed_query_url"),
        ] {
            let refused = settings(url, query, index)
                .embed_service()
                .expect_err("refused");
            assert!(refused.to_string().starts_with(key), "{refused}");
        }
        assert!(
            settings("http://127.0.0.1:9000", "", "")
                .embed_service()
                .is_ok(),
            "a loopback"
        );
    }

    #[test]
    fn the_key_never_shows_and_a_key_no_header_carries_is_refused_without_it() {
        let secret = "sk-embed-0123456789";
        let with = SearchSettings {
            embed_api_key: secret.to_owned(),
            ..SearchSettings::default()
        };
        let service = with.embed_service().expect("checked");
        let shown = format!("{with:?} {service:?}");
        assert!(
            !shown.contains(secret) && !shown.contains("0123"),
            "{shown}"
        );
        assert_eq!(
            service.key.as_ref().map(EmbedKey::hint).as_deref(),
            Some("…6789")
        );
        assert_eq!(
            EmbedKey::new("abcd").expect("short key").hint(),
            "…",
            "a short key must not disclose itself in the hint"
        );
        assert_eq!(
            EmbedKey::new("123456789012345").expect("15 chars").hint(),
            "…",
            "keys shorter than 16 chars show only an ellipsis"
        );
        assert_eq!(
            EmbedKey::new("1234567890123456").expect("16 chars").hint(),
            "…3456"
        );
        let spaced = SearchSettings {
            embed_api_key: "sk embed".to_owned(),
            ..SearchSettings::default()
        };
        let refused = spaced.embed_service().expect_err("refused").to_string();
        assert!(
            refused.contains("embed_api_key") && !refused.contains("sk embed"),
            "{refused}"
        );
        let model = SearchSettings {
            embed_model: "bad model".to_owned(),
            ..SearchSettings::default()
        };
        assert!(model.embed_service().is_err());
    }
}
