//! Kept body versions of a journal entry: listing, reading, keeping manually, and restoring.

use fvoci_model::journal::JournalEntry;
use fvoci_model::{BodyVersion, BodyVersionContent, KeptBodyVersion};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::api::body_versions::{
    body_version_of, body_versions_of, keep_body_version_of, restore_body_version_of,
};
use crate::api::contract::params::{
    JournalEntryId, JournalId, JournalVersionNumber, MemberWorkspaceId,
};
use crate::api::contract::tag;
use crate::api::items::{ItemOf, JournalEntryItem};
use crate::api::{ApiResult, Delegated, Read};
use crate::app::App;

pub(super) fn routes() -> OpenApiRouter<App> {
    OpenApiRouter::new()
        .routes(routes!(
            handle_get_journal_entry_body_versions,
            handle_keep_journal_entry_body_version
        ))
        .routes(routes!(handle_get_journal_entry_body_version))
        .routes(routes!(handle_restore_journal_entry_body_version))
}

/// Kept body versions of a journal entry
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/journals/{journalId}/entries/{entryId}/body-versions",
    operation_id = "getJournalEntryBodyVersions",
    tag = tag::JOURNALS,
    params(MemberWorkspaceId, JournalId, JournalEntryId),
    responses((status = 200, description = "The versions, newest first.", body = Vec<BodyVersion>)),
)]
async fn handle_get_journal_entry_body_versions(
    Delegated(entry, ..): Delegated<Read, ItemOf<JournalEntryItem>>,
) -> ApiResult {
    body_versions_of(entry).await
}

/// Keep a journal entry's body as a version now
#[utoipa::path(
    post,
    path = "/w/{workspaceId}/journals/{journalId}/entries/{entryId}/body-versions",
    operation_id = "keepJournalEntryBodyVersion",
    tag = tag::JOURNALS,
    params(MemberWorkspaceId, JournalId, JournalEntryId),
    responses((status = 200, description = "Outcome of keeping the version.", body = KeptBodyVersion)),
)]
async fn handle_keep_journal_entry_body_version(entry: ItemOf<JournalEntryItem>) -> ApiResult {
    keep_body_version_of(entry).await
}

/// Read one kept body version of a journal entry
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/journals/{journalId}/entries/{entryId}/body-versions/{version}",
    operation_id = "getJournalEntryBodyVersion",
    tag = tag::JOURNALS,
    params(MemberWorkspaceId, JournalId, JournalEntryId, JournalVersionNumber),
    responses((status = 200, description = "The version content.", body = BodyVersionContent)),
)]
async fn handle_get_journal_entry_body_version(
    Delegated(entry, ..): Delegated<Read, ItemOf<JournalEntryItem>>,
) -> ApiResult {
    body_version_of(entry).await
}

/// Restore a kept body version of a journal entry
#[utoipa::path(
    post,
    path = "/w/{workspaceId}/journals/{journalId}/entries/{entryId}/body-versions/{version}/restore",
    operation_id = "restoreJournalEntryBodyVersion",
    tag = tag::JOURNALS,
    params(MemberWorkspaceId, JournalId, JournalEntryId, JournalVersionNumber),
    responses((status = 200, description = "The restored journal entry.", body = JournalEntry)),
)]
async fn handle_restore_journal_entry_body_version(entry: ItemOf<JournalEntryItem>) -> ApiResult {
    restore_body_version_of(entry).await
}
