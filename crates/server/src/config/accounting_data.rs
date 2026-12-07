//! The accounting data service the server's operator runs beside the server
//! (`accounting_data_url`, `accounting_data_token`): where it is, read once at start and
//! never from a request, and the bearer token the server sends it. Unset, the module's
//! routes say the service is not configured. The token never appears in diagnostics.

use std::fmt;

use anyhow::{anyhow, bail};
use serde::Deserialize;

use super::outbound;

pub(super) const ENV_KEYS: [(&str, super::EnvKind); 2] = [
    ("accounting_data_url", super::EnvKind::Text),
    ("accounting_data_token", super::EnvKind::Text),
];

pub(super) const SECRET_KEYS: [&str; 1] = ["accounting_data_token"];

/// The fewest characters of a token, as the service itself asks: a guessable one is
/// refused at start.
const TOKEN_MIN_CHARS: usize = 32;
/// The most characters of a token.
const TOKEN_MAX_CHARS: usize = 4096;

/// The keys `accounting_data_*`, flattened into the main `Configuration`.
#[derive(Clone, Default, Deserialize)]
#[cfg_attr(test, derive(serde::Serialize))]
#[serde(default)]
pub struct AccountingDataSettings {
    /// The service's origin, `http://host[:port]` or `https://host[:port]`; empty for none.
    pub accounting_data_url: String,
    /// The bearer token the server sends the service (32-4096 printable ASCII
    /// characters); required with the origin.
    pub accounting_data_token: String,
}

impl fmt::Debug for AccountingDataSettings {
    /// Never prints the token or credentials in the origin.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AccountingDataSettings")
            .field(
                "accounting_data_url",
                &outbound::shown_address(&self.accounting_data_url),
            )
            .field(
                "has_accounting_data_token",
                &!self.accounting_data_token.is_empty(),
            )
            .finish()
    }
}

/// The bearer token of the accounting data service, shown only to the request that
/// carries it.
#[derive(Clone, PartialEq, Eq)]
pub struct AccountingDataToken(String);

impl AccountingDataToken {
    /// The token's text, for the `Authorization` header of a request to the service.
    #[must_use]
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for AccountingDataToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("AccountingDataToken(..)")
    }
}

/// The checked service: its origin without a trailing slash, and its token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountingDataService {
    /// `http://host[:port]` or `https://host[:port]`.
    pub origin: String,
    /// The bearer token.
    pub token: AccountingDataToken,
}

impl AccountingDataSettings {
    /// The service, if the operator configured one.
    ///
    /// # Errors
    ///
    /// Returns an error naming the key at fault (never the token) for an origin that is
    /// not `http(s)://host[:port]` with no path, query or credentials, for a token with
    /// no origin or an origin with no token, and for a token that is not 32-4096
    /// printable ASCII characters without spaces.
    pub fn service(&self) -> anyhow::Result<Option<AccountingDataService>> {
        let origin = self.accounting_data_url.trim();
        let token = self.accounting_data_token.trim();
        if origin.is_empty() {
            if !token.is_empty() {
                bail!("accounting_data_token is set without accounting_data_url");
            }
            return Ok(None);
        }
        let origin = checked_origin(origin)?;
        if token.is_empty() {
            bail!("accounting_data_url is set without accounting_data_token");
        }
        let fits = (TOKEN_MIN_CHARS..=TOKEN_MAX_CHARS).contains(&token.len())
            && token.bytes().all(|b| b.is_ascii_graphic());
        if !fits {
            bail!(
                "accounting_data_token must be {TOKEN_MIN_CHARS}-{TOKEN_MAX_CHARS} printable \
                 ASCII characters without spaces"
            );
        }
        Ok(Some(AccountingDataService {
            origin,
            token: AccountingDataToken(token.to_owned()),
        }))
    }
}

/// `raw` as the service's origin: `https`, or plain `http` to any host, since the
/// service is the operator's own, reached on a network the operator chose (a loopback
/// address, a private network of containers).
fn checked_origin(raw: &str) -> anyhow::Result<String> {
    let refused = || {
        anyhow!(
            "accounting_data_url must be http(s)://host[:port], without a path, a query or \
             credentials"
        )
    };
    let url = reqwest::Url::parse(raw).map_err(|_| refused())?;
    let fits = matches!(url.scheme(), "http" | "https")
        && url.host_str().is_some()
        && url.path() == "/"
        && url.query().is_none()
        && url.fragment().is_none()
        && url.username().is_empty()
        && url.password().is_none();
    if !fits {
        return Err(refused());
    }
    Ok(url.as_str().trim_end_matches('/').to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOKEN: &str = "synthetic-bridge-token-0123456789abcdef";

    fn settings(url: &str, token: &str) -> AccountingDataSettings {
        AccountingDataSettings {
            accounting_data_url: url.to_owned(),
            accounting_data_token: token.to_owned(),
        }
    }

    #[test]
    fn unset_is_no_service_and_the_token_is_never_shown() {
        assert_eq!(AccountingDataSettings::default().service().ok(), Some(None));
        let set = settings("http://127.0.0.1:18910/", TOKEN);
        let service = set.service().expect("valid").expect("configured");
        assert_eq!(service.origin, "http://127.0.0.1:18910");
        let shown = format!("{set:?} {service:?}");
        assert!(!shown.contains(TOKEN), "{shown}");
    }

    #[test]
    fn an_origin_and_a_token_go_together_and_are_checked() {
        for (url, token) in [
            ("", TOKEN),
            ("http://127.0.0.1:18910", ""),
            ("http://127.0.0.1:18910", "short"),
            (
                "http://127.0.0.1:18910",
                "has a space in it ......................",
            ),
            ("ftp://bridge.internal", TOKEN),
            ("http://bridge.internal/v1", TOKEN),
            ("http://bridge.internal?x=1", TOKEN),
            ("http://user:pw@bridge.internal", TOKEN),
        ] {
            let error = settings(url, token).service().expect_err(url);
            assert!(!error.to_string().contains(TOKEN), "{error}");
        }
        let private = settings("http://accounting-data:18910", TOKEN).service();
        assert!(
            matches!(private, Ok(Some(_))),
            "a private network host is the operator's"
        );
    }
}
