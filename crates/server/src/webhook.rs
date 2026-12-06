//! The client that posts the organizations' webhooks: one event, as JSON, signed with
//! the endpoint's secret, through the server's one guard of outbound requests
//! ([`crate::egress`]).
//!
//! A post carries `fvoci-event-id`, the event's identifier, the same every time it is
//! posted, and `fvoci-signature: t=<unix seconds>,v1=<hex>`, the HMAC-SHA256 under the
//! secret of `t`, a dot, and the body as it is sent. For a day after a rotation the
//! secret it replaced signs too, in a second `v1` after the first (`t=…,v1=<new>,v1=<old>`):
//! a receiver takes a post that one of them verifies, and is given the day to take the
//! new secret. An endpoint takes it with a 2xx; anything else, a redirect among them, is
//! a failure, and the answer is not read.
//!
//! An address is `https` at a public host ([`crate::egress::check_target`]), at whatever
//! port its receiver named: one at a public host is the receiver's to open.
//!
//! What a log says of an endpoint is its host: the rest of its address may be a secret
//! of its receiver.

pub mod format;

use std::time::{Duration, Instant};

use aws_lc_rs::hmac;
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use fvoci_model::{
    WEBHOOK_EVENT_ID_HEADER, WEBHOOK_SECRET_PREFIX, WEBHOOK_SIGNATURE_HEADER, WebhookDeliveryError,
    lower_hex,
};
use reqwest::Url;

use crate::egress::{
    Addresses, CheckedResolver, Refusal, RefusedAddress, check_target, guarded_client_with,
    is_refused_address, literal_address,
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

    /// Checks what can be checked of an address before it is resolved: a URL that
    /// [`check_target`] takes.
    ///
    /// # Errors
    ///
    /// Returns why the address is refused.
    pub fn check_url(&self, url: &str) -> Result<Url, UrlRefusal> {
        let parsed = Url::parse(url).map_err(|_| UrlRefusal::NotAUrl)?;
        check_target(&parsed, self.addresses).map_err(|refusal| match refusal {
            Refusal::NoHost => UrlRefusal::NotAUrl,
            Refusal::NotHttps => UrlRefusal::NotHttps,
            Refusal::Credentials => UrlRefusal::Credentials,
            Refusal::NotPublic => UrlRefusal::NotPublic,
        })?;
        Ok(parsed)
    }

    /// Checks an address an administrator registers: [`Self::check_url`], and that
    /// its host does not resolve to an address that is not allowed. A host that does
    /// not resolve yet, or not within [`REGISTRATION_LOOKUP_TIMEOUT`], is taken: every
    /// post resolves it again, and checks it then. The request waits no longer; the
    /// system's lookup, which cannot be called off, ends on its own.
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
        let lookup = self.resolver.checked(host);
        match tokio::time::timeout(REGISTRATION_LOOKUP_TIMEOUT, lookup).await {
            Ok(Err(error)) if error.downcast_ref::<RefusedAddress>().is_some() => {
                Err(UrlRefusal::NotPublic)
            }
            Ok(_) | Err(_) => Ok(()),
        }
    }

    /// Posts `body`, the event `event_id`, to `url`, signed with each of `secrets` (the
    /// endpoint's, then the one a rotation replaced, while it signs) at `unix_seconds`.
    pub async fn post(
        &self,
        url: &str,
        event_id: &str,
        secrets: &[&str],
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
        let signature = signature(secrets, unix_seconds, &body);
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

/// The value of `fvoci-signature` for `body` posted at `unix_seconds`, signed with each
/// of `secrets` in turn: `t=<unix seconds>`, then a `v1=<hex>` a secret.
#[must_use]
pub fn signature(secrets: &[&str], unix_seconds: i64, body: &[u8]) -> String {
    let mut value = format!("t={unix_seconds}");
    for secret in secrets {
        let key = hmac::Key::new(hmac::HMAC_SHA256, secret.as_bytes());
        let mut context = hmac::Context::with_key(&key);
        context.update(unix_seconds.to_string().as_bytes());
        context.update(b".");
        context.update(body);
        value.push_str(",v1=");
        value.push_str(&lower_hex(context.sign().as_ref()));
    }
    value
}

/// How long the check of an address registered waits for its host to resolve.
pub const REGISTRATION_LOOKUP_TIMEOUT: Duration = Duration::from_secs(5);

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
mod tests {
    use std::net::IpAddr;

    use super::*;
    use crate::egress::receiver::{Answer, Receiver};

    /// The vector a receiver checks its code against: computed apart from this code
    /// (Python's `hmac`, SHA-256) over `t`, a dot, and the body.
    #[test]
    fn the_signature_is_the_hmac_of_the_time_a_dot_and_the_body() {
        let body = br#"{"id":"evt","type":"webhook.test"}"#;
        assert_eq!(
            signature(
                &["whsec_MfKQ9r8GKYqrTwjUPD8ILPZIo2LaLaSw"],
                1_767_225_600,
                body
            ),
            "t=1767225600,v1=ff82aad935da14fb4f6d69979fa475a559add26ea8e2ff5fb7219919fc6edc0f"
        );
        // After a rotation, the secret it replaced signs after the new one.
        let both = signature(
            &["whsec_new", "whsec_MfKQ9r8GKYqrTwjUPD8ILPZIo2LaLaSw"],
            1_767_225_600,
            body,
        );
        let (new, old) = both.rsplit_once(",v1=").expect("two signatures");
        assert_eq!(new, signature(&["whsec_new"], 1_767_225_600, body));
        assert_eq!(
            old,
            "ff82aad935da14fb4f6d69979fa475a559add26ea8e2ff5fb7219919fc6edc0f"
        );
    }

    #[test]
    fn a_secret_is_new_each_time_and_sealed_for_one_endpoint() {
        let secret = new_signing_secret();
        assert!(secret.starts_with("whsec_"), "{secret}");
        assert_eq!(secret.len(), "whsec_".len() + 43);
        assert_ne!(secret, new_signing_secret());
        assert_ne!(secret_context("o", "ab"), secret_context("oa", "b"));
    }

    fn client(addresses: Addresses, answer: &'static str) -> WebhookClient {
        let address: IpAddr = answer.parse().expect("an address");
        WebhookClient::with_resolver(
            CheckedResolver::answering(addresses, move |_| vec![address]),
            addresses,
            Duration::from_secs(2),
        )
        .expect("a client")
    }

    #[tokio::test]
    async fn an_address_that_is_not_one_to_post_to_is_refused_when_it_is_registered() {
        let public_only = client(Addresses::PublicOnly, "93.184.216.34");
        for (url, refusal) in [
            ("not a url", UrlRefusal::NotAUrl),
            ("http://hooks.example.com/x", UrlRefusal::NotHttps),
            ("ftp://hooks.example.com/x", UrlRefusal::NotHttps),
            (
                "https://user:pw@hooks.example.com/x",
                UrlRefusal::Credentials,
            ),
            ("https://127.0.0.1/x", UrlRefusal::NotPublic),
            ("https://[::1]/x", UrlRefusal::NotPublic),
            ("https://[::ffff:127.0.0.1]/x", UrlRefusal::NotPublic),
            (
                "https://169.254.169.254/latest/meta-data",
                UrlRefusal::NotPublic,
            ),
            ("https://10.1.2.3/x", UrlRefusal::NotPublic),
            ("https://192.168.0.10/x", UrlRefusal::NotPublic),
            ("https://[fe80::1]/x", UrlRefusal::NotPublic),
        ] {
            assert_eq!(
                public_only.check_registered(url).await,
                Err(refusal),
                "{url}"
            );
        }
        assert_eq!(
            public_only
                .check_registered("https://hooks.example.com/x?token=1")
                .await,
            Ok(())
        );
        for answer in [
            "169.254.169.254",
            "127.0.0.1",
            "::1",
            "10.0.0.1",
            "::ffff:10.0.0.1",
        ] {
            assert_eq!(
                client(Addresses::PublicOnly, answer)
                    .check_registered("https://hooks.example.com/x")
                    .await,
                Err(UrlRefusal::NotPublic),
                "a name resolving to {answer}"
            );
        }
        let any = client(Addresses::Any, "127.0.0.1");
        assert_eq!(any.check_registered("http://127.0.0.1:9/x").await, Ok(()));
    }

    #[tokio::test]
    async fn a_post_is_signed_and_names_its_event() {
        let receiver = Receiver::start(|_| Answer::Status(204)).await;
        let posted = client(Addresses::Any, "127.0.0.1")
            .post(
                &format!("http://hooks.example.test:{}/hook", receiver.port),
                "event-1",
                &["whsec_s"],
                b"{\"a\":1}".to_vec(),
                1_767_225_600,
            )
            .await;
        assert_eq!(posted.status, Some(204));
        assert_eq!(posted.error, None);
        let heard = receiver.heard();
        let heard = &heard[0];
        assert_eq!(heard.body, b"{\"a\":1}");
        assert_eq!(heard.header("fvoci-event-id"), Some("event-1"));
        assert_eq!(heard.header("content-type"), Some("application/json"));
        assert_eq!(
            heard.header("fvoci-signature"),
            Some(signature(&["whsec_s"], 1_767_225_600, b"{\"a\":1}").as_str())
        );
    }

    #[tokio::test]
    async fn a_post_that_is_not_taken_says_why() {
        let any = client(Addresses::Any, "127.0.0.1");
        let failing = Receiver::start(|_| Answer::Status(500)).await;
        let url = format!("http://hooks.example.test:{}/hook", failing.port);
        let posted = any.post(&url, "e", &["s"], Vec::new(), 0).await;
        assert_eq!(
            (posted.status, posted.error),
            (Some(500), Some(WebhookDeliveryError::Status))
        );

        let moved = Receiver::start(|path| {
            if path == "/hook" {
                Answer::Redirect(308, "/elsewhere")
            } else {
                Answer::Status(204)
            }
        })
        .await;
        let url = format!("http://hooks.example.test:{}/hook", moved.port);
        let posted = any.post(&url, "e", &["s"], Vec::new(), 0).await;
        assert_eq!(
            (posted.status, posted.error),
            (Some(308), Some(WebhookDeliveryError::Redirect))
        );
        assert_eq!(moved.count("/elsewhere"), 0, "not followed");

        // A receiver that answers after the time a post may take.
        let late = Receiver::start(|_| Answer::Late).await;
        let hasty = WebhookClient::with_resolver(
            CheckedResolver::answering(Addresses::Any, |_| vec![IpAddr::from([127, 0, 0, 1])]),
            Addresses::Any,
            Duration::from_millis(300),
        )
        .expect("a client");
        let url = format!("http://hooks.example.test:{}/hook", late.port);
        let posted = hasty.post(&url, "e", &["s"], Vec::new(), 0).await;
        assert_eq!(posted.error, Some(WebhookDeliveryError::Timeout));

        // A name that resolves to loopback where only public addresses are allowed.
        let posted = client(Addresses::PublicOnly, "127.0.0.1")
            .post(
                "https://hooks.example.test/hook",
                "e",
                &["s"],
                Vec::new(),
                0,
            )
            .await;
        assert_eq!(posted.error, Some(WebhookDeliveryError::RefusedAddress));
        let posted = client(Addresses::PublicOnly, "93.184.216.34")
            .post("https://169.254.169.254/latest", "e", &["s"], Vec::new(), 0)
            .await;
        assert_eq!(posted.error, Some(WebhookDeliveryError::RefusedAddress));
    }

    /// The check of an address registered waits no longer than its bound for a host
    /// that does not resolve, and takes it.
    #[tokio::test(start_paused = true)]
    async fn a_host_that_does_not_resolve_in_time_is_taken() {
        let resolver = CheckedResolver::never_answering(Addresses::PublicOnly);
        let client =
            WebhookClient::with_resolver(resolver, Addresses::PublicOnly, Duration::from_secs(9))
                .expect("a client");
        let started = tokio::time::Instant::now();
        let check = client.check_registered("https://slow.example.com/in");
        let checked = tokio::time::timeout(Duration::from_secs(60), check).await;
        assert_eq!(checked, Ok(Ok(())), "not held for the lookup");
        assert_eq!(started.elapsed(), REGISTRATION_LOOKUP_TIMEOUT);
    }
}
