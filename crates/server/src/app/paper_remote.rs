//! 1-click SSRF-allowlisted `DOI` / `arXiv` ingestion (`paper_remote`).
//!
//! Enforces `Entitlements.can_ingest_doi_arxiv` (`403 plan_limit`), validates every
//! outbound URL and every manual redirect hop against a closed HTTPS host allowlist
//! (`api.crossref.org`, `export.arxiv.org`, `arxiv.org`) plus `#227` [`egress::check_target`]
//! and DNS-pinned [`egress::guarded_client`], and streams any Open-Access PDF directly into
//! [`StreamingBlobSink`] -> WebDAV -> `library_ingest_jobs`.

mod hooks;
mod ingest;
mod parse;

use std::time::Duration;

use futures_util::StreamExt as _;
use fvoci_model::CleanFilename;
use fvoci_model::dav::library_item::ZoteroItemKey;
use fvoci_model::dav::{DavWriteGuard, is_finder_metadata_chatter};
use fvoci_model::paper::{PaperIdentifier, PaperVisibilityKind};
use reqwest::Url;

#[cfg(feature = "test-util")]
pub(crate) use self::hooks::RemoteTests;
pub use self::parse::validate_remote_paper_url;
use self::parse::{
    PaperRemoteConfig, ResolvedRemotePaper, parse_arxiv_atom, parse_crossref_json,
    percent_encode_doi,
};
use super::App;
use super::blob_sink::{BlobCapture, DavPutTarget, StreamingBlobSink};
use crate::egress::{self, Addresses};
use crate::error::AppError;

/// Closed production HTTPS allowlist for remote paper metadata and Open-Access PDF fetches.
pub const PAPER_REMOTE_ALLOWED_HOSTS: [&str; 3] =
    ["api.crossref.org", "export.arxiv.org", "arxiv.org"];

const METADATA_TIMEOUT: Duration = Duration::from_secs(15);
const PDF_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_METADATA_BYTES: usize = 1024 * 1024;
const MAX_PDF_BYTES: u64 = 128 * 1024 * 1024;
const MAX_REDIRECTS: usize = 3;
const USER_AGENT: &str = "fvoci-paper-rag/1.0 (+https://fvoci.dev)";

/// Test-only override pointing Crossref/arXiv endpoints at a local mock HTTP server.
#[cfg(feature = "test-util")]
#[derive(Debug, Clone)]
pub struct PaperRemoteOverride {
    /// Base URL for Crossref (`/works/{doi}`).
    pub crossref_base: String,
    /// Base URL for arXiv Atom API (`/api/query?id_list={id}`).
    pub arxiv_api_base: String,
    /// Base URL for arXiv PDF downloads (`/pdf/{id}.pdf`).
    pub arxiv_pdf_base: String,
    /// Allowed hostnames (e.g. `["127.0.0.1"]` for local mock tests).
    pub allowed_hosts: Vec<String>,
    /// Egress address policy (`Addresses::Any` for loopback mocks, `PublicOnly` for SSRF tests).
    pub addresses: Addresses,
}

/// Builds a reusable DNS-pinned HTTP client for outbound DOI/arXiv requests.
pub(crate) fn build_paper_http_client(addresses: Addresses) -> anyhow::Result<reqwest::Client> {
    egress::guarded_client(addresses)
        .connect_timeout(Duration::from_secs(5))
        .user_agent(USER_AGENT)
        .build()
        .map_err(|e| anyhow::anyhow!("build paper HTTP client: {e}"))
}

/// Executes a bounded GET request with manual redirect handling (up to [`MAX_REDIRECTS`]),
/// re-validating EVERY hop against [`validate_remote_paper_url`] and reusing the cached
/// DNS-pinned `reqwest::Client` (`P3-2`).
pub(crate) async fn fetch_allowlisted(
    client: &reqwest::Client,
    cfg: &PaperRemoteConfig,
    initial_url: &str,
    timeout: Duration,
) -> Result<reqwest::Response, AppError> {
    let mut current =
        Url::parse(initial_url).map_err(|_| AppError::bad_request("invalid remote paper URL"))?;
    for hop in 0..=MAX_REDIRECTS {
        validate_remote_paper_url(&current, &cfg.allowed_hosts, cfg.addresses)?;
        let resp = client
            .get(current.clone())
            .timeout(timeout)
            .send()
            .await
            .map_err(|e| {
                if egress::is_refused_address(&e) {
                    AppError::bad_request("outbound target resolved to a disallowed IP address")
                } else {
                    AppError::bad_request(format_args!("remote paper request failed: {e}"))
                }
            })?;
        if resp.status().is_redirection() {
            if hop == MAX_REDIRECTS {
                return Err(AppError::bad_request("too many redirects from paper host"));
            }
            let loc = resp
                .headers()
                .get("location")
                .and_then(|v| v.to_str().ok())
                .ok_or_else(|| AppError::bad_request("redirect missing Location header"))?;
            current = current
                .join(loc)
                .map_err(|_| AppError::bad_request("invalid redirect Location URL"))?;
            continue;
        }
        if !resp.status().is_success() {
            return Err(AppError::bad_request(format_args!(
                "remote paper host returned HTTP {}",
                resp.status().as_u16()
            )));
        }
        return Ok(resp);
    }
    Err(AppError::bad_request("too many redirects from paper host"))
}

async fn read_metadata_bounded(resp: reqwest::Response) -> Result<Vec<u8>, AppError> {
    let mut stream = resp.bytes_stream();
    let mut buf = Vec::new();
    while let Some(chunk) = stream.next().await {
        let bytes = chunk.map_err(|e| AppError::bad_request(format_args!("read response: {e}")))?;
        if buf.len().saturating_add(bytes.len()) > MAX_METADATA_BYTES {
            return Err(AppError::bad_request("metadata response exceeded 1 MiB"));
        }
        buf.extend_from_slice(&bytes);
    }
    Ok(buf)
}

async fn resolve_identifier_metadata(
    client: &reqwest::Client,
    cfg: &PaperRemoteConfig,
    ident: &PaperIdentifier,
) -> Result<ResolvedRemotePaper, AppError> {
    match ident {
        PaperIdentifier::Doi(doi) => {
            let encoded = percent_encode_doi(doi.as_str());
            let url = format!(
                "{}/works/{encoded}",
                cfg.crossref_base.trim_end_matches('/')
            );
            let resp = fetch_allowlisted(client, cfg, &url, METADATA_TIMEOUT).await?;
            let bytes = read_metadata_bounded(resp).await?;
            parse_crossref_json(&bytes, doi.as_str(), cfg)
        }
        PaperIdentifier::Arxiv(arxiv) => {
            let url = format!(
                "{}/api/query?id_list={}",
                cfg.arxiv_api_base.trim_end_matches('/'),
                arxiv.as_str()
            );
            let resp = fetch_allowlisted(client, cfg, &url, METADATA_TIMEOUT).await?;
            let bytes = read_metadata_bounded(resp).await?;
            parse_arxiv_atom(&bytes, arxiv.as_str(), cfg)
        }
    }
}

/// A file an ingest published: its node, and whether it was new there or replaced one.
pub(super) struct PublishedPdf {
    pub(super) node_id: String,
    pub(super) created: bool,
}

impl App {
    fn paper_http_client(&self, cfg: &PaperRemoteConfig) -> Result<reqwest::Client, AppError> {
        if cfg.addresses == Addresses::PublicOnly {
            return Ok(self.inner.paper_http.clone());
        }
        build_paper_http_client(cfg.addresses).map_err(|e| AppError::internal(format_args!("{e}")))
    }

    #[expect(clippy::too_many_arguments, reason = "the parts of a remote fetch")]
    async fn stream_oa_pdf_into_dav(
        &self,
        client: &reqwest::Client,
        cfg: &PaperRemoteConfig,
        pdf_url: &str,
        caller_id: &str,
        workspace_id: &str,
        visibility: PaperVisibilityKind,
        item_key: &ZoteroItemKey,
        citekey: &str,
    ) -> Result<Option<PublishedPdf>, AppError> {
        let resp = fetch_allowlisted(client, cfg, pdf_url, PDF_TIMEOUT).await?;
        let parent_id = self
            .ensure_ingest_dav_folder(caller_id, workspace_id, visibility)
            .await?;
        let raw_name = format!("{}-{citekey}.pdf", item_key.as_str());
        let clean_name = CleanFilename::parse(&raw_name).map_or_else(
            |_| format!("{}.pdf", item_key.as_str()),
            |c| c.as_str().to_owned(),
        );
        if is_finder_metadata_chatter(&clean_name) {
            return Ok(None);
        }

        let mut sink = StreamingBlobSink::begin(self.clone(), None, BlobCapture::Disabled).await?;
        let mut stream = resp.bytes_stream();
        let mut total = 0_u64;
        let mut head = Vec::with_capacity(8);
        while let Some(chunk) = stream.next().await {
            let bytes = match chunk {
                Ok(b) => b,
                Err(err) => {
                    sink.abort().await;
                    return Err(AppError::bad_request(format_args!("stream OA PDF: {err}")));
                }
            };
            if head.len() < 8 {
                let take = (8 - head.len()).min(bytes.len());
                head.extend_from_slice(&bytes[..take]);
            }
            total = total.saturating_add(u64::try_from(bytes.len()).unwrap_or(u64::MAX));
            if total > MAX_PDF_BYTES {
                sink.abort().await;
                return Err(AppError::bad_request("OA PDF exceeded 128 MiB limit"));
            }
            if let Err(err) = sink.write(&bytes).await {
                sink.abort().await;
                return Err(err);
            }
        }
        if total == 0 || !crate::file_text::is_pdf_prefix(&head) {
            sink.abort().await;
            return Ok(None);
        }
        let guard = DavWriteGuard {
            user_id: caller_id,
            tokens: &[],
            targets: &[],
            now: crate::auth::now_millis(),
        };
        let put = sink
            .finish_dav(DavPutTarget {
                parent_id: &parent_id,
                name: &clean_name,
                content_type: "application/pdf",
                actor_id: caller_id,
                mtime: None,
                guard,
            })
            .await
            .map_err(|e| match e {
                crate::app::dav::DavWriteError::Failed(app_err) => app_err,
                crate::app::dav::DavWriteError::Refused(_) => {
                    AppError::bad_request("DAV target is locked")
                }
            })?;
        Ok(Some(PublishedPdf {
            node_id: put.node.id,
            created: put.created,
        }))
    }

    async fn ensure_ingest_dav_folder(
        &self,
        caller_id: &str,
        workspace_id: &str,
        visibility: PaperVisibilityKind,
    ) -> Result<String, AppError> {
        let (root, folder) = match visibility {
            PaperVisibilityKind::Owner => (
                self.store().ensure_personal_root(caller_id).await?,
                "Library",
            ),
            PaperVisibilityKind::Workspace => (
                self.store()
                    .ensure_workspace_root(workspace_id, caller_id)
                    .await?,
                "Shared Library",
            ),
        };
        let lookup = self.store().resolve_dav_path(&root.id, &[folder]).await?;
        if let Some(dir) = lookup.target {
            return Ok(dir.id);
        }
        let guard = DavWriteGuard {
            user_id: caller_id,
            tokens: &[],
            targets: &[],
            now: crate::auth::now_millis(),
        };
        if let Ok(dir) = self
            .store()
            .create_dav_collection(&root.id, folder, caller_id, None, &[], &guard)
            .await
        {
            Ok(dir.id)
        } else {
            let again = self.store().resolve_dav_path(&root.id, &[folder]).await?;
            again
                .target
                .map(|d| d.id)
                .ok_or_else(|| AppError::internal("unable to ensure library DAV folder"))
        }
    }
}
