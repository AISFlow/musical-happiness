//! Application service layer for Wave 25B Paper RAG library reads, visibility updates,
//! paper search, bounded page reads, and DAV file streaming.

use std::collections::HashMap;

use fvoci_model::dav::library_item::{LibraryVisibility, ZoteroItemKey, ZoteroLibraryId};
use fvoci_model::paper::{
    BatchVisibilityRequest, BatchVisibilityResponse, IngestIdentifierRequest,
    IngestIdentifierResponse, LibraryItemDetailView, LibraryItemListResponse, LibraryItemView,
    PageRange, PaperBacklinkView, PaperPagesResponse, PaperScope, PaperSearchResponse,
    PaperVisibilityKind, VISIBILITY_BATCH_MAX_ITEMS,
};
use fvoci_model::{BlobKey, ContainerKind, OrgKind, WorkspaceRole};
use fvoci_store::paper::VisibleLibraryItemRow;

use super::App;
use crate::error::AppError;
use crate::storage::FileStream;

pub mod bibliography;
mod cite;

/// Caller context inside a workspace needed for library reads, writes, and permission-
/// filtered Lab Citation Backlinks.
#[derive(Debug, Clone, Copy)]
pub struct PaperReader<'a> {
    /// Authenticated caller user UUID.
    pub user_id: &'a str,
    /// Active workspace UUID.
    pub workspace_id: &'a str,
    /// Caller's workspace role (enforces guest boundaries on backlinks and sharing).
    pub role: WorkspaceRole,
    /// Kind of the active workspace's organization (`Personal` forbids outbound DOI/arXiv HTTP).
    pub org_kind: OrgKind,
}

/// Identifies a library item or backing WebDAV file for page reads and backlink lookups.
#[derive(Debug, Clone, Copy, Default)]
pub struct LibraryItemLocator<'a> {
    /// Optional 8-character Zotero item key.
    pub item_key: Option<&'a str>,
    /// Optional owning member UUID for disambiguating shared items.
    pub owner_id: Option<&'a str>,
    /// Optional Zotero library identifier (`users/<id>` or `groups/<id>`).
    pub library_id: Option<&'a str>,
    /// Optional backing WebDAV node UUID.
    pub dav_node_id: Option<&'a str>,
}

pub(crate) fn require_non_guest(reader: PaperReader<'_>) -> Result<(), AppError> {
    if reader.role == WorkspaceRole::Guest {
        return Err(AppError::not_found("workspace"));
    }
    Ok(())
}

pub(crate) fn to_item_view(
    row: VisibleLibraryItemRow,
    caller_id: &str,
    backlink_count: u32,
) -> LibraryItemView {
    let is_owner = row.item.owner_id == caller_id;
    let (visibility, workspace_id) = match row.item.visibility {
        LibraryVisibility::Owner => (PaperVisibilityKind::Owner, None),
        LibraryVisibility::Workspace(ws) => (PaperVisibilityKind::Workspace, Some(ws)),
    };
    let can_open_file = row.item.dav_node_id.is_some();
    LibraryItemView {
        owner_id: row.item.owner_id,
        library_id: row.item.library_id.to_string(),
        item_key: row.item.item_key.as_str().to_owned(),
        visibility,
        workspace_id,
        title: row.item.title,
        authors: row.item.authors,
        year: row.item.year,
        doi: row.item.doi,
        venue: row.item.venue,
        citekey: row.item.citekey,
        dav_node_id: row.item.dav_node_id,
        file_name: row.file_name,
        ingest_status: row.ingest_status,
        skip_reason: row.skip_reason,
        page_count: row.page_count,
        piece_kind: row.piece_kind,
        is_owner,
        can_open_file,
        backlink_count,
        created_at: row.item.created_at,
        updated_at: row.item.updated_at,
    }
}

impl App {
    /// Returns the exact IDs of live non-diary containers (`board` / `wiki`) inside
    /// `reader.workspace_id` that `reader` is authorized to read (enforcing `org_wall`,
    /// workspace membership, `ContainerVisibility`, direct & team memberships, and guest
    /// boundaries). Never returns diaries.
    pub(crate) async fn readable_citation_container_ids(
        &self,
        reader: PaperReader<'_>,
    ) -> Result<Vec<String>, AppError> {
        let containers = self
            .readable_workspace_containers(reader.user_id, reader.workspace_id, reader.role)
            .await?;
        Ok(containers
            .into_iter()
            .filter(|c| matches!(c.kind, ContainerKind::Board | ContainerKind::Wiki))
            .map(|c| c.id)
            .collect())
    }

    pub(crate) async fn resolve_visible_library_item(
        &self,
        reader: PaperReader<'_>,
        item_key: &str,
        owner_id: Option<&str>,
        library_id: Option<&str>,
    ) -> Result<VisibleLibraryItemRow, AppError> {
        let key = ZoteroItemKey::parse(item_key)
            .map_err(|e| AppError::bad_request(format_args!("invalid item_key: {e}")))?;
        let parsed_lib: Option<ZoteroLibraryId> = library_id
            .map(|raw| {
                raw.parse::<ZoteroLibraryId>()
                    .map_err(|e| AppError::bad_request(format_args!("invalid library_id: {e}")))
            })
            .transpose()?;
        match owner_id {
            Some(owner) => {
                self.store()
                    .get_visible_library_item(
                        reader.user_id,
                        reader.workspace_id,
                        owner,
                        parsed_lib.unwrap_or(ZoteroLibraryId::User(1)),
                        &key,
                    )
                    .await?
            }
            None => {
                self.store()
                    .find_visible_library_item_by_key(
                        reader.user_id,
                        reader.workspace_id,
                        parsed_lib,
                        &key,
                    )
                    .await?
            }
        }
        .ok_or_else(|| AppError::not_found("library_item"))
    }

    /// Lists library items visible to `reader` in `reader.workspace_id`.
    ///
    /// # Errors
    ///
    /// Returns `404` for workspace guests or store errors on failure.
    pub async fn list_library_items(
        &self,
        reader: PaperReader<'_>,
        scope: PaperScope,
        limit: i64,
        offset: i64,
    ) -> Result<LibraryItemListResponse, AppError> {
        require_non_guest(reader)?;
        let (rows, total) = self
            .store()
            .list_visible_library_items(reader.user_id, reader.workspace_id, scope, limit, offset)
            .await?;
        let readable = self.readable_citation_container_ids(reader).await?;
        let mut counts: HashMap<(String, String, String), u32> = self
            .store()
            .count_paper_backlinks_by_item(&readable)
            .await?;
        for (item, inline) in self
            .inline_backlink_counts(reader, &rows, &readable)
            .await?
        {
            *counts.entry(item).or_default() += inline;
        }
        let items = rows
            .into_iter()
            .map(|row| {
                let cnt = counts
                    .get(&(
                        row.item.owner_id.clone(),
                        row.item.library_id.to_string(),
                        row.item.item_key.as_str().to_owned(),
                    ))
                    .copied()
                    .unwrap_or(0);
                to_item_view(row, reader.user_id, cnt)
            })
            .collect();
        Ok(LibraryItemListResponse { items, total })
    }

    /// Reads one visible library item and its permission-filtered Lab Citation Backlinks.
    ///
    /// # Errors
    ///
    /// Returns `400` for an invalid key, `404` if missing or private to another user.
    pub async fn get_library_item_detail(
        &self,
        reader: PaperReader<'_>,
        item_key: &str,
        owner_id: Option<&str>,
        library_id: Option<&str>,
    ) -> Result<LibraryItemDetailView, AppError> {
        require_non_guest(reader)?;
        let row = self
            .resolve_visible_library_item(reader, item_key, owner_id, library_id)
            .await?;

        let readable = self.readable_citation_container_ids(reader).await?;
        let backlinks = self
            .store()
            .list_paper_backlinks(
                Some((&row.item.owner_id, row.item.library_id, &row.item.item_key)),
                row.item.dav_node_id.as_deref(),
                &readable,
            )
            .await?;
        let backlinks = self
            .with_inline_backlinks(reader, &row, &readable, backlinks)
            .await?;
        let count = u32::try_from(backlinks.len()).unwrap_or(u32::MAX);
        Ok(LibraryItemDetailView {
            item: to_item_view(row, reader.user_id, count),
            backlinks,
        })
    }

    /// Updates visibility (`owner` <-> `workspace`) for a batch of caller-owned library items.
    ///
    /// # Errors
    ///
    /// Returns `400` on invalid request, `403` for guests trying to share, `507` if over quota.
    pub async fn batch_update_library_visibility(
        &self,
        reader: PaperReader<'_>,
        req: BatchVisibilityRequest,
    ) -> Result<BatchVisibilityResponse, AppError> {
        require_non_guest(reader)?;
        if req.items.is_empty() || req.items.len() > VISIBILITY_BATCH_MAX_ITEMS {
            return Err(AppError::bad_request(format_args!(
                "items must contain between 1 and {VISIBILITY_BATCH_MAX_ITEMS} entries"
            )));
        }
        let mut parsed = Vec::with_capacity(req.items.len());
        for entry in &req.items {
            let lib_id: ZoteroLibraryId = entry
                .library_id
                .as_deref()
                .unwrap_or("users/1")
                .parse()
                .map_err(|e| AppError::bad_request(format_args!("invalid libraryId: {e}")))?;
            let key = ZoteroItemKey::parse(&entry.item_key)
                .map_err(|e| AppError::bad_request(format_args!("invalid itemKey: {e}")))?;
            parsed.push((lib_id, key));
        }
        let limits = self.file_limits().await?;
        let res = self
            .store()
            .batch_set_library_visibility(
                reader.user_id,
                reader.workspace_id,
                &parsed,
                req.visibility,
                limits.max_storage_bytes,
            )
            .await?;
        for path in &res.zeroed_blob_paths {
            let _ = self.remove_doomed_now(path).await;
        }
        Ok(BatchVisibilityResponse {
            updated: res.updated.len(),
            rekeyed: res.rekeyed,
        })
    }

    /// Enters `workspace_id` on behalf of a verified `fvoci_dav_` token (`library_sync`
    /// scope), enforcing workspace restriction, membership inside `verified.org_id`, and
    /// `ContainerKinds::LINKED` container reachability.
    ///
    /// # Errors
    ///
    /// Returns `403` when the token is restricted to another workspace, `404` when the
    /// workspace is absent or outside `verified.org_id`, or store errors.
    pub(crate) async fn enter_workspace_for_dav_token(
        &self,
        verified: &super::VerifiedDavToken,
        workspace_id: &str,
    ) -> Result<(App, WorkspaceRole, fvoci_model::OrgKind), AppError> {
        if verified
            .workspace_id
            .as_deref()
            .is_some_and(|restricted| restricted != workspace_id)
        {
            return Err(AppError::forbidden(
                "the device token is restricted to another workspace",
            ));
        }
        let (access, read_after) = self
            .inner
            .request_wall
            .resolve_workspace(self.cached_reads(), &verified.user_id, workspace_id)
            .await?;
        let Some(access) = access else {
            return Err(AppError::not_found("workspace"));
        };
        if access.org_id != verified.org_id {
            return Err(AppError::not_found("workspace"));
        }
        let actor = crate::permissions::Actor {
            org: access.org_role,
            workspace: Some(access.workspace_role),
        };
        let scoped = verified
            .app
            .in_workspace_with_actor(workspace_id, &verified.user_id, (actor, read_after))
            .reaching(fvoci_model::ContainerKinds::LINKED);
        Ok((scoped, access.workspace_role, access.kind))
    }

    /// Searches papers and indexed pages visible to `reader`, as one search of their
    /// allowance, in a turn of the searches of the database and within the search's time.
    ///
    /// # Errors
    ///
    /// Returns a 429 for a reader who searches too often, a 503 with the reason
    /// `search_unavailable` for a search the database did not answer in time, and store
    /// errors on failure.
    pub async fn search_library_papers(
        &self,
        reader: PaperReader<'_>,
        query: &str,
        scope: PaperScope,
        limit: usize,
    ) -> Result<PaperSearchResponse, AppError> {
        require_non_guest(reader)?;
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return Ok(PaperSearchResponse {
                hits: Vec::new(),
                query_cut: false,
            });
        }
        let by = self
            .search()
            .admit(reader.user_id)
            .map_err(AppError::rate_limited)?;
        let asked = crate::search::PapersAsked {
            caller_id: reader.user_id.to_owned(),
            workspace_id: reader.workspace_id.to_owned(),
            query: trimmed.to_owned(),
            scope,
            limit,
        };
        let res = self.papers_in_turn(asked, by).await?;
        Ok(PaperSearchResponse {
            hits: res.hits,
            query_cut: res.query_cut,
        })
    }

    /// Reads bounded NFC pages (`<= 10` pages, `<= 32 KiB`) for a visible library item or
    /// WebDAV file, including permission-filtered Lab Citation Backlinks when reading an item.
    ///
    /// # Errors
    ///
    /// Returns `400` on invalid range/ID or `404` if invisible/missing.
    pub async fn read_library_pages(
        &self,
        reader: PaperReader<'_>,
        locator: LibraryItemLocator<'_>,
        range: PageRange,
    ) -> Result<PaperPagesResponse, AppError> {
        require_non_guest(reader)?;
        let (resolved_dav_id, item_row) = match (locator.item_key, locator.dav_node_id) {
            (Some(raw_key), _) => {
                let row = self
                    .resolve_visible_library_item(
                        reader,
                        raw_key,
                        locator.owner_id,
                        locator.library_id,
                    )
                    .await?;
                let nid = row
                    .item
                    .dav_node_id
                    .clone()
                    .ok_or_else(|| AppError::not_found("library_file"))?;
                (nid, Some(row))
            }
            (None, Some(nid)) => (nid.to_owned(), None),
            (None, None) => {
                return Err(AppError::bad_request(
                    "either itemKey or davNodeId must be provided",
                ));
            }
        };

        let pages = self
            .store()
            .read_library_pages(reader.user_id, reader.workspace_id, &resolved_dav_id, range)
            .await?
            .ok_or_else(|| AppError::not_found("library_file"))?;
        let readable = self.readable_citation_container_ids(reader).await?;
        let backlinks: Vec<PaperBacklinkView> = if let Some(ref row) = item_row {
            self.store()
                .list_paper_backlinks(
                    Some((&row.item.owner_id, row.item.library_id, &row.item.item_key)),
                    Some(&resolved_dav_id),
                    &readable,
                )
                .await?
        } else {
            self.store()
                .list_paper_backlinks(None, Some(&resolved_dav_id), &readable)
                .await?
        };
        let backlink_cnt = u32::try_from(backlinks.len()).unwrap_or(u32::MAX);
        Ok(PaperPagesResponse {
            dav_node_id: resolved_dav_id,
            item: item_row.map(|r| to_item_view(r, reader.user_id, backlink_cnt)),
            backlinks,
            pages: pages.pages,
            total_pages: pages.total_pages,
            truncated: pages.truncated,
        })
    }

    /// Streams a visible library WebDAV file (`dav_node_id`) for download/preview.
    ///
    /// # Errors
    ///
    /// Returns `404` if missing or private to another user.
    pub async fn open_library_file(
        &self,
        reader: PaperReader<'_>,
        dav_node_id: &str,
    ) -> Result<(String, String, i64, FileStream), AppError> {
        require_non_guest(reader)?;
        let node = self
            .store()
            .get_visible_library_dav_node(reader.user_id, reader.workspace_id, dav_node_id)
            .await?
            .ok_or_else(|| AppError::not_found("library_file"))?;
        let blob_id = node
            .blob_id
            .as_deref()
            .ok_or_else(|| AppError::not_found("library_file"))?;
        let stream = self
            .files()
            .read_sized(&BlobKey::for_id(blob_id), node.size)
            .await?;
        Ok((node.name, node.content_type, node.size, stream))
    }

    /// 1-click DOI / arXiv ingestion wrapper returning [`IngestIdentifierResponse`].
    ///
    /// # Errors
    ///
    /// Returns `403 plan_limit`, `400`, or storage/DB errors.
    pub async fn ingest_paper_identifier(
        &self,
        reader: PaperReader<'_>,
        req: IngestIdentifierRequest,
    ) -> Result<IngestIdentifierResponse, AppError> {
        require_non_guest(reader)?;
        if reader.org_kind == OrgKind::Personal {
            return Err(AppError::not_found("workspace"));
        }
        let (stored, pdf_queued) = self
            .ingest_remote_paper(
                reader.user_id,
                reader.workspace_id,
                reader.org_kind,
                &req.identifier,
                req.visibility,
            )
            .await?;
        let view = self
            .store()
            .get_visible_library_item(
                reader.user_id,
                reader.workspace_id,
                &stored.owner_id,
                stored.library_id,
                &stored.item_key,
            )
            .await?
            .ok_or_else(|| AppError::internal("ingested item not found"))?;
        Ok(IngestIdentifierResponse {
            item: to_item_view(view, reader.user_id, 0),
            pdf_queued,
        })
    }
}
