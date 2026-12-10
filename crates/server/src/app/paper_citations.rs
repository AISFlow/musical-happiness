//! Wave 25B `.bib`/`.ris` batch import, card/wiki citation management, and
//! permission-filtered Lab Citation Backlinks.

use fvoci_model::dav::library_item::{ZoteroItemKey, ZoteroLibraryId};
use fvoci_model::paper::{
    BibliographyFormat, CreateCitationRequest, ImportBibliographyResponse, PaperBacklinksResponse,
    PaperCitationView, PaperVisibilityKind,
};
use fvoci_model::{WorkspaceRole, is_id};
use fvoci_store::paper::NewPaperCitation;

use super::App;
use super::import::bibliography::read_bibliography;
use super::paper_library::{LibraryItemLocator, PaperReader, require_non_guest, to_item_view};
use crate::error::AppError;

impl App {
    /// Imports `.bib` (BibTeX), `.ris`, EndNote `.enw` (`<= 2 MiB`) or EndNote XML
    /// (`<= 16 MiB`) bibliographic records (`<= 1,000` entries, zero external network
    /// calls) atomically in one transaction, deduplicating per owner by DOI or citekey
    /// without overwriting existing fields with `None`.
    ///
    /// # Errors
    ///
    /// Returns `400` on invalid/oversized bibliography, `404` for workspace guests.
    pub async fn import_bibliography(
        &self,
        reader: PaperReader<'_>,
        bytes: Vec<u8>,
        format: Option<BibliographyFormat>,
        visibility: PaperVisibilityKind,
    ) -> Result<ImportBibliographyResponse, AppError> {
        require_non_guest(reader)?;
        let entries = tokio::task::spawn_blocking(move || read_bibliography(&bytes, format))
            .await
            .map_err(|e| AppError::internal(format_args!("bibliography parse task failed: {e}")))??
            .entries;
        let batch = self
            .store()
            .batch_import_bibliography_items(
                reader.user_id,
                reader.workspace_id,
                visibility,
                &entries,
            )
            .await?;
        let items = batch
            .items
            .into_iter()
            .map(|row| to_item_view(row, reader.user_id, 0))
            .collect();
        Ok(ImportBibliographyResponse {
            imported: batch.imported,
            updated: batch.updated,
            skipped: batch.skipped.saturating_add(batch.left_shared),
            items,
        })
    }

    /// Returns permission-filtered Lab Citation Backlinks for a visible paper or DAV file.
    ///
    /// # Errors
    ///
    /// Returns `400` on missing/invalid identifier or `404` if invisible or caller is a guest.
    pub async fn list_paper_backlinks(
        &self,
        reader: PaperReader<'_>,
        locator: LibraryItemLocator<'_>,
    ) -> Result<PaperBacklinksResponse, AppError> {
        require_non_guest(reader)?;
        let readable = self.readable_citation_container_ids(reader).await?;
        let backlinks = match (locator.item_key, locator.dav_node_id) {
            (Some(raw_key), _) => {
                let row = self
                    .resolve_visible_library_item(
                        reader,
                        raw_key,
                        locator.owner_id,
                        locator.library_id,
                    )
                    .await?;
                let manual = self
                    .store()
                    .list_paper_backlinks(
                        Some((&row.item.owner_id, row.item.library_id, &row.item.item_key)),
                        row.item.dav_node_id.as_deref(),
                        &readable,
                    )
                    .await?;
                self.with_inline_backlinks(reader, &row, &readable, manual)
                    .await?
            }
            (None, Some(nid)) => {
                let _ = self
                    .store()
                    .get_visible_library_dav_node(reader.user_id, reader.workspace_id, nid)
                    .await?
                    .ok_or_else(|| AppError::not_found("library_file"))?;
                self.store()
                    .list_paper_backlinks(None, Some(nid), &readable)
                    .await?
            }
            (None, None) => {
                return Err(AppError::bad_request(
                    "either itemKey or davNodeId must be provided",
                ));
            }
        };
        Ok(PaperBacklinksResponse { backlinks })
    }

    /// Lists citations attached to a board card or wiki page.
    ///
    /// # Errors
    ///
    /// Returns store errors on failure.
    pub async fn list_block_citations(
        &self,
        reader: PaperReader<'_>,
        container_id: &str,
        block_id: &str,
    ) -> Result<Vec<PaperCitationView>, AppError> {
        Ok(self
            .store()
            .list_citations_for_block(
                reader.user_id,
                reader.workspace_id,
                container_id,
                block_id,
                reader.role,
            )
            .await?)
    }

    /// Attaches a citation to a board card or wiki page (never a diary).
    ///
    /// # Errors
    ///
    /// Returns `400` on invalid input/diary, `404` if target or paper is missing/invisible.
    pub async fn create_block_citation(
        &self,
        reader: PaperReader<'_>,
        container_id: &str,
        block_id: &str,
        req: &CreateCitationRequest,
    ) -> Result<PaperCitationView, AppError> {
        let is_guest = reader.role == WorkspaceRole::Guest;
        let parsed_item = match req.item_key.as_deref() {
            Some(raw_key) => {
                let key = ZoteroItemKey::parse(raw_key)
                    .map_err(|e| AppError::bad_request(format_args!("invalid itemKey: {e}")))?;
                let req_owner = req.owner_id.as_deref().filter(|s| !s.is_empty());
                if let Some(oid) = req_owner
                    && !is_id(oid)
                {
                    return Err(
                        AppError::bad_request("ownerId must be a UUID").with_field("ownerId")
                    );
                }
                let req_lib: Option<ZoteroLibraryId> = req
                    .library_id
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .map(|raw| {
                        raw.parse::<ZoteroLibraryId>().map_err(|e| {
                            AppError::bad_request(format_args!("invalid libraryId: {e}"))
                        })
                    })
                    .transpose()?;
                let (owner, lib_id) = if is_guest {
                    if let Some(oid) = req_owner
                        && oid != reader.user_id
                    {
                        return Err(AppError::not_found("library_item"));
                    }
                    let lib = match req_lib {
                        Some(l) => l,
                        None => self
                            .store()
                            .find_owner_library_item_by_key(reader.user_id, &key)
                            .await?
                            .map_or(ZoteroLibraryId::User(1), |it| it.library_id),
                    };
                    (reader.user_id.to_owned(), lib)
                } else if let Some(oid) = req_owner {
                    (oid.to_owned(), req_lib.unwrap_or(ZoteroLibraryId::User(1)))
                } else {
                    let row = self
                        .store()
                        .find_visible_library_item_by_key(
                            reader.user_id,
                            reader.workspace_id,
                            req_lib,
                            &key,
                        )
                        .await?
                        .ok_or_else(|| AppError::not_found("library_item"))?;
                    (row.item.owner_id, row.item.library_id)
                };
                Some((owner, lib_id, key))
            }
            None => None,
        };
        let item_ref = parsed_item
            .as_ref()
            .map(|(owner, lib, key)| (owner.as_str(), *lib, key));
        Ok(self
            .store()
            .create_paper_citation(&NewPaperCitation {
                container_id,
                block_id,
                item_ref,
                dav_node_id: req.dav_node_id.as_deref(),
                page_number: req.page,
                quote: req.quote.as_deref(),
                actor_id: reader.user_id,
                workspace_id: reader.workspace_id,
                actor_role: reader.role,
            })
            .await?)
    }

    /// Deletes a citation from a board card or wiki page.
    ///
    /// # Errors
    ///
    /// Returns `404` if not found or store errors.
    pub async fn delete_block_citation(
        &self,
        container_id: &str,
        block_id: &str,
        citation_id: &str,
    ) -> Result<(), AppError> {
        if self
            .store()
            .delete_paper_citation(container_id, block_id, citation_id)
            .await?
        {
            Ok(())
        } else {
            Err(AppError::not_found("paper_citation"))
        }
    }
}
