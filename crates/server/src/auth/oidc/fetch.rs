//! The requests the server sends to the providers: discovery, tokens, keys.
//!
//! An organization's administrator names the provider, so the address is not the
//! server's own choice: it is held to what may be reached from outside. Every request
//!
//! * goes to an `https` address;
//! * goes through the server's one guard of such requests ([`crate::egress`]): to a
//!   host whose addresses are all public, unless `oidc_allow_private_addresses` lets it
//!   go anywhere, connected to at the addresses that were checked, following no
//!   redirect and taking no proxy;
//! * takes at most [`MAX_RESPONSE_BYTES`] of answer, within [`REQUEST_TIMEOUT`].

use std::time::Duration;

use reqwest::Url;
use serde::de::DeserializeOwned;
use thiserror::Error;

use crate::egress::{Addresses, Refusal, check_target, guarded_client, is_refused_address};

/// How long a request to a provider may take, from connecting to the last byte.
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);

/// How long connecting to a provider may take.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);

/// The most bytes of an answer that are read. A discovery document or a set of keys is
/// a few kilobytes.
pub const MAX_RESPONSE_BYTES: usize = 1024 * 1024;

/// Why a request to a provider gave nothing to go on. What it says is the server's,
/// never the provider's: the provider's answer is not repeated.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum FetchError {
    /// The address is no `https` address.
    #[error("the address is not https")]
    NotHttps,
    /// The host is, or resolves to, an address that is not public.
    #[error("the host is not at a public address")]
    NotPublic,
    /// The address carries a user or a password.
    #[error("the address carries credentials")]
    Credentials,
    /// The host could not be reached, or did not answer in time.
    #[error("the host could not be reached")]
    Unreachable,
    /// The answer has a status other than 2xx; a redirect is one of these.
    #[error("the answer has the status {0}")]
    Status(u16),
    /// The answer is larger than the server reads.
    #[error("the answer is larger than {MAX_RESPONSE_BYTES} bytes")]
    TooLarge,
    /// The answer is not the JSON that was asked for.
    #[error("the answer is not the JSON that was asked for")]
    NotJson,
}

/// The client that talks to providers.
#[derive(Debug, Clone)]
pub struct Fetcher {
    http: reqwest::Client,
    addresses: Addresses,
}

impl Fetcher {
    /// A client for providers at `addresses`, which trusts the system's certificate
    /// authorities and `extra_roots` (DER).
    ///
    /// # Errors
    ///
    /// Returns an error if the TLS backend cannot be set up or a certificate is none.
    pub fn new(addresses: Addresses, extra_roots: &[Vec<u8>]) -> Result<Self, reqwest::Error> {
        let roots = extra_roots
            .iter()
            .map(|der| reqwest::Certificate::from_der(der))
            .collect::<Result<Vec<_>, _>>()?;
        let http = guarded_client(addresses)
            .https_only(true)
            .timeout(REQUEST_TIMEOUT)
            .connect_timeout(CONNECT_TIMEOUT)
            .tls_certs_merge(roots)
            .build()?;
        Ok(Self { http, addresses })
    }

    /// Reads the JSON at `url` with a `GET`.
    ///
    /// # Errors
    ///
    /// Returns why the answer gives nothing to go on.
    pub async fn get_json<T: DeserializeOwned>(&self, url: &str) -> Result<T, FetchError> {
        let url = self.check(url)?;
        self.json(self.http.get(url)).await
    }

    /// Posts a form to `url` and reads the JSON of the answer. `basic` is the user and
    /// the password of HTTP Basic authentication, if any.
    ///
    /// # Errors
    ///
    /// Returns why the answer gives nothing to go on.
    pub async fn post_form<T: DeserializeOwned>(
        &self,
        url: &str,
        form: &[(&str, &str)],
        basic: Option<(&str, &str)>,
    ) -> Result<T, FetchError> {
        let url = self.check(url)?;
        let mut request = self.http.post(url).form(form);
        if let Some((user, password)) = basic {
            request = request.basic_auth(user, Some(password));
        }
        self.json(request).await
    }

    /// Checks what can be checked of an address before it is resolved, as every
    /// guarded request is ([`check_target`]), and that it is `https`: also where any
    /// address is allowed, a provider is asked over `https` alone.
    fn check(&self, url: &str) -> Result<Url, FetchError> {
        let url = Url::parse(url).map_err(|_| FetchError::NotHttps)?;
        if url.scheme() != "https" {
            return Err(FetchError::NotHttps);
        }
        check_target(&url, self.addresses).map_err(|refusal| match refusal {
            Refusal::NoHost | Refusal::NotHttps => FetchError::NotHttps,
            Refusal::Credentials => FetchError::Credentials,
            Refusal::NotPublic => FetchError::NotPublic,
        })?;
        Ok(url)
    }

    async fn json<T: DeserializeOwned>(
        &self,
        request: reqwest::RequestBuilder,
    ) -> Result<T, FetchError> {
        let mut response = request.send().await.map_err(|error| {
            if is_refused_address(&error) {
                FetchError::NotPublic
            } else {
                // What failed (TLS, a refused connection, the time): for the operator.
                // The request's form is not in it.
                tracing::debug!(error = %error.without_url(), "a provider could not be reached");
                FetchError::Unreachable
            }
        })?;
        let status = response.status();
        if !status.is_success() {
            return Err(FetchError::Status(status.as_u16()));
        }
        if response
            .content_length()
            .is_some_and(|length| length > u64::try_from(MAX_RESPONSE_BYTES).unwrap_or(u64::MAX))
        {
            return Err(FetchError::TooLarge);
        }
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|error| {
            tracing::debug!(error = %error.without_url(), "a provider's answer broke off");
            FetchError::Unreachable
        })? {
            if body.len() + chunk.len() > MAX_RESPONSE_BYTES {
                return Err(FetchError::TooLarge);
            }
            body.extend_from_slice(&chunk);
        }
        serde_json::from_slice(&body).map_err(|_| FetchError::NotJson)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fetcher(addresses: Addresses) -> Fetcher {
        Fetcher::new(addresses, &[]).expect("a client")
    }

    #[test]
    fn an_address_that_is_not_https_or_not_public_is_refused_before_it_is_asked() {
        let public_only = fetcher(Addresses::PublicOnly);
        for (url, refusal) in [
            ("http://example.com/x", FetchError::NotHttps),
            ("ftp://example.com/x", FetchError::NotHttps),
            ("not a url", FetchError::NotHttps),
            ("https://127.0.0.1/x", FetchError::NotPublic),
            ("https://0x7f.1/x", FetchError::NotPublic),
            ("https://2130706433/x", FetchError::NotPublic),
            ("https://[::1]/x", FetchError::NotPublic),
            ("https://[::ffff:127.0.0.1]/x", FetchError::NotPublic),
            ("https://[::ffff:7f00:1]/x", FetchError::NotPublic),
            ("https://169.254.169.254/latest", FetchError::NotPublic),
            ("https://user:pw@example.com/x", FetchError::Credentials),
        ] {
            assert_eq!(public_only.check(url).err(), Some(refusal), "{url}");
        }
        let any = fetcher(Addresses::Any);
        assert!(any.check("https://127.0.0.1/x").is_ok());
        assert_eq!(
            any.check("http://127.0.0.1/x").err(),
            Some(FetchError::NotHttps),
            "https whatever the address"
        );
    }

    #[tokio::test]
    async fn a_provider_at_a_name_that_resolves_to_loopback_is_refused() {
        let error = fetcher(Addresses::PublicOnly)
            .get_json::<serde_json::Value>("https://localhost:9/x")
            .await
            .expect_err("refused");
        assert_eq!(error, FetchError::NotPublic);
    }
}
