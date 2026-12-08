//! Wave 25B `.bib`/`.ris` batch import, card/wiki citation management, and
//! permission-filtered Lab Citation Backlinks.

use fvoci_model::WorkspaceRole;
use fvoci_model::dav::library_item::{
    LibraryVisibility, UpsertLibraryItem, ZoteroItemKey, ZoteroLibraryId,
};
use fvoci_model::paper::{
    BibliographyFormat, CreateCitationRequest, ImportBibliographyResponse, PaperBacklinksResponse,
    PaperCitationView, PaperVisibilityKind, deterministic_citekey, deterministic_item_key,
    parse_bibliography,
};
use fvoci_store::paper::NewPaperCitation;

use super::App;
use super::paper_library::{PaperReader, to_item_view};
use crate::error::AppError;

impl App {
    /// Imports `.bib` (BibTeX) or `.ris` bibliographic records (`<= 2 MiB`, `<= 1,000`
    /// entries, zero external network calls), deduplicating per owner by DOI or citekey.
    ///
    /// # Errors
    ///
    /// Returns `400` on invalid/oversized bibliography, `403` for guests sharing to workspace.
    pub async fn import_bibliography(
        &self,
        reader: PaperReader<'_>,
        bytes: &[u8],
        format: Option<BibliographyFormat>,
        visibility: PaperVisibilityKind,
    ) -> Result<ImportBibliographyResponse, AppError> {
        if visibility == PaperVisibilityKind::Workspace && reader.role == WorkspaceRole::Guest {
            return Err(AppError::forbidden(
                "guests cannot import directly into a shared workspace",
            ));
        }
        let entries =
            parse_bibliography(bytes, format).map_err(|e| AppError::bad_request(e.to_string()))?;
        let (mut imported, mut updated, mut skipped) = (0_u32, 0_u32, 0_u32);
        let mut views = Vec::new();
        for entry in entries {
            if entry.title.is_none() && entry.doi.is_none() && entry.citekey.is_none() {
                skipped += 1;
                continue;
            }
            let (was_update, view) = self
                .import_one_bib_entry(reader, entry, visibility, views.len())
                .await?;
            if was_update {
                updated += 1;
            } else {
                imported += 1;
            }
            if let Some(v) = view {
                views.push(v);
            }
        }
        Ok(ImportBibliographyResponse {
            imported,
            updated,
            skipped,
            items: views,
        })
    }

    async fn import_one_bib_entry(
        &self,
        reader: PaperReader<'_>,
        entry: fvoci_model::paper::ParsedBibEntry,
        visibility: PaperVisibilityKind,
        current_views: usize,
    ) -> Result<(bool, Option<fvoci_model::paper::LibraryItemView>), AppError> {
        let citekey = entry.citekey.clone().unwrap_or_else(|| {
            deterministic_citekey(
                entry.authors.as_deref(),
                entry.year,
                entry.title.as_deref(),
                entry.doi.as_deref().unwrap_or("paper"),
            )
        });
        let existing = self
            .store()
            .find_owner_library_item_by_doi_or_citekey(
                reader.user_id,
                entry.doi.as_deref(),
                Some(&citekey),
            )
            .await?;
        let was_update = existing.is_some();
        let (item_key, lib_id, existing_dav, existing_vis) = if let Some(prev) = existing {
            (
                prev.item_key,
                prev.library_id,
                prev.dav_node_id,
                Some(prev.visibility),
            )
        } else {
            let seed = entry.doi.as_deref().map_or_else(
                || format!("citekey:{citekey}"),
                |d| format!("doi:{}", d.to_ascii_lowercase()),
            );
            (
                deterministic_item_key(&seed),
                ZoteroLibraryId::User(1),
                None,
                None,
            )
        };
        let target_vis = existing_vis.unwrap_or_else(|| match visibility {
            PaperVisibilityKind::Owner => LibraryVisibility::Owner,
            PaperVisibilityKind::Workspace => {
                LibraryVisibility::Workspace(reader.workspace_id.to_owned())
            }
        });
        let stored = self
            .store()
            .upsert_library_item(&UpsertLibraryItem {
                owner_id: reader.user_id.to_owned(),
                library_id: lib_id,
                item_key,
                visibility: target_vis,
                title: entry.title,
                authors: entry.authors,
                year: entry.year,
                doi: entry.doi,
                venue: entry.venue,
                citekey: Some(citekey),
                dav_node_id: existing_dav,
            })
            .await?;
        let view = if current_views < 50 {
            self.store()
                .get_visible_library_item(
                    reader.user_id,
                    reader.workspace_id,
                    &stored.owner_id,
                    stored.library_id,
                    &stored.item_key,
                )
                .await?
                .map(|row| to_item_view(row, reader.user_id, 0))
        } else {
            None
        };
        Ok((was_update, view))
    }

    /// Returns permission-filtered Lab Citation Backlinks for a visible paper or DAV file.
    ///
    /// # Errors
    ///
    /// Returns `400` on missing/invalid identifier or `404` if the paper is invisible.
    pub async fn list_paper_backlinks(
        &self,
        reader: PaperReader<'_>,
        item_key: Option<&str>,
        dav_node_id: Option<&str>,
    ) -> Result<PaperBacklinksResponse, AppError> {
        let readable = self.readable_citation_container_ids(reader).await?;
        let backlinks = match (item_key, dav_node_id) {
            (Some(raw_key), _) => {
                let key = ZoteroItemKey::parse(raw_key)
                    .map_err(|e| AppError::bad_request(format_args!("invalid itemKey: {e}")))?;
                let row = self
                    .store()
                    .find_visible_library_item_by_key(reader.user_id, reader.workspace_id, &key)
                    .await?
                    .ok_or_else(|| AppError::not_found("library_item"))?;
                self.store()
                    .list_paper_backlinks(
                        Some((&row.item.owner_id, row.item.library_id, &row.item.item_key)),
                        row.item.dav_node_id.as_deref(),
                        &readable,
                    )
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
            .list_citations_for_block(reader.user_id, reader.workspace_id, container_id, block_id)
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
        let parsed_item = match req.item_key.as_deref() {
            Some(raw_key) => {
                let key = ZoteroItemKey::parse(raw_key)
                    .map_err(|e| AppError::bad_request(format_args!("invalid itemKey: {e}")))?;
                let owner = req
                    .owner_id
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .unwrap_or(reader.user_id)
                    .to_owned();
                let lib_id: ZoteroLibraryId = match req
                    .library_id
                    .as_deref()
                    .filter(|s| !s.is_empty())
                {
                    Some(raw_lib) => raw_lib.parse().map_err(|e| {
                        AppError::bad_request(format_args!("invalid libraryId: {e}"))
                    })?,
                    None => match self
                        .store()
                        .find_visible_library_item_by_key(reader.user_id, reader.workspace_id, &key)
                        .await?
                    {
                        Some(row) if row.item.owner_id == owner => row.item.library_id,
                        _ => ZoteroLibraryId::User(1),
                    },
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
