//! The client that posts the organizations' webhooks: one event, as JSON, signed with
//! the endpoint's secret, through the server's one guard of outbound requests
//! ([`crate::egress`]).
//!
//! A post carries `fvoci-event-id`, the event's identifier, the same every time it is
//! posted, and `fvoci-signature: t=<unix seconds>,v1=<hex>`, the HMAC-SHA256 under the
//! secret of `t`, a dot, and the body as it is sent. An endpoint takes it with a 2xx;
//! anything else, a redirect among them, is a failure, and the answer is not read.
//!
//! What a log says of an endpoint is its host: the rest of its address may be a secret
//! of its receiver.

use std::time::{Duration, Instant};

use aws_lc_rs::hmac;
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use fvoci_model::{
    WEBHOOK_EVENT_ID_HEADER, WEBHOOK_SECRET_PREFIX, WEBHOOK_SIGNATURE_HEADER, WebhookDeliveryError,
};
use reqwest::Url;

use crate::egress::{
    Addresses, CheckedResolver, RefusedAddress, guarded_client_with, is_refused_address,
    literal_address,
};

/// The most time connecting to an endpoint may take, within the time of a post.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);

/// How many random bytes a signing secret has.
const SECRET_BYTES: usize = 32;

/// Why an address is not one to post to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum UrlRefusal {
    /// It is no URL with a host.
    #[error("the address is not a URL with a host")]
    NotAUrl,
    /// It is not `https` (nor `http` where any address is allowed).
    #[error("the address is not https")]
    NotHttps,
    /// It carries a user or a password.
    #[error("the address carries credentials")]
    Credentials,
    /// It is, or its host resolves to, an address that is not public.
    #[error("the address is not public")]
    NotPublic,
}

/// What came of a post.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Posted {
    /// The status the endpoint answered; `None` where it gave none.
    pub status: Option<u16>,
    /// Why it failed; `None` if the endpoint took it.
    pub error: Option<WebhookDeliveryError>,
    /// How long it took, in milliseconds.
    pub latency_ms: i64,
}

/// The client of the webhooks.
#[derive(Debug, Clone)]
pub struct WebhookClient {
    http: reqwest::Client,
    resolver: CheckedResolver,
    addresses: Addresses,
}

impl WebhookClient {
    /// A client for endpoints at `addresses`, each post taking at most `timeout`.
    ///
    /// # Errors
    ///
    /// Returns an error if the TLS backend cannot be set up.
    pub fn new(addresses: Addresses, timeout: Duration) -> Result<Self, reqwest::Error> {
        Self::with_resolver(CheckedResolver::new(addresses), addresses, timeout)
    }

    /// A client resolving with `resolver`: for the tests that answer for it.
    pub(crate) fn with_resolver(
        resolver: CheckedResolver,
        addresses: Addresses,
        timeout: Duration,
    ) -> Result<Self, reqwest::Error> {
        let http = guarded_client_with(resolver.clone())
            .https_only(addresses == Addresses::PublicOnly)
            .timeout(timeout)
            .connect_timeout(CONNECT_TIMEOUT.min(timeout))
            .user_agent("fvoci-webhooks")
            .build()?;
        Ok(Self {
            http,
            resolver,
            addresses,
        })
    }

    /// Checks what can be checked of an address before it is resolved: a URL with a
    /// host, `https` (or `http` where any address is allowed), no credentials, and a
    /// host that, if it is an address, is an allowed one.
    ///
    /// # Errors
    ///
    /// Returns why the address is refused.
    pub fn check_url(&self, url: &str) -> Result<Url, UrlRefusal> {
        let parsed = Url::parse(url).map_err(|_| UrlRefusal::NotAUrl)?;
        if parsed.host_str().is_none_or(str::is_empty) {
            return Err(UrlRefusal::NotAUrl);
        }
        match (self.addresses, parsed.scheme()) {
            (_, "https") | (Addresses::Any, "http") => {}
            _ => return Err(UrlRefusal::NotHttps),
        }
        if !parsed.username().is_empty() || parsed.password().is_some() {
            return Err(UrlRefusal::Credentials);
        }
        if let Some(address) = literal_address(&parsed)
            && !self.addresses.allows(address)
        {
            return Err(UrlRefusal::NotPublic);
        }
        Ok(parsed)
    }

    /// Checks an address an administrator registers: [`Self::check_url`], and that
    /// its host does not resolve to an address that is not allowed. A host that does
    /// not resolve yet is taken: every post resolves it again, and checks it then.
    ///
    /// # Errors
    ///
    /// Returns why the address is refused.
    pub async fn check_registered(&self, url: &str) -> Result<(), UrlRefusal> {
        let parsed = self.check_url(url)?;
        if literal_address(&parsed).is_some() {
            return Ok(());
        }
        let host = parsed.host_str().unwrap_or_default();
        match self.resolver.checked(host).await {
            Err(error) if error.downcast_ref::<RefusedAddress>().is_some() => {
                Err(UrlRefusal::NotPublic)
            }
            Ok(_) | Err(_) => Ok(()),
        }
    }

    /// Posts `body`, the event `event_id`, to `url`, signed with `secret` at
    /// `unix_seconds`.
    pub async fn post(
        &self,
        url: &str,
        event_id: &str,
        secret: &str,
        body: Vec<u8>,
        unix_seconds: i64,
    ) -> Posted {
        let started = Instant::now();
        let refused = |error| Posted {
            status: None,
            error: Some(error),
            latency_ms: 0,
        };
        let parsed = match self.check_url(url) {
            Ok(parsed) => parsed,
            Err(UrlRefusal::NotPublic) => return refused(WebhookDeliveryError::RefusedAddress),
            Err(_) => return refused(WebhookDeliveryError::Unreachable),
        };
        let host = parsed.host_str().unwrap_or_default().to_owned();
        let signature = signature(secret, unix_seconds, &body);
        let sent = self
            .http
            .post(parsed)
            .header("content-type", "application/json")
            .header(WEBHOOK_EVENT_ID_HEADER, event_id)
            .header(WEBHOOK_SIGNATURE_HEADER, signature)
            .body(body)
            .send()
            .await;
        let latency_ms = i64::try_from(started.elapsed().as_millis()).unwrap_or(i64::MAX);
        match sent {
            Ok(response) => {
                let status = response.status();
                let error = if status.is_success() {
                    None
                } else if status.is_redirection() {
                    Some(WebhookDeliveryError::Redirect)
                } else {
                    Some(WebhookDeliveryError::Status)
                };
                Posted {
                    status: Some(status.as_u16()),
                    error,
                    latency_ms,
                }
            }
            Err(error) => {
                let kind = if is_refused_address(&error) {
                    WebhookDeliveryError::RefusedAddress
                } else if error.is_timeout() {
                    WebhookDeliveryError::Timeout
                } else {
                    WebhookDeliveryError::Unreachable
                };
                tracing::debug!(host, error = %error.without_url(), "a webhook post failed");
                Posted {
                    status: None,
                    error: Some(kind),
                    latency_ms,
                }
            }
        }
    }
}

/// The value of `fvoci-signature` for `body` posted at `unix_seconds` with `secret`.
#[must_use]
pub fn signature(secret: &str, unix_seconds: i64, body: &[u8]) -> String {
    let key = hmac::Key::new(hmac::HMAC_SHA256, secret.as_bytes());
    let mut context = hmac::Context::with_key(&key);
    context.update(unix_seconds.to_string().as_bytes());
    context.update(b".");
    context.update(body);
    let tag = context.sign();
    let mut hex = String::with_capacity(tag.as_ref().len() * 2);
    for byte in tag.as_ref() {
        use std::fmt::Write as _;
        let _ = write!(hex, "{byte:02x}");
    }
    format!("t={unix_seconds},v1={hex}")
}

/// A new signing secret: `whsec_` and 32 random bytes in unpadded base64url.
///
/// # Panics
///
/// Panics if the operating system cannot supply random bytes.
#[must_use]
pub fn new_signing_secret() -> String {
    let mut bytes = [0_u8; SECRET_BYTES];
    getrandom::fill(&mut bytes)
        .expect("the operating system's random number generator supplies bytes");
    format!("{WEBHOOK_SECRET_PREFIX}{}", URL_SAFE_NO_PAD.encode(bytes))
}

/// What a signing secret is sealed for: the endpoint, of its organization. A secret
/// sealed for another endpoint does not open as this one's.
#[must_use]
pub fn secret_context(org_id: &str, endpoint_id: &str) -> Vec<u8> {
    let mut context = b"org webhook signing secret".to_vec();
    for part in [org_id, endpoint_id] {
        let length = u64::try_from(part.len()).unwrap_or(u64::MAX);
        context.extend_from_slice(&length.to_be_bytes());
        context.extend_from_slice(part.as_bytes());
    }
    context
}

#[cfg(test)]
mod tests;
