//! The accounting data service the server's operator runs beside the server
//! (`accounting_data_url`, `accounting_data_token`): where it is, read once at start and
//! never from a request, and the bearer token the server sends it. Unset, the module's
//! routes say the service is not configured. The token never appears in diagnostics.

use std::fmt;
use std::net::{IpAddr, SocketAddr};
#[cfg(test)]
use std::sync::Arc;

use anyhow::{anyhow, bail};
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use serde::Deserialize;

use super::outbound;
use crate::egress::{RefusedAddress, literal_address};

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

/// Whether `address` is never a valid accounting bridge target: unspecified (`0.0.0.0/8`,
/// `::`), link-local / cloud IMDS (`169.254.0.0/16`, `fe80::/10`), multicast, broadcast,
/// or IPv4-compatible IPv6 (`::a.b.c.d`). IPv4-mapped IPv6 addresses (`::ffff:a.b.c.d`)
/// are canonicalized first so they cannot bypass IPv4 checks.
#[must_use]
pub(crate) fn is_forbidden_bridge_ip(address: IpAddr) -> bool {
    match address.to_canonical() {
        IpAddr::V4(v4) => {
            v4.is_unspecified()
                || v4.octets()[0] == 0
                || v4.is_link_local()
                || v4.is_multicast()
                || v4.is_broadcast()
        }
        IpAddr::V6(v6) => {
            let seg = v6.segments();
            v6.is_unspecified()
                || v6.is_multicast()
                || (seg[0] & 0xffc0) == 0xfe80
                || (!v6.is_loopback() && seg[..6] == [0; 6])
        }
    }
}

/// Which scheme the operator's accounting bridge origin uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BridgeScheme {
    /// `https://`: any non-forbidden IP address is allowed on resolution.
    Https,
    /// `http://`: strictly loopback IP addresses (`127.0.0.0/8`, `::1`) are allowed.
    HttpLoopback,
}

impl BridgeScheme {
    /// Infers the scheme policy from a validated origin string.
    #[must_use]
    pub(crate) fn of_origin(origin: &str) -> Self {
        if origin.starts_with("http://") {
            Self::HttpLoopback
        } else {
            Self::Https
        }
    }
}

/// Whether `address` may be connected to by the accounting bridge: never a forbidden
/// address, and for plaintext `http://` strictly loopback (`127.0.0.0/8` or `::1`).
#[must_use]
pub(crate) fn is_allowed_bridge_ip(address: IpAddr, scheme: BridgeScheme) -> bool {
    if is_forbidden_bridge_ip(address) {
        return false;
    }
    match scheme {
        BridgeScheme::Https => true,
        BridgeScheme::HttpLoopback => address.to_canonical().is_loopback(),
    }
}

#[cfg(test)]
type ResolverAnswers = Arc<dyn Fn(&str) -> Vec<IpAddr> + Send + Sync>;

/// Where [`BridgeResolver`] asks what a host resolves to.
#[derive(Clone)]
enum BridgeLookup {
    System,
    #[cfg(test)]
    Given(ResolverAnswers),
}

/// DNS resolver for the accounting bridge that validates every resolved IP on every
/// connection, blocking DNS rebinding to link-local/IMDS/unspecified/multicast/broadcast
/// (and blocking non-loopback IPs when configured with plaintext `http://`).
#[derive(Clone)]
pub(crate) struct BridgeResolver {
    scheme: BridgeScheme,
    lookup: BridgeLookup,
}

impl BridgeResolver {
    /// Creates a resolver backed by the system resolver enforcing `scheme`.
    #[must_use]
    pub(crate) const fn new(scheme: BridgeScheme) -> Self {
        Self {
            scheme,
            lookup: BridgeLookup::System,
        }
    }

    async fn checked(
        &self,
        host: &str,
    ) -> Result<Vec<SocketAddr>, Box<dyn std::error::Error + Send + Sync>> {
        let found: Vec<SocketAddr> = match &self.lookup {
            BridgeLookup::System => tokio::net::lookup_host((host, 0)).await?.collect(),
            #[cfg(test)]
            BridgeLookup::Given(answer) => answer(host)
                .into_iter()
                .map(|ip| SocketAddr::new(ip, 0))
                .collect(),
        };
        if found.is_empty()
            || !found
                .iter()
                .all(|addr| is_allowed_bridge_ip(addr.ip(), self.scheme))
        {
            return Err(Box::new(RefusedAddress));
        }
        Ok(found)
    }
}

impl Resolve for BridgeResolver {
    fn resolve(&self, name: Name) -> Resolving {
        let resolver = self.clone();
        let host = name.as_str().to_owned();
        Box::pin(async move {
            let found: Addrs = Box::new(resolver.checked(&host).await?.into_iter());
            Ok(found)
        })
    }
}

/// `raw` as the service's origin: `https://host[:port]` for any non-forbidden host, or
/// plaintext `http://` only for explicit loopback (`127.0.0.1`, `[::1]`, `localhost`).
/// Rejects link-local/IMDS, unspecified, multicast, and broadcast literal IP addresses.
fn checked_origin(raw: &str) -> anyhow::Result<String> {
    let refused = || {
        anyhow!(
            "accounting_data_url must be https://host[:port] (or http:// to loopback \
             127.0.0.1/[::1]/localhost), without a path, a query, credentials, or a \
             link-local/unspecified/multicast/broadcast address"
        )
    };
    let url = reqwest::Url::parse(raw).map_err(|_| refused())?;
    let Some(host) = url.host_str() else {
        return Err(refused());
    };
    let scheme = match url.scheme() {
        "https" => BridgeScheme::Https,
        "http" => BridgeScheme::HttpLoopback,
        _ => return Err(refused()),
    };
    let clean_shape = url.path() == "/"
        && url.query().is_none()
        && url.fragment().is_none()
        && url.username().is_empty()
        && url.password().is_none();
    if !clean_shape {
        return Err(refused());
    }
    if let Some(ip) = literal_address(&url) {
        if !is_allowed_bridge_ip(ip, scheme) {
            return Err(refused());
        }
    } else if scheme == BridgeScheme::HttpLoopback && !host.eq_ignore_ascii_case("localhost") {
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
            ("https://bridge.internal/v1", TOKEN),
            ("https://bridge.internal?x=1", TOKEN),
            ("https://user:pw@bridge.internal", TOKEN),
            ("http://example.com", TOKEN),
            ("http://accounting-data:18910", TOKEN),
            ("http://10.0.0.5:18910", TOKEN),
            ("http://169.254.169.254", TOKEN),
            ("https://169.254.169.254", TOKEN),
            ("http://[::]", TOKEN),
            ("https://[::]", TOKEN),
            ("http://0.0.0.0", TOKEN),
            ("https://0.0.0.0", TOKEN),
            ("http://[fe80::1]", TOKEN),
            ("https://[fe80::1]", TOKEN),
            ("https://[::ffff:169.254.169.254]", TOKEN),
            ("https://224.0.0.1", TOKEN),
            ("https://255.255.255.255", TOKEN),
            ("https://[ff02::1]", TOKEN),
        ] {
            let error = settings(url, token).service().expect_err(url);
            assert!(!error.to_string().contains(TOKEN), "{error}");
        }
        for allowed in [
            "http://127.0.0.1:18910",
            "http://[::1]:18910",
            "http://localhost:18910",
            "https://accounting-data:18910",
            "https://10.0.0.5:18910",
            "https://bridge.example.com",
        ] {
            assert!(
                matches!(settings(allowed, TOKEN).service(), Ok(Some(_))),
                "{allowed}"
            );
        }
    }

    #[tokio::test]
    async fn bridge_resolver_blocks_imds_link_local_unspecified_and_http_rebinding() {
        let ip = |text: &str| text.parse::<IpAddr>().expect("valid ip");
        let given = |scheme: BridgeScheme, ips: Vec<IpAddr>| BridgeResolver {
            scheme,
            lookup: BridgeLookup::Given(Arc::new(move |_| ips.clone())),
        };
        for refused in [
            vec!["169.254.169.254"],
            vec!["fe80::1"],
            vec!["0.0.0.0"],
            vec!["::"],
            vec!["::ffff:169.254.169.254"],
            vec!["224.0.0.1"],
            vec!["255.255.255.255"],
            vec!["10.0.0.5", "169.254.169.254"],
            vec![],
        ] {
            let ips: Vec<IpAddr> = refused.iter().map(|s| ip(s)).collect();
            let err = given(BridgeScheme::Https, ips)
                .checked("bridge.internal")
                .await
                .expect_err("must reject forbidden ip");
            assert!(
                err.downcast_ref::<RefusedAddress>().is_some(),
                "{refused:?}"
            );
        }
        let err = given(BridgeScheme::HttpLoopback, vec![ip("10.0.0.5")])
            .checked("localhost")
            .await
            .expect_err("http rejects non-loopback");
        assert!(err.downcast_ref::<RefusedAddress>().is_some());

        assert!(
            given(BridgeScheme::HttpLoopback, vec![ip("127.0.0.1")])
                .checked("localhost")
                .await
                .is_ok()
        );
        assert!(
            given(
                BridgeScheme::Https,
                vec![ip("10.0.0.5"), ip("93.184.216.34")]
            )
            .checked("bridge.internal")
            .await
            .is_ok()
        );
    }
}
