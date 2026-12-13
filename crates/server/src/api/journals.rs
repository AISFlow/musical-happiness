//! Journals: listing and creating journal containers, and reverse-chronological
//! multi-entry logbook CRUD, tags, and trash.

mod query;
mod seals;
mod versions;

use axum::body::Bytes;
use axum::extract::Path;
use fvoci_model::journal::{
    DeletedJournalEntry, JournalEntriesPage, JournalEntry, JournalEntryPatch, JournalTagCount,
    NewJournalEntry,
};
use fvoci_model::{Block, Container, ContainerKind, ContainerVisibility, MinimumRole};
use serde::Deserialize;
use utoipa::ToSchema;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

pub(super) use self::query::JournalEntriesQuery;
use super::body::{decode_journal_entry_patch, decode_new_journal_entry};
use super::cards::{BodyFormatValue, BodyQuery};
use super::contract::params::Page as PageNumber;
use super::contract::params::{
    BodyFormat, JournalBeforeId, JournalBeforeRecordedAt, JournalEntryId, JournalFrom, JournalId,
    JournalLimit, JournalTag, JournalTo, MemberWorkspaceId, PerPage,
};
use super::contract::tag;
use super::query::{PagingQuery, QueryParams};
use super::workspace::{InJournal, InWorkspace};
use super::{ApiResult, Delegated, Read, Write, created, decode_object, json_response, no_content};
use crate::app::journals::{
    CREATE_JOURNAL_ENTRY_DENIED, DELETE_JOURNAL_ENTRY_DENIED, JOURNAL_TRASH_DENIED,
    PATCH_JOURNAL_ENTRY_DENIED,
};
use crate::app::{App, ChangeNotification, Reached};
use crate::auth::now_millis;
use crate::error::AppError;
use crate::permissions::ContainerPermission;

/// Refusal when caller cannot read a journal entry.
pub(super) const READ_DENIED: &str = "access denied to fetch journal entry";

pub(super) fn routes() -> OpenApiRouter<App> {
    OpenApiRouter::new()
        .routes(routes!(handle_get_journals, handle_create_journal))
        .routes(routes!(
            handle_list_journal_entries,
            handle_create_journal_entry
        ))
        .routes(routes!(handle_list_journal_tags))
        .routes(routes!(
            handle_get_journal_entry,
            handle_patch_journal_entry,
            handle_delete_journal_entry
        ))
        .routes(routes!(handle_get_deleted_journal_entries))
        .routes(routes!(handle_restore_journal_entry))
        .merge(versions::routes())
        .merge(seals::routes())
}

/// A journal container to create.
#[derive(Debug, Default, Deserialize, ToSchema)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct NewJournal {
    /// Whether the journal is `open` (default — team journal) or `private` (invited only).
    visibility: ContainerVisibility,
    /// Minimum role granted to workspace members who join; defaults to `editor`.
    minimum_role: MinimumRole,
    /// Journal title.
    #[schema(max_length = 255)]
    title: String,
    /// Optional journal description.
    #[schema(max_length = 2000)]
    description: String,
    /// Optional emoji icon.
    icon: String,
}

/// Reaches the journal and verifies permission and live journal entry membership.
pub(super) async fn journal_entry_reached(
    ws: &InWorkspace,
    journal_id: &str,
    entry_id: &str,
    permission: ContainerPermission,
    denial: &str,
) -> Result<(Reached, Block), AppError> {
    let on = ws.app.reach(&ws.caller.user_id, journal_id).await?;
    on.require(permission, denial)?;
    let entry = ws.app.journal_entry_of(journal_id, entry_id).await?;
    Ok((on, entry))
}

/// Returns the live entry block after checking permission on its journal.
pub(super) async fn journal_entry_with_permission(
    ws: &InWorkspace,
    journal_id: &str,
    entry_id: &str,
    permission: ContainerPermission,
    denial: &str,
) -> Result<Block, AppError> {
    let (_, entry) = journal_entry_reached(ws, journal_id, entry_id, permission, denial).await?;
    Ok(entry)
}

/// List journals in a workspace
///
/// Returns every journal container (`kind: "journal"`) the user reads in the workspace:
/// their own journals and open workspace journals (guests see only invited journals;
/// workspace administrators see all journals). Oldest first.
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/journals",
    operation_id = "getJournals",
    tag = tag::JOURNALS,
    params(MemberWorkspaceId),
    responses((status = 200, description = "The journals.", body = Vec<Container>)),
)]
async fn handle_get_journals(
    Delegated(InJournal(ws), ..): Delegated<Read, InJournal>,
) -> ApiResult {
    let journals = ws
        .app
        .workspace_containers(&ws.caller.user_id, &ws.workspace_id, ws.role)
        .await?;
    Ok(json_response(&journals))
}

/// Create a journal
///
/// Creates a journal (`kind: "journal"`) in either a personal space or a shared workspace.
/// Visibility defaults to `open` (team journal) and may be set to `private` (invited only).
/// Guests are refused (403).
#[utoipa::path(
    post,
    path = "/w/{workspaceId}/journals",
    operation_id = "createJournal",
    tag = tag::JOURNALS,
    params(MemberWorkspaceId),
    request_body = NewJournal,
    responses((status = 201, description = "The created journal.", body = Container)),
)]
async fn handle_create_journal(InJournal(ws): InJournal, body: Bytes) -> ApiResult {
    ws.require_container_maker("access denied to create journal")?;
    let NewJournal {
        visibility,
        minimum_role,
        title,
        description,
        icon,
    } = decode_object(&body)?;
    let journal = Container {
        workspace_id: ws.workspace_id.clone(),
        visibility,
        kind: ContainerKind::Journal,
        minimum_role,
        title,
        description,
        icon,
        ..Container::default()
    };
    let created_journal = ws
        .app
        .create_container_with_admin(journal, &ws.caller.user_id)
        .await?;
    Ok(created(&created_journal))
}

/// List journal entries in reverse-chronological timeline order
///
/// Returns keyset-paginated entry summaries ordered by `(recordedAt DESC, id DESC)`
/// (default limit 50, max 100), optionally filtered by `from`, `to`, and normalized `tag`.
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/journals/{journalId}/entries",
    operation_id = "listJournalEntries",
    tag = tag::JOURNALS,
    params(
        MemberWorkspaceId,
        JournalId,
        JournalBeforeRecordedAt,
        JournalBeforeId,
        JournalLimit,
        JournalFrom,
        JournalTo,
        JournalTag
    ),
    responses((status = 200, description = "One page of journal entries.", body = JournalEntriesPage)),
)]
async fn handle_list_journal_entries(
    Delegated(InJournal(ws), ..): Delegated<Read, InJournal>,
    Path((_, journal_id)): Path<(String, String)>,
    QueryParams(query): QueryParams<JournalEntriesQuery>,
) -> ApiResult {
    let on = ws.app.reach(&ws.caller.user_id, &journal_id).await?;
    on.require(ContainerPermission::View, READ_DENIED)?;
    let parsed = query.parse()?;
    let page = ws
        .app
        .list_journal_entries(&journal_id, &parsed.as_filter())
        .await?;
    Ok(json_response(&page))
}

/// Create a journal entry
///
/// Creates a timestamped entry on the journal (multiple entries per day allowed).
/// `recordedAt` defaults to now and may be backdated for lab/work logs.
#[utoipa::path(
    post,
    path = "/w/{workspaceId}/journals/{journalId}/entries",
    operation_id = "createJournalEntry",
    tag = tag::JOURNALS,
    params(MemberWorkspaceId, JournalId),
    request_body = NewJournalEntry,
    responses((status = 201, description = "The created journal entry.", body = JournalEntry)),
)]
async fn handle_create_journal_entry(
    Delegated(InJournal(ws), ..): Delegated<Write, InJournal>,
    Path((_, journal_id)): Path<(String, String)>,
    body: Bytes,
) -> ApiResult {
    let on = ws.app.reach(&ws.caller.user_id, &journal_id).await?;
    on.require(
        ContainerPermission::ManageCards,
        CREATE_JOURNAL_ENTRY_DENIED,
    )?;
    let new = decode_new_journal_entry(&body)?.check_request(now_millis())?;
    let entry = ws.app.create_journal_entry(&on, new).await?;
    tracing::debug!(journal_id, entry_id = %entry.id, user_id = on.user_id(), "CreateJournalEntry");
    Ok(created(&entry))
}

/// List distinct tags used in a journal
///
/// Returns up to 200 normalized tags ordered by live entry count descending, then alphabetically.
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/journals/{journalId}/tags",
    operation_id = "listJournalTags",
    tag = tag::JOURNALS,
    params(MemberWorkspaceId, JournalId),
    responses((status = 200, description = "Distinct tags and counts.", body = Vec<JournalTagCount>)),
)]
async fn handle_list_journal_tags(
    Delegated(InJournal(ws), ..): Delegated<Read, InJournal>,
    Path((_, journal_id)): Path<(String, String)>,
) -> ApiResult {
    let on = ws.app.reach(&ws.caller.user_id, &journal_id).await?;
    on.require(ContainerPermission::View, READ_DENIED)?;
    let tags = ws.app.list_journal_tags(&journal_id).await?;
    Ok(json_response(&tags))
}

/// Read a single journal entry
///
/// Returns the full journal entry with its collaborative rich-text body (or rendered
/// Markdown when `format=markdown`).
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/journals/{journalId}/entries/{entryId}",
    operation_id = "getJournalEntry",
    tag = tag::JOURNALS,
    params(MemberWorkspaceId, JournalId, JournalEntryId, BodyFormat),
    responses((status = 200, description = "The journal entry.", body = JournalEntry)),
)]
async fn handle_get_journal_entry(
    Delegated(InJournal(ws), ..): Delegated<Read, InJournal>,
    Path((_, journal_id, entry_id)): Path<(String, String, String)>,
    QueryParams(query): QueryParams<BodyQuery>,
) -> ApiResult {
    let block = journal_entry_with_permission(
        &ws,
        &journal_id,
        &entry_id,
        ContainerPermission::View,
        READ_DENIED,
    )
    .await?;
    let mut entry = JournalEntry::from(block);
    if query.format == BodyFormatValue::Markdown {
        ws.app
            .put_journal_entry_in_markdown(ws.markdown_reader(), &mut entry)
            .await?;
    }
    Ok(json_response(&entry))
}

/// Update a journal entry
///
/// Updates title, `recordedAt`, normalized `tags`, whole `body` (with `readAt`), or
/// appends blocks transactionally via `appendBody`.
#[utoipa::path(
    patch,
    path = "/w/{workspaceId}/journals/{journalId}/entries/{entryId}",
    operation_id = "patchJournalEntry",
    tag = tag::JOURNALS,
    params(MemberWorkspaceId, JournalId, JournalEntryId),
    request_body = JournalEntryPatch,
    responses((status = 200, description = "The updated journal entry.", body = JournalEntry)),
)]
async fn handle_patch_journal_entry(
    Delegated(InJournal(ws), ..): Delegated<Write, InJournal>,
    Path((_, journal_id, entry_id)): Path<(String, String, String)>,
    body: Bytes,
) -> ApiResult {
    let (on, entry) = journal_entry_reached(
        &ws,
        &journal_id,
        &entry_id,
        ContainerPermission::ManageCards,
        PATCH_JOURNAL_ENTRY_DENIED,
    )
    .await?;
    let patch = decode_journal_entry_patch(&body)?.check_request()?;
    let patched = ws
        .app
        .patch_journal_entry(
            &on,
            &entry,
            &patch,
            ChangeNotification::Send,
            ws.caller.agent(),
        )
        .await?;
    tracing::debug!(
        journal_id,
        entry_id,
        user_id = on.user_id(),
        "PatchJournalEntry"
    );
    Ok(json_response(&JournalEntry::from(patched)))
}

/// Delete a journal entry
///
/// Moves the entry to the journal's trash, where it may be restored by `restoreJournalEntry`.
#[utoipa::path(
    delete,
    path = "/w/{workspaceId}/journals/{journalId}/entries/{entryId}",
    operation_id = "deleteJournalEntry",
    tag = tag::JOURNALS,
    params(MemberWorkspaceId, JournalId, JournalEntryId),
    responses((status = 204, description = "The entry was moved to trash.")),
)]
async fn handle_delete_journal_entry(
    InJournal(ws): InJournal,
    Path((_, journal_id, entry_id)): Path<(String, String, String)>,
) -> ApiResult {
    let (on, entry) = journal_entry_reached(
        &ws,
        &journal_id,
        &entry_id,
        ContainerPermission::ManageCards,
        DELETE_JOURNAL_ENTRY_DENIED,
    )
    .await?;
    ws.app
        .delete_journal_entry(&on, &entry, ChangeNotification::Send)
        .await?;
    tracing::debug!(
        journal_id,
        entry_id,
        user_id = on.user_id(),
        "DeleteJournalEntry"
    );
    Ok(no_content())
}

/// List deleted entries in a journal's trash
///
/// Most recently deleted first.
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/journals/{journalId}/trash/entries",
    operation_id = "getDeletedJournalEntries",
    tag = tag::JOURNALS,
    params(MemberWorkspaceId, JournalId, PageNumber, PerPage),
    responses((status = 200, description = "Deleted journal entries.", body = Vec<DeletedJournalEntry>)),
)]
async fn handle_get_deleted_journal_entries(
    InJournal(ws): InJournal,
    Path((_, journal_id)): Path<(String, String)>,
    QueryParams(query): QueryParams<PagingQuery>,
) -> ApiResult {
    let on = ws.app.reach(&ws.caller.user_id, &journal_id).await?;
    on.require(ContainerPermission::ManageCards, JOURNAL_TRASH_DENIED)?;
    let page = query.into_list_page()?;
    Ok(json_response(
        &ws.app.deleted_journal_entries(&on, page).await?,
    ))
}

/// Restore a deleted journal entry from trash
#[utoipa::path(
    post,
    path = "/w/{workspaceId}/journals/{journalId}/entries/{entryId}/restore",
    operation_id = "restoreJournalEntry",
    tag = tag::JOURNALS,
    params(MemberWorkspaceId, JournalId, JournalEntryId),
    responses((status = 200, description = "The restored journal entry.", body = JournalEntry)),
)]
async fn handle_restore_journal_entry(
    InJournal(ws): InJournal,
    Path((_, journal_id, entry_id)): Path<(String, String, String)>,
) -> ApiResult {
    let on = ws.app.reach(&ws.caller.user_id, &journal_id).await?;
    let entry = ws.app.undelete_journal_entry(&on, &entry_id).await?;
    tracing::debug!(
        journal_id,
        entry_id,
        user_id = on.user_id(),
        "RestoreJournalEntry"
    );
    Ok(json_response(&entry))
}
