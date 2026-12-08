//! Application logic for Zotero incremental metadata/annotation sync and least-privilege
//! workspace/card discovery for `library_sync` device tokens.

use std::collections::BTreeSet;

use fvoci_model::dav::library_item::{
    LibraryVisibility, UpsertLibraryItem, ZoteroItemKey, ZoteroLibraryId,
};
use fvoci_model::library_sync::{
    LibraryAnnotation, LibrarySyncBatch, LibrarySyncCardHit, LibrarySyncCardsResponse,
    LibrarySyncCursor, LibrarySyncResult, LibrarySyncWorkspacesResponse, SyncLibraryItemInput,
    SyncedLibraryItem, ZoteroVersion,
};
use fvoci_model::{RefusalReason, Refusals, SearchKind, WorkspaceRole};
use fvoci_store::dav::library_sync::UpsertLibraryItemSync;

use super::App;
use super::dav::VerifiedDavToken;
use crate::error::AppError;
use crate::search::{Asked, AskedError};

/// Maximum card-picker results returned to the Zotero plugin per search request.
pub(crate) const LIBRARY_SYNC_CARDS_MAX_LIMIT: usize = 25;

/// Default card-picker results returned when `limit` is omitted.
pub(crate) const LIBRARY_SYNC_CARDS_DEFAULT_LIMIT: usize = 20;

impl App {
    /// Returns the stored monotonic incremental sync cursor for the token owner's library.
    ///
    /// # Errors
    ///
    /// Returns store errors on DB failure.
    pub(crate) async fn get_library_sync_cursor(
        &self,
        verified: &VerifiedDavToken,
        library_id: ZoteroLibraryId,
    ) -> Result<LibrarySyncCursor, AppError> {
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
    /// (restricted to `verified.workspace_id` if the token is workspace-pinned).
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
        Ok(LibrarySyncWorkspacesResponse { workspaces })
    }

    /// Applies one bounded, idempotent incremental Zotero sync batch behind `org_wall`.
    ///
    /// Bibliographic columns of `library_items` are written exclusively through 25A's
    /// [`fvoci_store::Store::upsert_library_item`] while preserving existing item visibility.
    ///
    /// # Errors
    ///
    /// Returns `400` on invalid bounds, field lengths, or annotations referencing missing
    /// parent items; or store errors.
    pub(crate) async fn sync_library_batch(
        &self,
        verified: &VerifiedDavToken,
        batch: LibrarySyncBatch,
    ) -> Result<LibrarySyncResult, AppError> {
        validate_batch_inputs(verified, &batch).await?;

        let store = verified.app.store();
        let deleted_annotations = store
            .delete_library_annotations(
                &verified.user_id,
                batch.library_id,
                &batch.deleted_annotation_keys,
            )
            .await?;
        let deleted_items = store
            .delete_library_items(
                &verified.user_id,
                batch.library_id,
                &batch.deleted_item_keys,
            )
            .await?;

        let mut upserted_items = 0_usize;
        let mut linked_dav_nodes = 0_usize;
        let mut max_version = batch.cursor_version.unwrap_or_default();

        for item in &batch.items {
            max_version = max_version.max(item.item_version);
            let (written, linked) = upsert_one_item(verified, batch.library_id, item).await?;
            if written {
                upserted_items += 1;
            }
            if linked {
                linked_dav_nodes += 1;
            }
        }

        for ann in &batch.annotations {
            max_version = max_version.max(ann.item_version);
        }
        let upserted_annotations = store
            .upsert_library_annotations(&verified.user_id, batch.library_id, &batch.annotations)
            .await?;

        let cursor_version = store
            .advance_library_sync_cursor(&verified.user_id, batch.library_id, max_version)
            .await?;
        verified.app.note_dav_activity(verified.org_kind).await;

        Ok(LibrarySyncResult {
            library_id: batch.library_id,
            cursor_version,
            upserted_items,
            upserted_annotations,
            deleted_items,
            deleted_annotations,
            linked_dav_nodes,
        })
    }

    /// Lists synced bibliographic items owned by `verified.user_id` in `library_id`.
    ///
    /// # Errors
    ///
    /// Returns store errors on DB failure.
    pub(crate) async fn list_synced_library_items(
        &self,
        verified: &VerifiedDavToken,
        library_id: ZoteroLibraryId,
    ) -> Result<Vec<SyncedLibraryItem>, AppError> {
        Ok(verified
            .app
            .store()
            .list_synced_library_items(&verified.user_id, library_id)
            .await?)
    }

    /// Lists PDF annotations owned by `verified.user_id` in `library_id`.
    ///
    /// # Errors
    ///
    /// Returns store errors on DB failure.
    pub(crate) async fn list_owner_library_annotations(
        &self,
        verified: &VerifiedDavToken,
        library_id: ZoteroLibraryId,
        item_key: Option<&ZoteroItemKey>,
    ) -> Result<Vec<LibraryAnnotation>, AppError> {
        Ok(verified
            .app
            .store()
            .list_owner_library_annotations(&verified.user_id, library_id, item_key)
            .await?)
    }

    /// Lists PDF annotations visible to `viewer_id` inside `workspace_id`, strictly obeying
    /// each parent item's visibility (`owner` vs `workspace`).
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
    ) -> Result<Vec<LibraryAnnotation>, AppError> {
        Ok(self
            .store()
            .list_workspace_library_annotations(viewer_id, workspace_id, library_id, item_key)
            .await?)
    }

    /// Searches readable non-archived, non-trashed cards in `workspace_id` for the Zotero
    /// plugin's card picker, returning only minimal `{ id, title, boardId, boardTitle }`
    /// fields (at most 25).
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
        let asked = Asked::new(query, Some(SearchKind::Card), limit).map_err(|err| {
            AppError::bad_request(err).with_parameter(match err {
                AskedError::TextTooLong => "q",
                AskedError::LimitOutOfRange => "limit",
            })
        })?;
        let hits = verified
            .app
            .search_workspace(&verified.user_id, workspace_id, &asked)
            .await?;
        let cards = hits
            .into_iter()
            .filter(|hit| hit.kind == SearchKind::Card)
            .map(|hit| LibrarySyncCardHit {
                id: hit.id,
                title: hit.title,
                board_id: hit.container_id,
                board_title: hit.container_title,
            })
            .collect();
        Ok(LibrarySyncCardsResponse { cards })
    }
}

async fn validate_batch_inputs(
    verified: &VerifiedDavToken,
    batch: &LibrarySyncBatch,
) -> Result<(), AppError> {
    batch.check_bounds()?;
    let mut refusals = Refusals::new();
    for (idx, item) in batch.items.iter().enumerate() {
        let probe = UpsertLibraryItem {
            owner_id: verified.user_id.clone(),
            library_id: batch.library_id,
            item_key: item.item_key.clone(),
            visibility: LibraryVisibility::Owner,
            title: item.title.clone(),
            authors: item.authors.clone(),
            year: item.year,
            doi: item.doi.clone(),
            venue: item.venue.clone(),
            citekey: item.citekey.clone(),
            dav_node_id: None,
        };
        if let Err(err) = probe.check_lengths() {
            refusals.refuse(
                &format!("items/{idx}/{}", err.field),
                RefusalReason::TooLong,
                err.to_string(),
            );
        }
    }
    if !refusals.is_empty() {
        return Err(refusals.into());
    }
    if batch.annotations.is_empty() {
        return Ok(());
    }
    let deleted: BTreeSet<&ZoteroItemKey> = batch.deleted_item_keys.iter().collect();
    let in_batch: BTreeSet<&ZoteroItemKey> = batch.items.iter().map(|i| &i.item_key).collect();
    let needed: Vec<ZoteroItemKey> = batch
        .annotations
        .iter()
        .map(|a| &a.item_key)
        .filter(|k| !in_batch.contains(k) || deleted.contains(k))
        .cloned()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let existing = verified
        .app
        .store()
        .existing_library_item_keys(&verified.user_id, batch.library_id, &needed)
        .await?;
    for (idx, ann) in batch.annotations.iter().enumerate() {
        let present = (in_batch.contains(&ann.item_key) || existing.contains(&ann.item_key))
            && (!deleted.contains(&ann.item_key) || in_batch.contains(&ann.item_key));
        if !present {
            refusals.refuse(
                &format!("annotations/{idx}/itemKey"),
                RefusalReason::Invalid,
                "annotation references an unknown library item",
            );
        }
    }
    if refusals.is_empty() {
        Ok(())
    } else {
        Err(refusals.into())
    }
}

async fn upsert_one_item(
    verified: &VerifiedDavToken,
    library_id: ZoteroLibraryId,
    item: &SyncLibraryItemInput,
) -> Result<(bool, bool), AppError> {
    let store = verified.app.store();
    let existing_ver = store
        .get_library_item_sync_version(&verified.user_id, library_id, &item.item_key)
        .await?;
    if existing_ver.is_some_and(|stored| item.item_version < stored) {
        return Ok((false, false));
    }
    let existing = store
        .get_library_item(&verified.user_id, library_id, &item.item_key)
        .await?;
    let visibility = existing
        .as_ref()
        .map_or(LibraryVisibility::Owner, |row| row.visibility.clone());
    let resolved_node = match item.attachment_key.as_ref() {
        Some(att_key) => {
            store
                .resolve_zotero_attachment_dav_node(&verified.user_id, &visibility, att_key)
                .await?
        }
        None => None,
    };
    let linked = resolved_node.is_some();
    let dav_node_id = resolved_node.or_else(|| existing.and_then(|row| row.dav_node_id));

    store
        .upsert_library_item(&UpsertLibraryItem {
            owner_id: verified.user_id.clone(),
            library_id,
            item_key: item.item_key.clone(),
            visibility,
            title: item.title.clone(),
            authors: item.authors.clone(),
            year: item.year,
            doi: item.doi.clone(),
            venue: item.venue.clone(),
            citekey: item.citekey.clone(),
            dav_node_id,
        })
        .await?;
    store
        .upsert_library_item_sync(&UpsertLibraryItemSync {
            owner_id: &verified.user_id,
            library_id,
            item_key: &item.item_key,
            item_version: item.item_version,
            attachment_key: item.attachment_key.as_ref(),
            collections: &item.collections,
            tags: &item.tags,
        })
        .await?;
    Ok((true, linked))
}
