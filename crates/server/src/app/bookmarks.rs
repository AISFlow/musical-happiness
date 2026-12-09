//! SSRF-safe `/북마크` web preview unfurler (`POST /w/{workspaceId}/bookmarks/unfurl`).
//!
//! Enforces:
//! - `http://` or `https://` URLs (`<= 2,048` chars, no credentials) checked via
//!   [`crate::egress::check_target`] and [`CheckedResolver`] on the initial target and
//!   every redirect hop (`<= 3` hops).
//! - Total deadline `<= 5s`, streamed body `<= 1 MiB`, `Accept-Encoding: identity` (refuses
//!   compressed responses), zero cookies/credentials/referrer forwarded.
//! - PIPA Zero-IP-Leak: returns only sanitized plain text `{ url, domain, title, description, siteName }`
//!   and NEVER returns third-party image/favicon URLs for reader browsers to hotlink.
//! - 0% `Diary` & `OrgKind::Personal` egress (`403 bookmark_egress_disabled`).

use std::sync::Arc;
use std::time::Duration;

use fvoci_model::bookmark::{
    BOOKMARK_DESCRIPTION_MAX_CHARS, BOOKMARK_DOMAIN_MAX_CHARS, BOOKMARK_SITE_NAME_MAX_CHARS,
    BOOKMARK_TITLE_MAX_CHARS, BOOKMARK_URL_MAX_CHARS, UnfurlBookmarkRequest, UnfurledBookmark,
    sanitize_bookmark_text,
};
use fvoci_model::{ContainerKind, OrgKind};
use reqwest::Url;
use tokio::sync::Semaphore;

use super::App;
use super::reader::limits::Allowances;
use super::reader::{charset, dom};
use crate::egress::{
    Addresses, CheckedResolver, Refusal, check_target, guarded_client_with, is_refused_address,
};
use crate::error::{AppError, ErrorKind, Reason};
use crate::permissions::ContainerPermission;

/// Maximum wall-clock duration for a bookmark unfurl (all redirect hops + body read).
const UNFURL_TIMEOUT: Duration = Duration::from_secs(5);
/// TCP/TLS connect timeout per hop.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(4);
/// Maximum streamed HTML response size (`1 MiB`).
const UNFURL_MAX_BYTES: usize = 1024 * 1024;
/// Maximum HTTP redirect hops followed.
const MAX_REDIRECT_HOPS: usize = 3;
/// Server-wide concurrent bookmark unfurl semaphore.
const MAX_CONCURRENT_UNFURLS: usize = 16;
/// `Accept` header sent on unfurl requests.
const HTML_ACCEPT: &str = "text/html,application/xhtml+xml;q=0.9,*/*;q=0.1";

/// Guarded HTTP client and per-user rate allowances for `/북마크` unfurling.
#[derive(Debug)]
pub(crate) struct BookmarkClient {
    http: reqwest::Client,
    addresses: Addresses,
    fetching: Arc<Semaphore>,
    allowances: Allowances,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum UnfurlFailure {
    Refused(&'static str),
    Fetch(&'static str),
}

struct FetchedHtml {
    final_url: Url,
    content_type: String,
    body: Vec<u8>,
}

impl BookmarkClient {
    /// Builds a guarded bookmark unfurl client for `addresses`.
    pub(crate) fn new(addresses: Addresses) -> Result<Self, reqwest::Error> {
        Self::resolving_with(CheckedResolver::new(addresses), addresses)
    }

    fn resolving_with(
        resolver: CheckedResolver,
        addresses: Addresses,
    ) -> Result<Self, reqwest::Error> {
        let http = guarded_client_with(resolver)
            .connect_timeout(CONNECT_TIMEOUT)
            .referer(false)
            .user_agent("fvoci-bookmark/1 (+https://fvoci.dev)")
            .build()?;
        Ok(Self {
            http,
            addresses,
            fetching: Arc::new(Semaphore::new(MAX_CONCURRENT_UNFURLS)),
            allowances: Allowances::default(),
        })
    }

    async fn fetch_html(&self, initial: Url) -> Result<FetchedHtml, UnfurlFailure> {
        let work = async {
            let _permit = self
                .fetching
                .acquire()
                .await
                .map_err(|_| UnfurlFailure::Fetch("bookmark unfurl service unavailable"))?;
            self.follow_hops(initial).await
        };
        tokio::time::timeout(UNFURL_TIMEOUT, work)
            .await
            .unwrap_or(Err(UnfurlFailure::Fetch(
                "bookmark target timed out after 5 seconds",
            )))
    }

    async fn follow_hops(&self, mut url: Url) -> Result<FetchedHtml, UnfurlFailure> {
        for hop in 0..=MAX_REDIRECT_HOPS {
            let response = self
                .http
                .get(url.clone())
                .header("accept", HTML_ACCEPT)
                .header("accept-encoding", "identity")
                .send()
                .await
                .map_err(fetch_failure)?;
            let status = response.status().as_u16();
            if matches!(status, 301 | 302 | 303 | 307 | 308) {
                let Some(loc) = response
                    .headers()
                    .get("location")
                    .and_then(|v| v.to_str().ok())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                else {
                    return Err(UnfurlFailure::Fetch(
                        "redirect missing valid Location header",
                    ));
                };
                if hop == MAX_REDIRECT_HOPS {
                    return Err(UnfurlFailure::Fetch(
                        "bookmark exceeded maximum of 3 redirects",
                    ));
                }
                url = next_hop(&url, loc, self.addresses)?;
                continue;
            }
            if !(200..=299).contains(&status) {
                return Err(UnfurlFailure::Fetch(
                    "bookmark target returned an HTTP error",
                ));
            }
            reject_compressed(&response)?;
            let content_type = response
                .headers()
                .get("content-type")
                .map_or_default(|v| String::from_utf8_lossy(v.as_bytes()).into_owned());
            if !is_acceptable_html_type(&content_type) {
                return Err(UnfurlFailure::Fetch("bookmark target is not an HTML page"));
            }
            let body = read_bounded_body(response).await?;
            return Ok(FetchedHtml {
                final_url: url,
                content_type,
                body,
            });
        }
        Err(UnfurlFailure::Fetch(
            "bookmark exceeded maximum of 3 redirects",
        ))
    }
}

/// Validates an `http://` or `https://` URL through [`crate::egress::check_target`].
/// What the client is told of a request that failed, with its cause logged (without
/// the address, which is the member's).
fn fetch_failure(err: reqwest::Error) -> UnfurlFailure {
    let failure = if is_refused_address(&err) {
        UnfurlFailure::Refused("bookmark host resolved to a non-public IP address")
    } else if err.is_timeout() {
        UnfurlFailure::Fetch("bookmark target timed out")
    } else {
        UnfurlFailure::Fetch("bookmark target could not be reached")
    };
    tracing::debug!(error = %err.without_url(), "a bookmark fetch failed");
    failure
}

fn parse_and_validate_url(raw: &str, addresses: Addresses) -> Result<Url, UnfurlFailure> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(UnfurlFailure::Refused("bookmark URL is required"));
    }
    let parsed = Url::parse(trimmed)
        .map_err(|_| UnfurlFailure::Refused("bookmark URL must be a valid http or https URL"))?;
    validate_bookmark_url(parsed, addresses)
}

/// The URL a redirect's `Location` names from `url`, checked as the first one was before
/// it is followed.
fn next_hop(url: &Url, location: &str, addresses: Addresses) -> Result<Url, UnfurlFailure> {
    let joined = url
        .join(location)
        .map_err(|_| UnfurlFailure::Refused("redirect Location is not a valid URL"))?;
    validate_bookmark_url(joined, addresses)
}

fn validate_bookmark_url(mut url: Url, addresses: Addresses) -> Result<Url, UnfurlFailure> {
    url.set_fragment(None);
    if !matches!(url.scheme(), "http" | "https") {
        return Err(UnfurlFailure::Refused(
            "bookmark URL scheme must be http:// or https://",
        ));
    }
    if url.as_str().len() > BOOKMARK_URL_MAX_CHARS {
        return Err(UnfurlFailure::Refused(
            "bookmark URL exceeds 2048 characters",
        ));
    }
    let mut https_check = url.clone();
    if https_check.scheme() == "http" {
        https_check
            .set_scheme("https")
            .map_err(|()| UnfurlFailure::Refused("bookmark URL has no host"))?;
    }
    check_target(&https_check, addresses).map_err(|refusal| match refusal {
        Refusal::NoHost => UnfurlFailure::Refused("bookmark URL has no host"),
        Refusal::NotHttps => {
            UnfurlFailure::Refused("bookmark URL scheme must be http:// or https://")
        }
        Refusal::Credentials => {
            UnfurlFailure::Refused("bookmark URL must not contain user credentials")
        }
        Refusal::NotPublic => {
            UnfurlFailure::Refused("bookmark URL host is not a public IP address")
        }
    })?;
    Ok(url)
}

fn reject_compressed(response: &reqwest::Response) -> Result<(), UnfurlFailure> {
    for value in response.headers().get_all("content-encoding") {
        let Ok(text) = value.to_str() else {
            return Err(UnfurlFailure::Fetch("compressed response refused"));
        };
        for coding in text.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            if !coding.eq_ignore_ascii_case("identity") {
                return Err(UnfurlFailure::Fetch("compressed response refused"));
            }
        }
    }
    Ok(())
}

fn is_acceptable_html_type(content_type: &str) -> bool {
    let media = content_type
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    media.is_empty() || media == "text/html" || media == "application/xhtml+xml"
}

async fn read_bounded_body(mut response: reqwest::Response) -> Result<Vec<u8>, UnfurlFailure> {
    if let Some(declared) = response.content_length()
        && declared > u64::try_from(UNFURL_MAX_BYTES).unwrap_or(u64::MAX)
    {
        return Err(UnfurlFailure::Fetch(
            "bookmark response exceeds 1 MiB limit",
        ));
    }
    let mut buf = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|err| {
        tracing::debug!(error = %err.without_url(), "a bookmark response broke off");
        UnfurlFailure::Fetch("error reading bookmark response stream")
    })? {
        if buf.len().saturating_add(chunk.len()) > UNFURL_MAX_BYTES {
            return Err(UnfurlFailure::Fetch(
                "bookmark response exceeds 1 MiB limit",
            ));
        }
        buf.extend_from_slice(&chunk);
    }
    Ok(buf)
}

fn extract_metadata(fetched: &FetchedHtml) -> UnfurledBookmark {
    let html = charset::decode(&fetched.body, &fetched.content_type);
    let page = dom::parse(&html);
    let mut og_title = None;
    let mut twitter_title = None;
    let mut og_desc = None;
    let mut meta_desc = None;
    let mut twitter_desc = None;
    let mut site_name = None;
    for idx in page.elements("meta") {
        // A blank value says nothing: it leaves the next source of the field its turn.
        let Some(content) = page.attr(idx, "content").filter(|c| !c.trim().is_empty()) else {
            continue;
        };
        let key = page
            .attr(idx, "property")
            .or_else(|| page.attr(idx, "name"))
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase();
        match key.as_str() {
            "og:title" if og_title.is_none() => og_title = Some(content.to_owned()),
            "twitter:title" if twitter_title.is_none() => twitter_title = Some(content.to_owned()),
            "og:description" if og_desc.is_none() => og_desc = Some(content.to_owned()),
            "description" if meta_desc.is_none() => meta_desc = Some(content.to_owned()),
            "twitter:description" if twitter_desc.is_none() => {
                twitter_desc = Some(content.to_owned());
            }
            "og:site_name" if site_name.is_none() => site_name = Some(content.to_owned()),
            _ => {}
        }
    }
    let doc_title = page
        .elements("title")
        .first()
        .map(|&idx| page.text_bounded(idx, BOOKMARK_TITLE_MAX_CHARS * 2));
    let domain = canonical_domain(&page, &fetched.final_url);
    let title = first_shown(
        [og_title, twitter_title, doc_title],
        BOOKMARK_TITLE_MAX_CHARS,
    )
    .unwrap_or_else(|| domain.clone());
    let description = first_shown(
        [og_desc, meta_desc, twitter_desc],
        BOOKMARK_DESCRIPTION_MAX_CHARS,
    )
    .unwrap_or_default();
    let site_name =
        sanitize_bookmark_text(&site_name.unwrap_or_default(), BOOKMARK_SITE_NAME_MAX_CHARS);
    UnfurledBookmark {
        url: fetched.final_url.to_string(),
        domain,
        title,
        description,
        site_name,
    }
}

/// The first of `sources`, in their order, that still says something once sanitized: one
/// left empty (only spaces or invisible characters) gives the next its turn.
fn first_shown<const N: usize>(sources: [Option<String>; N], max_units: usize) -> Option<String> {
    sources
        .into_iter()
        .flatten()
        .map(|raw| sanitize_bookmark_text(&raw, max_units))
        .find(|text| !text.is_empty())
}

fn canonical_domain(page: &dom::Page, final_url: &Url) -> String {
    let final_host = final_url
        .host_str()
        .unwrap_or_default()
        .to_ascii_lowercase();
    for idx in page.elements("link") {
        let is_canonical = page.attr(idx, "rel").is_some_and(|rel| {
            rel.split_ascii_whitespace()
                .any(|r| r.eq_ignore_ascii_case("canonical"))
        });
        if !is_canonical {
            continue;
        }
        if let Some(href) = page.attr(idx, "href")
            && let Ok(joined) = final_url.join(href.trim())
            && matches!(joined.scheme(), "http" | "https")
            && let Some(canon_host) = joined.host_str()
            && canon_host.eq_ignore_ascii_case(&final_host)
        {
            return sanitize_bookmark_text(
                &canon_host.to_ascii_lowercase(),
                BOOKMARK_DOMAIN_MAX_CHARS,
            );
        }
    }
    sanitize_bookmark_text(&final_host, BOOKMARK_DOMAIN_MAX_CHARS)
}

fn map_unfurl_failure(err: UnfurlFailure) -> AppError {
    match err {
        UnfurlFailure::Refused(msg) => {
            AppError::bad_request(msg).with_reason(Reason::BookmarkUrlRefused)
        }
        UnfurlFailure::Fetch(msg) => AppError::new(ErrorKind::UnprocessableEntity, msg)
            .with_reason(Reason::BookmarkFetchFailed),
    }
}

/// Whether the caller is a full workspace member or a container-only guest.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CallerStanding {
    /// Full workspace member (`works_there() == true`).
    WorkspaceMember,
    /// Guest with access only to explicitly invited containers.
    ContainerGuest,
}

impl App {
    /// Unfurls `req.url` into sanitized [`UnfurledBookmark`] metadata after enforcing
    /// container permissions, 0% Diary / Personal Space egress, per-user rate limits, and
    /// SSRF checks across every redirect hop.
    pub(crate) async fn unfurl_bookmark(
        &self,
        org_kind: OrgKind,
        standing: CallerStanding,
        user_id: &str,
        req: &UnfurlBookmarkRequest,
    ) -> Result<UnfurledBookmark, AppError> {
        if let Some(container_id) = req
            .container_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let reached = self.reach(user_id, container_id).await?;
            let container = reached.require(
                ContainerPermission::ManageCards,
                "access denied to edit container",
            )?;
            if container.kind == ContainerKind::Diary {
                return Err(AppError::forbidden(
                    "external bookmark unfurling is disabled in diaries",
                )
                .with_reason(Reason::BookmarkEgressDisabled));
            }
        } else if standing == CallerStanding::ContainerGuest {
            return Err(AppError::forbidden(
                "guests must specify an editable containerId to unfurl bookmarks",
            ));
        }
        if org_kind == OrgKind::Personal {
            return Err(AppError::forbidden(
                "external bookmark unfurling is disabled in personal spaces",
            )
            .with_reason(Reason::BookmarkEgressDisabled));
        }
        let client = &self.inner.bookmarks;
        let url = parse_and_validate_url(&req.url, client.addresses).map_err(map_unfurl_failure)?;
        client
            .allowances
            .take(user_id, tokio::time::Instant::now())
            .map_err(AppError::rate_limited)?;
        let fetched = client.fetch_html(url).await.map_err(map_unfurl_failure)?;
        tokio::task::spawn_blocking(move || extract_metadata(&fetched))
            .await
            .map_err(|error| {
                tracing::error!(%error, "the bookmark HTML parser did not finish");
                AppError::internal("bookmark HTML parser panicked")
            })
    }
}

#[cfg(test)]
mod tests;
