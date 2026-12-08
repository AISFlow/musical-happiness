//! The reader's requests to the pages and feeds people name.
//!
//! A request goes through the guarded client ([`crate::egress`]): a host's addresses
//! are checked as it is resolved, and the connection is made to those. Redirects are
//! followed here, at most [`MOST_REDIRECTS`], each one's address held to the check of
//! the first ([`next_target`]). The whole fetch, every hop and the body, ends within
//! [`DEADLINE`]; the body is counted as it comes, whatever `Content-Length` said, and
//! the fetch fails past [`MOST_BYTES`]. No cookie, credential or referrer is sent, and
//! no compression is asked for: a body sent compressed anyway is refused.

use std::sync::Arc;
use std::time::Duration;

use reqwest::Url;
use tokio::sync::Semaphore;

use super::limits::Allowances;
use super::target::{TargetRefusal, next_target};
use crate::egress::{Addresses, CheckedResolver, Refusal, guarded_client_with, is_refused_address};

/// How long one fetch may take, its redirects and its body included.
pub(super) const DEADLINE: Duration = Duration::from_secs(10);
/// The most bytes of a body.
pub(super) const MOST_BYTES: usize = 5 * 1024 * 1024;
/// The most redirects followed.
pub(super) const MOST_REDIRECTS: usize = 3;
/// How many fetches the server makes at once, of every organization.
const MOST_AT_ONCE: usize = 16;
/// How long a connection may take to open.
const CONNECT: Duration = Duration::from_secs(5);

/// The reader's client: its guarded HTTP client, the fetches it lets run at once, and
/// how often each user may make it fetch.
#[derive(Debug)]
pub(crate) struct ReaderClient {
    http: reqwest::Client,
    addresses: Addresses,
    /// [`DEADLINE`], but in the tests of a fetch that does not end.
    deadline: Duration,
    fetching: Arc<Semaphore>,
    pub(super) allowances: Allowances,
}

/// Why a fetch failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FetchError {
    /// An address of it is refused.
    Target(TargetRefusal),
    /// It redirected more than [`MOST_REDIRECTS`] times.
    Redirects,
    /// It answered with this status.
    Status(u16),
    /// It sent its body compressed.
    Encoded,
    /// Its body is larger than [`MOST_BYTES`].
    TooLarge,
    /// It did not end within [`DEADLINE`].
    Timeout,
    /// It could not be reached.
    Network,
}

impl FetchError {
    /// The code of the failure, as a feed keeps the reason its last refresh failed.
    pub(crate) fn code(self) -> &'static str {
        match self {
            Self::Target(refusal) => refusal.code(),
            Self::Redirects => "redirects",
            Self::Status(status) if status >= 500 => "status_5xx",
            Self::Status(404 | 410) => "gone",
            Self::Status(_) => "status",
            Self::Encoded => "encoded",
            Self::TooLarge => "too_large",
            Self::Timeout => "timeout",
            Self::Network => "unreachable",
        }
    }
}

/// What a fetch brought.
#[derive(Debug)]
pub(super) enum Fetch {
    /// The body of the last address, and what it said of it.
    Fetched(Fetched),
    /// It answered that what it sent last did not change (`304`).
    NotModified,
}

/// A body fetched.
#[derive(Debug)]
pub(super) struct Fetched {
    /// The address it came from, after the redirects.
    pub(super) url: Url,
    pub(super) content_type: String,
    pub(super) body: Vec<u8>,
    pub(super) etag: String,
    pub(super) last_modified: String,
}

impl ReaderClient {
    /// A client that reaches `addresses`.
    ///
    /// # Errors
    ///
    /// Returns the error of the HTTP client if it cannot be built.
    pub(crate) fn new(addresses: Addresses) -> Result<Self, reqwest::Error> {
        Self::with_resolver(CheckedResolver::new(addresses), addresses)
    }

    /// A client resolving with `resolver`: for the tests that answer for it.
    pub(crate) fn with_resolver(
        resolver: CheckedResolver,
        addresses: Addresses,
    ) -> Result<Self, reqwest::Error> {
        let http = guarded_client_with(resolver)
            .https_only(addresses == Addresses::PublicOnly)
            .connect_timeout(CONNECT)
            .referer(false)
            .user_agent("fvoci-reader/1 (+https://fvoci.dev)")
            .build()?;
        Ok(Self {
            http,
            addresses,
            deadline: DEADLINE,
            fetching: Arc::new(Semaphore::new(MOST_AT_ONCE)),
            allowances: Allowances::default(),
        })
    }

    /// The client, its fetches ending within `deadline`: for the tests.
    #[cfg(test)]
    pub(super) fn ending_within(mut self, deadline: Duration) -> Self {
        self.deadline = deadline;
        self
    }

    /// Which addresses it reaches.
    pub(crate) fn addresses(&self) -> Addresses {
        self.addresses
    }

    /// Fetches `url`, already checked ([`super::target::first_target`]), asking for
    /// `accept`; with the validators of what it sent last (`ETag`, `Last-Modified`),
    /// if any.
    pub(super) async fn fetch(
        &self,
        url: Url,
        accept: &str,
        validators: (&str, &str),
    ) -> Result<Fetch, FetchError> {
        let fetching = async {
            let _permit = self
                .fetching
                .acquire()
                .await
                .map_err(|_| FetchError::Network)?;
            self.follow(url, accept, validators).await
        };
        tokio::time::timeout(self.deadline, fetching)
            .await
            .unwrap_or(Err(FetchError::Timeout))
    }

    async fn follow(
        &self,
        mut url: Url,
        accept: &str,
        (etag, last_modified): (&str, &str),
    ) -> Result<Fetch, FetchError> {
        let initial_origin = url.origin();
        for hop in 0..=MOST_REDIRECTS {
            let mut request = self
                .http
                .get(url.clone())
                .header("accept", accept)
                .header("accept-encoding", "identity");
            // Never leak conditional validators across origins after a redirect.
            if url.origin() == initial_origin {
                if !etag.is_empty() {
                    request = request.header("if-none-match", etag);
                }
                if !last_modified.is_empty() {
                    request = request.header("if-modified-since", last_modified);
                }
            }
            let response = request.send().await.map_err(|error| {
                if is_refused_address(&error) {
                    FetchError::Target(TargetRefusal::Refused(Refusal::NotPublic))
                } else if error.is_timeout() {
                    FetchError::Timeout
                } else {
                    FetchError::Network
                }
            })?;
            let status = response.status().as_u16();
            match status {
                304 => return Ok(Fetch::NotModified),
                301 | 302 | 303 | 307 | 308 => {
                    let location = ascii_header(&response, "location");
                    if hop == MOST_REDIRECTS || location.is_empty() {
                        return Err(FetchError::Redirects);
                    }
                    url =
                        next_target(&url, &location, self.addresses).map_err(FetchError::Target)?;
                    continue;
                }
                200..=299 => {}
                _ => return Err(FetchError::Status(status)),
            }
            reject_encoded(&response)?;
            let content_type = response
                .headers()
                .get("content-type")
                .map_or_default(|value| String::from_utf8_lossy(value.as_bytes()).into_owned());
            let etag = ascii_header(&response, "etag");
            let last_modified = ascii_header(&response, "last-modified");
            let body = read_body(response).await?;
            return Ok(Fetch::Fetched(Fetched {
                url,
                content_type,
                body,
                etag: etag.chars().take(256).collect(),
                last_modified: last_modified.chars().take(64).collect(),
            }));
        }
        Err(FetchError::Redirects)
    }
}

/// Returns the ASCII string value of `name`, or empty when absent or containing non-ASCII
/// bytes that cannot be forwarded safely.
fn ascii_header(response: &reqwest::Response, name: &str) -> String {
    let Some(value) = response.headers().get(name) else {
        return String::new();
    };
    match value.to_str() {
        Ok(text) => text.to_owned(),
        Err(_) => String::new(),
    }
}

/// Refuses any `Content-Encoding` header that is non-UTF-8 or names any coding other than
/// `identity`, across all header lines and comma-separated tokens.
fn reject_encoded(response: &reqwest::Response) -> Result<(), FetchError> {
    for value in response.headers().get_all("content-encoding") {
        let Ok(text) = value.to_str() else {
            return Err(FetchError::Encoded);
        };
        for coding in text.split(',') {
            let coding = coding.trim();
            if !coding.is_empty() && !coding.eq_ignore_ascii_case("identity") {
                return Err(FetchError::Encoded);
            }
        }
    }
    Ok(())
}

/// The body of `response`, counted as it comes.
async fn read_body(mut response: reqwest::Response) -> Result<Vec<u8>, FetchError> {
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| FetchError::Network)? {
        if body.len() + chunk.len() > MOST_BYTES {
            return Err(FetchError::TooLarge);
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}
