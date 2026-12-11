//! The ingest of a paper by its DOI or arXiv identifier, as the owner's one item of the
//! work it names ([`RemotePaper`]). The item is looked for first, so that one shared in
//! another workspace is refused before the file is fetched, then found and written again
//! under the turns of the work's names: of two ingests of one work at once, the second
//! writes over what the first wrote, or is refused, and never moves an item from one
//! workspace to another. A file the refused one published is taken back to the trash.

use fvoci_model::dav::DavWriteGuard;
use fvoci_model::dav::library_item::{LibraryItem, LibraryVisibility, UpsertLibraryItem};
use fvoci_model::paper::{PaperIdentifier, PaperVisibilityKind};
use fvoci_model::{Capability, OrgKind};
use fvoci_store::library_items::{RemotePaper, RemotePaperMatch, RemotePaperWrite};

use super::parse::ResolvedRemotePaper;
use super::{PublishedPdf, resolve_identifier_metadata};
use crate::app::App;
use crate::error::AppError;

impl App {
    /// 1-click SSRF-allowlisted DOI / arXiv ingestion gated by `can_ingest_doi_arxiv`.
    /// Never makes outbound requests from a Personal Space (`OrgKind::Personal`).
    pub(crate) async fn ingest_remote_paper(
        &self,
        caller_id: &str,
        workspace_id: &str,
        org_kind: OrgKind,
        raw_identifier: &str,
        visibility: PaperVisibilityKind,
    ) -> Result<(LibraryItem, bool), AppError> {
        if org_kind == OrgKind::Personal {
            return Err(AppError::not_found("workspace"));
        }
        let entitlements = self.entitlements().await?;
        if !entitlements.can_ingest_doi_arxiv {
            return Err(AppError::plan_limit(Capability::CanIngestDoiArxiv));
        }
        let ident = PaperIdentifier::parse(raw_identifier)
            .map_err(|e| AppError::bad_request(e.to_string()))?;
        let cfg = self.paper_remote_config();
        let client = self.paper_http_client(&cfg)?;
        let mut meta = resolve_identifier_metadata(&client, &cfg, &ident).await?;
        let mut dois: Vec<String> = meta.doi.iter().cloned().collect();
        if let PaperIdentifier::Arxiv(id) = &ident {
            // The DOI arXiv gave the paper names it too, and is its DOI if it has no other.
            dois.push(id.canonical_doi());
            meta.doi = dois.first().cloned();
        }
        let seed = ident.canonical_seed();
        let paper = RemotePaper {
            owner_id: caller_id,
            workspace_id,
            dois: &dois,
            seed: &seed,
        };
        let found = self.store().find_remote_paper(paper).await?;
        if found.in_another_workspace(workspace_id) {
            return Err(in_another_workspace());
        }
        #[cfg(feature = "test-util")]
        self.paper_ingest_paused(workspace_id).await;
        let pdf = match meta.oa_pdf_url.as_deref() {
            Some(pdf_url) => self
                .stream_oa_pdf_into_dav(
                    &client,
                    &cfg,
                    pdf_url,
                    caller_id,
                    workspace_id,
                    visibility,
                    &found.item_key,
                    &meta.citekey,
                )
                .await
                .unwrap_or_else(|err| {
                    tracing::warn!(%err, pdf_url, "OA PDF download skipped; keeping metadata");
                    None
                }),
            None => None,
        };
        let pdf_queued = pdf.is_some();
        let item = self
            .write_ingested_paper(paper, visibility, pdf, meta)
            .await?;
        Ok((item, pdf_queued))
    }

    /// Writes the item of `meta` over the work's item, found again under the turns of its
    /// names, then shares or unshares it if it has a file and `pdf` is none, as its file
    /// moves with it. Refused if the item is shared in another workspace or was changed
    /// meanwhile: the file `pdf` this ingest published is then taken back.
    async fn write_ingested_paper(
        &self,
        paper: RemotePaper<'_>,
        visibility: PaperVisibilityKind,
        pdf: Option<PublishedPdf>,
        meta: ResolvedRemotePaper,
    ) -> Result<LibraryItem, AppError> {
        let target = match visibility {
            PaperVisibilityKind::Owner => LibraryVisibility::Owner,
            PaperVisibilityKind::Workspace => {
                LibraryVisibility::Workspace(paper.workspace_id.to_owned())
            }
        };
        let pdf_node = pdf.as_ref().map(|p| p.node_id.clone());
        let written = self
            .store()
            .write_remote_paper(paper, |found| {
                remote_item(paper.owner_id, found, &target, pdf_node, meta)
            })
            .await;
        let refusal = match written {
            Ok(RemotePaperWrite::Written(written)) => {
                let new_file = pdf.as_ref().map(|p| p.node_id.as_str());
                if !moves_with_file(written.before.as_ref(), new_file, &target) {
                    return Ok(written.item);
                }
                return self
                    .transition_reingested_visibility(
                        paper.owner_id,
                        paper.workspace_id,
                        visibility,
                        written.item,
                    )
                    .await;
            }
            Ok(RemotePaperWrite::InAnotherWorkspace) => in_another_workspace(),
            Ok(RemotePaperWrite::Changed) => {
                AppError::conflict("the paper's item changed while it was fetched; try again")
            }
            Err(err) => err.into(),
        };
        if let Some(pdf) = pdf.filter(|p| p.created) {
            self.withdraw_pdf(paper.owner_id, &pdf.node_id).await;
        }
        Err(refusal)
    }

    async fn transition_reingested_visibility(
        &self,
        caller_id: &str,
        workspace_id: &str,
        visibility: PaperVisibilityKind,
        item: LibraryItem,
    ) -> Result<LibraryItem, AppError> {
        let limits = self.file_limits().await?;
        let moved = self
            .store()
            .batch_set_library_visibility(
                caller_id,
                workspace_id,
                &[(item.library_id, item.item_key.clone())],
                visibility,
                limits.max_storage_bytes,
            )
            .await?;
        for path in &moved.zeroed_blob_paths {
            let _ = self.remove_doomed_now(path).await;
        }
        Ok(moved
            .updated
            .into_iter()
            .next()
            .map_or(item, |updated| updated.item))
    }

    /// Takes the file a refused ingest published to the trash: it is no item's.
    async fn withdraw_pdf(&self, caller_id: &str, node_id: &str) {
        let guard = DavWriteGuard {
            user_id: caller_id,
            tokens: &[],
            targets: &[],
            now: crate::auth::now_millis(),
        };
        if let Err(err) = self.delete_dav_node(node_id, caller_id, &guard).await {
            tracing::warn!(?err, node_id, "the file of a refused paper ingest stays");
        }
    }
}

/// The 409 of a paper whose item is shared in another workspace: it is in one at most.
fn in_another_workspace() -> AppError {
    AppError::conflict("the paper is in another workspace")
}

/// Whether the item `before` takes the place `target` by a share or an unshare, which
/// moves its file with it, rather than by the write: it has a file, and the ingest no
/// `new_file`.
fn moves_with_file(
    before: Option<&LibraryItem>,
    new_file: Option<&str>,
    target: &LibraryVisibility,
) -> bool {
    new_file.is_none() && before.is_some_and(|e| e.dav_node_id.is_some() && e.visibility != *target)
}

/// The item of `meta` written over `found`: what `meta` lacks is kept from the item, its
/// citekey always (the one its citations name; `meta`'s is offered only to an item that
/// has none), and its place too if it [`moves_with_file`].
fn remote_item(
    owner_id: &str,
    found: &RemotePaperMatch,
    target: &LibraryVisibility,
    pdf_node: Option<String>,
    meta: ResolvedRemotePaper,
) -> UpsertLibraryItem {
    let prev = found.item.as_ref();
    let visibility = match prev {
        Some(prev) if moves_with_file(Some(prev), pdf_node.as_deref(), target) => {
            prev.visibility.clone()
        }
        _ => target.clone(),
    };
    UpsertLibraryItem {
        owner_id: owner_id.to_owned(),
        library_id: found.library_id,
        item_key: found.item_key.clone(),
        visibility,
        title: meta.title.or_else(|| prev.and_then(|p| p.title.clone())),
        authors: meta
            .authors
            .or_else(|| prev.and_then(|p| p.authors.clone())),
        year: meta.year.or(prev.and_then(|p| p.year)),
        doi: meta.doi.or_else(|| prev.and_then(|p| p.doi.clone())),
        venue: meta.venue.or_else(|| prev.and_then(|p| p.venue.clone())),
        citekey: prev.and_then(|p| p.citekey.clone()).or(Some(meta.citekey)),
        dav_node_id: pdf_node.or_else(|| prev.and_then(|p| p.dav_node_id.clone())),
    }
}
