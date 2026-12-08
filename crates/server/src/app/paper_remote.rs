//! 1-click SSRF-allowlisted `DOI` / `arXiv` ingestion (`paper_remote`).
//!
//! Enforces `Entitlements.can_ingest_doi_arxiv` (`403 plan_limit`), validates every
//! outbound URL and every manual redirect hop against a closed HTTPS host allowlist
//! (`api.crossref.org`, `export.arxiv.org`, `arxiv.org`) plus `#227` [`egress::check_target`]
//! and DNS-pinned [`egress::guarded_client`], and streams any Open-Access PDF directly into
//! [`StreamingBlobSink`] -> WebDAV -> `library_ingest_jobs`.

mod parse;

use std::time::Duration;

use futures_util::StreamExt as _;
use fvoci_model::dav::library_item::{LibraryVisibility, UpsertLibraryItem, ZoteroLibraryId};
use fvoci_model::dav::{DavWriteGuard, is_finder_metadata_chatter};
use fvoci_model::paper::{PaperIdentifier, PaperVisibilityKind, deterministic_item_key};
use fvoci_model::{Capability, CleanFilename};
use reqwest::Url;

use self::parse::{ResolvedRemotePaper, parse_arxiv_atom, parse_crossref_json, percent_encode_doi};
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

/// Production or test-override endpoint configuration for remote DOI/arXiv fetches.
#[derive(Debug, Clone)]
pub(crate) struct PaperRemoteConfig {
    pub(crate) crossref_base: String,
    pub(crate) arxiv_api_base: String,
    pub(crate) arxiv_pdf_base: String,
    pub(crate) allowed_hosts: Vec<String>,
    pub(crate) addresses: Addresses,
}

impl Default for PaperRemoteConfig {
    fn default() -> Self {
        Self {
            crossref_base: "https://api.crossref.org".to_owned(),
            arxiv_api_base: "https://export.arxiv.org".to_owned(),
            arxiv_pdf_base: "https://arxiv.org".to_owned(),
            allowed_hosts: PAPER_REMOTE_ALLOWED_HOSTS
                .iter()
                .map(|h| (*h).to_owned())
                .collect(),
            addresses: Addresses::PublicOnly,
        }
    }
}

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

/// Validates `url` against `#227` [`egress::check_target`] AND the closed host allowlist.
///
/// # Errors
///
/// Returns `AppError::bad_request` explaining the SSRF refusal.
pub fn validate_remote_paper_url(
    url: &Url,
    allowed_hosts: &[String],
    addresses: Addresses,
) -> Result<(), AppError> {
    egress::check_target(url, addresses)
        .map_err(|why| AppError::bad_request(format_args!("outbound target refused: {why}")))?;
    let host = url
        .host_str()
        .map_or_default(|h| h.trim_end_matches('.').to_ascii_lowercase());
    if !allowed_hosts.iter().any(|allowed| allowed == &host) {
        return Err(AppError::bad_request(format_args!(
            "outbound host {host:?} is outside the DOI/arXiv allowlist"
        )));
    }
    Ok(())
}

/// Executes a bounded GET request with manual redirect handling (up to [`MAX_REDIRECTS`]),
/// re-validating EVERY hop against [`validate_remote_paper_url`] and using DNS-pinned
/// [`egress::guarded_client`].
pub(crate) async fn fetch_allowlisted(
    cfg: &PaperRemoteConfig,
    initial_url: &str,
    timeout: Duration,
) -> Result<reqwest::Response, AppError> {
    let client = egress::guarded_client(cfg.addresses)
        .timeout(timeout)
        .connect_timeout(Duration::from_secs(5))
        .user_agent(USER_AGENT)
        .build()
        .map_err(|e| AppError::internal(format_args!("build paper HTTP client: {e}")))?;

    let mut current =
        Url::parse(initial_url).map_err(|_| AppError::bad_request("invalid remote paper URL"))?;
    for hop in 0..=MAX_REDIRECTS {
        validate_remote_paper_url(&current, &cfg.allowed_hosts, cfg.addresses)?;
        let resp = client.get(current.clone()).send().await.map_err(|e| {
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
            let resp = fetch_allowlisted(cfg, &url, METADATA_TIMEOUT).await?;
            let bytes = read_metadata_bounded(resp).await?;
            parse_crossref_json(&bytes, doi.as_str(), cfg)
        }
        PaperIdentifier::Arxiv(arxiv) => {
            let url = format!(
                "{}/api/query?id_list={}",
                cfg.arxiv_api_base.trim_end_matches('/'),
                arxiv.as_str()
            );
            let resp = fetch_allowlisted(cfg, &url, METADATA_TIMEOUT).await?;
            let bytes = read_metadata_bounded(resp).await?;
            parse_arxiv_atom(&bytes, arxiv.as_str(), cfg)
        }
    }
}

impl App {
    pub(crate) fn paper_remote_config(&self) -> PaperRemoteConfig {
        #[cfg(feature = "test-util")]
        if let Some(ov) = self
            .inner
            .paper_remote_override
            .lock()
            .expect("paper remote override lock poisoned")
            .clone()
        {
            return PaperRemoteConfig {
                crossref_base: ov.crossref_base,
                arxiv_api_base: ov.arxiv_api_base,
                arxiv_pdf_base: ov.arxiv_pdf_base,
                allowed_hosts: ov.allowed_hosts,
                addresses: ov.addresses,
            };
        }
        PaperRemoteConfig::default()
    }

    /// Overrides the remote DOI/arXiv endpoints in integration tests (`test-util` only).
    ///
    /// # Panics
    ///
    /// Panics if the override mutex is poisoned.
    #[cfg(feature = "test-util")]
    pub fn set_paper_remote_override(&self, ov: Option<PaperRemoteOverride>) {
        *self
            .inner
            .paper_remote_override
            .lock()
            .expect("paper remote override lock poisoned") = ov;
    }

    /// 1-click SSRF-allowlisted DOI / arXiv ingestion gated by `can_ingest_doi_arxiv`.
    pub(crate) async fn ingest_remote_paper(
        &self,
        caller_id: &str,
        workspace_id: &str,
        raw_identifier: &str,
        visibility: PaperVisibilityKind,
    ) -> Result<(fvoci_model::dav::library_item::LibraryItem, bool), AppError> {
        let entitlements = self.entitlements().await?;
        if !entitlements.can_ingest_doi_arxiv {
            return Err(AppError::plan_limit(Capability::CanIngestDoiArxiv));
        }
        let ident = PaperIdentifier::parse(raw_identifier)
            .map_err(|e| AppError::bad_request(e.to_string()))?;
        let cfg = self.paper_remote_config();
        let meta = resolve_identifier_metadata(&cfg, &ident).await?;
        let existing = self
            .store()
            .find_owner_library_item_by_doi_or_citekey(
                caller_id,
                meta.doi.as_deref(),
                Some(&meta.citekey),
            )
            .await?;
        let item_key = existing.as_ref().map_or_else(
            || deterministic_item_key(&ident.canonical_seed()),
            |e| e.item_key.clone(),
        );
        let (dav_node_id, pdf_queued) = match meta.oa_pdf_url.as_deref() {
            Some(pdf_url) => match self
                .stream_oa_pdf_into_dav(
                    &cfg,
                    pdf_url,
                    caller_id,
                    workspace_id,
                    visibility,
                    &meta.citekey,
                )
                .await
            {
                Ok(Some(node_id)) => (Some(node_id), true),
                Ok(None) => (existing.as_ref().and_then(|e| e.dav_node_id.clone()), false),
                Err(err) => {
                    tracing::warn!(%err, pdf_url, "OA PDF download skipped; keeping metadata");
                    (existing.as_ref().and_then(|e| e.dav_node_id.clone()), false)
                }
            },
            None => (existing.as_ref().and_then(|e| e.dav_node_id.clone()), false),
        };
        let vis = match visibility {
            PaperVisibilityKind::Owner => LibraryVisibility::Owner,
            PaperVisibilityKind::Workspace => LibraryVisibility::Workspace(workspace_id.to_owned()),
        };
        let item = self
            .store()
            .upsert_library_item(&UpsertLibraryItem {
                owner_id: caller_id.to_owned(),
                library_id: existing
                    .as_ref()
                    .map_or(ZoteroLibraryId::User(1), |e| e.library_id),
                item_key,
                visibility: vis,
                title: meta.title,
                authors: meta.authors,
                year: meta.year,
                doi: meta.doi,
                venue: meta.venue,
                citekey: Some(meta.citekey),
                dav_node_id,
            })
            .await?;
        Ok((item, pdf_queued))
    }

    async fn stream_oa_pdf_into_dav(
        &self,
        cfg: &PaperRemoteConfig,
        pdf_url: &str,
        caller_id: &str,
        workspace_id: &str,
        visibility: PaperVisibilityKind,
        citekey: &str,
    ) -> Result<Option<String>, AppError> {
        let resp = fetch_allowlisted(cfg, pdf_url, PDF_TIMEOUT).await?;
        let parent_id = self
            .ensure_ingest_dav_folder(caller_id, workspace_id, visibility)
            .await?;
        let raw_name = format!("{citekey}.pdf");
        let clean_name = CleanFilename::parse(&raw_name)
            .map_or_else(|_| "paper.pdf".to_owned(), |c| c.as_str().to_owned());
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
        Ok(Some(put.node.id))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ssrf_allowlist_blocks_non_allowlisted_http_userinfo_and_private_ips() {
        let cfg = PaperRemoteConfig::default();
        for bad in [
            "https://evil.example/works/10.1000/abc",
            "https://api.crossref.org.evil.com/works/10.1000/abc",
            "http://api.crossref.org/works/10.1000/abc",
            "https://user:pass@api.crossref.org/works/10.1000/abc",
            "https://127.0.0.1/pdf/2401.00001.pdf",
            "https://10.0.0.1/pdf/2401.00001.pdf",
            "https://192.168.1.1/pdf/2401.00001.pdf",
            "https://169.254.169.254/latest/meta-data/",
            "https://[::1]/pdf/2401.00001.pdf",
            "ftp://arxiv.org/pdf/2401.00001.pdf",
        ] {
            let url = reqwest::Url::parse(bad).expect("parsable url");
            assert!(
                validate_remote_paper_url(&url, &cfg.allowed_hosts, cfg.addresses).is_err(),
                "must refuse SSRF URL: {bad}"
            );
        }
        for good in [
            "https://api.crossref.org/works/10.48550/arXiv.2401.12345",
            "https://export.arxiv.org/api/query?id_list=2401.12345",
            "https://arxiv.org/pdf/2401.12345.pdf",
        ] {
            let url = reqwest::Url::parse(good).expect("parsable url");
            assert!(
                validate_remote_paper_url(&url, &cfg.allowed_hosts, cfg.addresses).is_ok(),
                "must allow official URL: {good}"
            );
        }
    }
}
