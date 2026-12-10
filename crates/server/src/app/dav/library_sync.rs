//! Application logic for Zotero incremental metadata/annotation sync and least-privilege
//! workspace/card discovery for `library_sync` device tokens.

use fvoci_model::dav::library_item::{ZoteroItemKey, ZoteroLibraryId};
use fvoci_model::dav::library_sync::{
    LibraryAnnotationsPage, LibrarySyncBatch, LibrarySyncCardHit, LibrarySyncCardsResponse,
    LibrarySyncCursor, LibrarySyncResult, LibrarySyncWorkspacesResponse, OwnerAnnotationCursor,
    SyncedLibraryItemCursor, SyncedLibraryItemsPage, WorkspaceAnnotationCursor, ZoteroVersion,
};
use fvoci_model::search::HitKind;
use fvoci_model::{ContainerKinds, SearchKind, WorkspaceRole};

use super::VerifiedDavToken;
use crate::app::App;
use crate::error::AppError;
use crate::search::{Asked, AskedError, Sources};

/// Maximum card-picker results returned to the Zotero plugin per search request.
pub(crate) const LIBRARY_SYNC_CARDS_MAX_LIMIT: usize = 25;

/// Default card-picker results returned when `limit` is omitted.
pub(crate) const LIBRARY_SYNC_CARDS_DEFAULT_LIMIT: usize = 20;

/// Refuses workspace-pinned tokens on owner-wide library sync endpoints, matching
/// `/dav/personal/` (`App::resolve_personal_dav_root`).
fn require_unpinned_library_token(verified: &VerifiedDavToken) -> Result<(), AppError> {
    if verified.workspace_id.is_some() {
        return Err(AppError::forbidden(
            "this WebDAV token is restricted to a single workspace",
        ));
    }
    Ok(())
}

/// Narrows `verified.app` to `workspace_id` and `ContainerKinds::BOARDS` alone so Diary
/// (and Wiki/Course/Trip) containers are never loaded or transmitted during card search.
pub(crate) fn library_sync_card_search_app(verified: &VerifiedDavToken, workspace_id: &str) -> App {
    verified
        .app
        .in_workspace(workspace_id)
        .capped_to(ContainerKinds::BOARDS)
}

impl App {
    /// Returns the stored monotonic incremental sync cursor for the token owner's library.
    ///
    /// # Errors
    ///
    /// Returns `403` when the device token is workspace-pinned, or store errors on DB failure.
    pub(crate) async fn get_library_sync_cursor(
        &self,
        verified: &VerifiedDavToken,
        library_id: ZoteroLibraryId,
    ) -> Result<LibrarySyncCursor, AppError> {
        require_unpinned_library_token(verified)?;
        let stored = verified
            .app
            .store()
            .get_library_sync_cursor(&verified.user_id, library_id)
            .await?;
        Ok(LibrarySyncCursor {
            library_id,
            cursor_version: stored.map_or(ZoteroVersion::default(), |c| c.cursor_version),
            updated_at: stored.map(|c| c.updated_at),
        })
    }

    /// Lists non-guest workspaces in the token's organization accessible to `verified.user_id`
    /// (restricted to `verified.workspace_id` if the token is workspace-pinned), and reports
    /// that pin so the Zotero plugin never points WebDAV at a workspace on its own guess.
    ///
    /// # Errors
    ///
    /// Returns store errors on DB failure.
    pub(crate) async fn list_library_sync_workspaces(
        &self,
        verified: &VerifiedDavToken,
    ) -> Result<LibrarySyncWorkspacesResponse, AppError> {
        let workspaces = verified
            .app
            .store()
            .list_library_sync_workspaces(&verified.user_id, verified.workspace_id.as_deref())
            .await?;
        Ok(LibrarySyncWorkspacesResponse {
            workspaces,
            pinned_workspace_id: verified.workspace_id.clone(),
        })
    }

    /// Applies one bounded, idempotent incremental Zotero sync batch atomically inside a
    /// single transaction behind `org_wall`.
    ///
    /// # Errors
    ///
    /// Returns `403` when the device token is workspace-pinned, `400` on invalid bounds,
    /// field lengths, NUL bytes, or annotations referencing missing parent items, or store
    /// errors.
    pub(crate) async fn sync_library_batch(
        &self,
        verified: &VerifiedDavToken,
        batch: LibrarySyncBatch,
    ) -> Result<LibrarySyncResult, AppError> {
        require_unpinned_library_token(verified)?;
        batch.check_bounds()?;
        let result = verified
            .app
            .store()
            .apply_library_sync_batch(&verified.user_id, &batch)
            .await?;
        verified.app.note_dav_activity(verified.org_kind).await;
        Ok(result)
    }

    /// Lists a bounded page of synced bibliographic items owned by `verified.user_id` in
    /// `library_id`.
    ///
    /// # Errors
    ///
    /// Returns `403` when the device token is workspace-pinned, or store errors on DB failure.
    pub(crate) async fn list_synced_library_items(
        &self,
        verified: &VerifiedDavToken,
        library_id: ZoteroLibraryId,
        limit: u32,
        after: Option<&SyncedLibraryItemCursor>,
    ) -> Result<SyncedLibraryItemsPage, AppError> {
        require_unpinned_library_token(verified)?;
        Ok(verified
            .app
            .store()
            .list_synced_library_items(&verified.user_id, library_id, limit, after)
            .await?)
    }

    /// Lists a bounded page of PDF annotations owned by `verified.user_id` in `library_id`.
    ///
    /// # Errors
    ///
    /// Returns `403` when the device token is workspace-pinned, or store errors on DB failure.
    pub(crate) async fn list_owner_library_annotations(
        &self,
        verified: &VerifiedDavToken,
        library_id: ZoteroLibraryId,
        item_key: Option<&ZoteroItemKey>,
        limit: u32,
        after: Option<&OwnerAnnotationCursor>,
    ) -> Result<LibraryAnnotationsPage, AppError> {
        require_unpinned_library_token(verified)?;
        Ok(verified
            .app
            .store()
            .list_owner_library_annotations(&verified.user_id, library_id, item_key, limit, after)
            .await?)
    }

    /// Lists a bounded page of PDF annotations visible to `viewer_id` inside `workspace_id`,
    /// strictly obeying each parent item's visibility (`owner` vs `workspace`).
    ///
    /// # Errors
    ///
    /// Returns store errors on DB failure.
    pub(crate) async fn list_workspace_library_annotations(
        &self,
        viewer_id: &str,
        workspace_id: &str,
        library_id: Option<ZoteroLibraryId>,
        item_key: Option<&ZoteroItemKey>,
        limit: u32,
        after: Option<&WorkspaceAnnotationCursor>,
    ) -> Result<LibraryAnnotationsPage, AppError> {
        Ok(self
            .store()
            .list_workspace_library_annotations(
                viewer_id,
                workspace_id,
                library_id,
                item_key,
                limit,
                after,
            )
            .await?)
    }

    /// Searches readable non-archived, non-trashed cards in `workspace_id` for the Zotero
    /// plugin's card picker, returning only minimal `{ id, title, boardId, boardTitle }`
    /// fields (at most 25) and strictly capped to [`ContainerKinds::BOARDS`].
    ///
    /// # Errors
    ///
    /// Returns `403` when the token is pinned to a different workspace, `404` when the
    /// workspace is absent/trashed/outside `verified.org_id` or the user is a guest,
    /// `400` on invalid search bounds, or search/store errors.
    pub(crate) async fn search_library_sync_cards(
        &self,
        verified: &VerifiedDavToken,
        workspace_id: &str,
        query: &str,
        limit: usize,
    ) -> Result<LibrarySyncCardsResponse, AppError> {
        if let Some(pinned) = verified.workspace_id.as_deref()
            && pinned != workspace_id
        {
            return Err(AppError::forbidden(
                "this WebDAV token is restricted to a different workspace",
            ));
        }
        if !fvoci_model::is_id(workspace_id) {
            return Err(AppError::not_found("workspace"));
        }
        let Some(role_text) = verified
            .app
            .store()
            .dav_workspace_member_role(workspace_id, &verified.user_id)
            .await?
        else {
            return Err(AppError::not_found("workspace"));
        };
        let role: WorkspaceRole = role_text
            .parse()
            .map_err(|_| AppError::internal("unknown workspace member role"))?;
        if role == WorkspaceRole::Guest {
            return Err(AppError::not_found("workspace"));
        }
        if !(1..=LIBRARY_SYNC_CARDS_MAX_LIMIT).contains(&limit) {
            return Err(AppError::bad_request(format!(
                "limit must be between 1 and {LIBRARY_SYNC_CARDS_MAX_LIMIT}"
            ))
            .with_parameter("limit"));
        }
        let asked =
            Asked::new(query, Sources::blocks(Some(SearchKind::Card)), limit).map_err(|err| {
                AppError::bad_request(err).with_parameter(match err {
                    AskedError::TextTooLong => "q",
                    AskedError::LimitOutOfRange => "limit",
                })
            })?;
        let hits = library_sync_card_search_app(verified, workspace_id)
            .search_workspace(&verified.user_id, workspace_id, &asked)
            .await?
            .hits;
        let cards = hits
            .into_iter()
            .filter(|hit| hit.kind == HitKind::Card)
            .filter_map(|hit| {
                Some(LibrarySyncCardHit {
                    board_id: hit.container_id?,
                    id: hit.id,
                    title: hit.title,
                    board_title: hit.container_title,
                })
            })
            .collect();
        Ok(LibrarySyncCardsResponse { cards })
    }
}
