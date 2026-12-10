//! Read-only public link routes for a shared journal (`/shared/{containerId}/journal/...`).

use axum::extract::Path;
use fvoci_model::journal::{JournalEntriesPage, JournalEntry, JournalTagCount};
use fvoci_model::{ContainerKind, PersonProperties};
use serde::Deserialize;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::{InSharedContainer, SharedTokenQuery};
use crate::api::contract::params::{
    ContainerId, JournalBeforeId, JournalBeforeRecordedAt, JournalEntryId, JournalFrom,
    JournalLimit, JournalTag, JournalTo, SharedReadToken,
};
use crate::api::contract::tag;
use crate::api::journals::JournalEntriesQuery;
use crate::api::query::QueryParams;
use crate::api::{ApiResult, json_response};
use crate::app::App;

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
struct SharedJournalEntriesQuery {
    read_token: String,
    before_recorded_at: String,
    before_id: String,
    limit: String,
    from: String,
    to: String,
    tag: String,
}

pub(super) fn routes() -> OpenApiRouter<App> {
    OpenApiRouter::new()
        .routes(routes!(handle_get_shared_journal_entries))
        .routes(routes!(handle_get_shared_journal_entry))
        .routes(routes!(handle_get_shared_journal_tags))
}

/// Timeline entries of a shared journal
///
/// Keyset-paginated entries of a publicly shared journal (`kind: "journal"`), stripping
/// all user identifiers (`createdBy`, `modifiedBy`). Returns 404 for non-journal links.
#[utoipa::path(
    get,
    path = "/shared/{containerId}/journal/entries",
    operation_id = "getSharedJournalEntries",
    tag = tag::PUBLIC_LINKS,
    params(
        ContainerId,
        SharedReadToken,
        JournalBeforeRecordedAt,
        JournalBeforeId,
        JournalLimit,
        JournalFrom,
        JournalTo,
        JournalTag
    ),
    security(()),
    responses((status = 200, description = "Sanitized page of journal entries.", body = JournalEntriesPage)),
)]
async fn handle_get_shared_journal_entries(
    shared: InSharedContainer,
    QueryParams(query): QueryParams<SharedJournalEntriesQuery>,
) -> ApiResult {
    shared.require_kind(ContainerKind::Journal)?;
    let parsed = JournalEntriesQuery {
        before_recorded_at: query.before_recorded_at,
        before_id: query.before_id,
        limit: query.limit,
        from: query.from,
        to: query.to,
        tag: query.tag,
    }
    .parse()?;
    let mut page = shared
        .app
        .list_journal_entries(&shared.container_id, &parsed.as_filter())
        .await?;
    for entry in &mut page.entries {
        entry.hide_people();
    }
    Ok(json_response(&page))
}

/// Single entry of a shared journal
///
/// Returns one entry of a publicly shared journal, clearing user identifiers, body
/// mentions, and references outside this journal.
#[utoipa::path(
    get,
    path = "/shared/{containerId}/journal/entries/{entryId}",
    operation_id = "getSharedJournalEntry",
    tag = tag::PUBLIC_LINKS,
    params(ContainerId, JournalEntryId, SharedReadToken),
    security(()),
    responses((status = 200, description = "The sanitized journal entry.", body = JournalEntry)),
)]
async fn handle_get_shared_journal_entry(
    shared: InSharedContainer,
    Path((_, entry_id)): Path<(String, String)>,
    QueryParams(_): QueryParams<SharedTokenQuery>,
) -> ApiResult {
    shared.require_kind(ContainerKind::Journal)?;
    let mut block = shared
        .app
        .journal_entry_of(&shared.container_id, &entry_id)
        .await?;
    let shown = shared
        .app
        .journal_entries_named_on(&shared.container_id, block.body.as_ref())
        .await?;
    block.hide_people(&PersonProperties::default());
    block.clear_references_but(&shown);
    let mut entry = JournalEntry::from(block);
    entry.hide_people();
    Ok(json_response(&entry))
}

/// Distinct tags of a shared journal
///
/// Ordered by live entry count descending, then alphabetically.
#[utoipa::path(
    get,
    path = "/shared/{containerId}/journal/tags",
    operation_id = "getSharedJournalTags",
    tag = tag::PUBLIC_LINKS,
    params(ContainerId, SharedReadToken),
    security(()),
    responses((status = 200, description = "Distinct tags used in the shared journal.", body = Vec<JournalTagCount>)),
)]
async fn handle_get_shared_journal_tags(
    shared: InSharedContainer,
    QueryParams(_): QueryParams<SharedTokenQuery>,
) -> ApiResult {
    shared.require_kind(ContainerKind::Journal)?;
    let tags = shared.app.list_journal_tags(&shared.container_id).await?;
    Ok(json_response(&tags))
}
