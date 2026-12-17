//! MCP tools for journals (`ContainerKind::Journal`): listing journals and entries,
//! reading a journal entry in Markdown, and creating/updating timestamped entries.
//! Enforces workspace & token scopes and never reaches personal diaries (`ContainerKind::Diary`).

use fvoci_model::journal::{
    JOURNAL_ENTRIES_DEFAULT_LIMIT, JOURNAL_ENTRIES_MAX_LIMIT, JournalEntry, JournalEntryFilter,
    JournalEntryPatch, NewJournalEntry, check_journal_tag_filter, is_valid_recorded_at,
};
use fvoci_model::{ApiTokenScope, BodyChange, ContainerKinds, is_id};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::reads::to_json;
use super::tools::{McpPayload, ToolError, enter};
use crate::api::journals::{READ_DENIED, journal_entry_reached, journal_entry_with_permission};
use crate::app::journals::{CREATE_JOURNAL_ENTRY_DENIED, PATCH_JOURNAL_ENTRY_DENIED};
use crate::app::{App, Caller, ChangeNotification};
use crate::auth::now_millis;
use crate::error::AppError;
use crate::permissions::ContainerPermission;

/// Arguments for `list_journals`.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct ListJournalsArguments {
    /// The workspace identifier, as `list_workspaces` returns it.
    pub(super) workspace_id: String,
}

/// Arguments for `list_journal_entries`.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct ListJournalEntriesArguments {
    /// The workspace identifier.
    pub(super) workspace_id: String,
    /// The journal container identifier (`list_journals`).
    pub(super) journal_id: String,
    /// Optional inclusive lower bound on `recordedAt` (ms since Unix epoch).
    #[serde(default)]
    pub(super) from: Option<i64>,
    /// Optional inclusive upper bound on `recordedAt` (ms since Unix epoch).
    #[serde(default)]
    pub(super) to: Option<i64>,
    /// Optional normalized tag filter.
    #[serde(default)]
    pub(super) tag: Option<String>,
    /// Keyset cursor timestamp from `nextBeforeRecordedAt` of the previous page.
    #[serde(default)]
    pub(super) before_recorded_at: Option<i64>,
    /// Keyset cursor entry ID from `nextBeforeId` of the previous page.
    #[serde(default)]
    pub(super) before_id: Option<String>,
    /// Maximum entries to return (1..=100; default 50).
    #[serde(default)]
    #[schema(minimum = 1, maximum = 100)]
    pub(super) limit: Option<u32>,
}

/// Arguments for `get_journal_entry`.
#[expect(
    clippy::struct_field_names,
    reason = "JSON tool schema requires explicit workspaceId/journalId/entryId fields"
)]
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct GetJournalEntryArguments {
    /// The workspace identifier.
    pub(super) workspace_id: String,
    /// The journal container identifier.
    pub(super) journal_id: String,
    /// The entry identifier (`list_journal_entries`).
    pub(super) entry_id: String,
}

/// Arguments for `create_journal_entry`.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct CreateJournalEntryArguments {
    /// The workspace identifier.
    pub(super) workspace_id: String,
    /// The journal container identifier.
    pub(super) journal_id: String,
    /// Optional entry title (at most 300 characters).
    #[serde(default)]
    pub(super) title: Option<String>,
    /// Optional entry timestamp in ms since Unix epoch (defaults to now).
    #[serde(default)]
    pub(super) recorded_at: Option<i64>,
    /// Optional tags (at most 10 unique normalized tags, each up to 40 chars).
    #[serde(default)]
    pub(super) tags: Option<Vec<String>>,
    /// Optional initial Markdown body.
    #[serde(default)]
    pub(super) body_markdown: Option<String>,
}

/// Arguments for `update_journal_entry`.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct UpdateJournalEntryArguments {
    /// The workspace identifier.
    pub(super) workspace_id: String,
    /// The journal container identifier.
    pub(super) journal_id: String,
    /// The entry identifier to update.
    pub(super) entry_id: String,
    /// New title (at most 300 characters).
    #[serde(default)]
    pub(super) title: Option<String>,
    /// New chronological timestamp (ms since Unix epoch).
    #[serde(default)]
    pub(super) recorded_at: Option<i64>,
    /// Replacement tag list (empty array clears all tags).
    #[serde(default)]
    pub(super) tags: Option<Vec<String>>,
    /// Whole Markdown body replacement (requires `readAt`; cannot combine with `appendMarkdown`).
    #[serde(default)]
    pub(super) body_markdown: Option<String>,
    /// Markdown blocks appended to the end of the entry body inside one transaction.
    #[serde(default)]
    pub(super) append_markdown: Option<String>,
    /// `updatedAt` of the entry as previously read (required with `bodyMarkdown`).
    #[serde(default)]
    pub(super) read_at: Option<i64>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ListedJournal {
    id: String,
    title: String,
    description: String,
    icon: String,
    visibility: fvoci_model::ContainerVisibility,
    updated_at: i64,
}

/// Lists readable journal containers in `workspaceId` (never diaries).
pub(super) async fn list_journals(
    app: &App,
    caller: &Caller,
    args: ListJournalsArguments,
) -> Result<McpPayload, ToolError> {
    let ws = enter(
        app,
        caller,
        &args.workspace_id,
        ApiTokenScope::Read,
        ContainerKinds::JOURNALS,
    )
    .await?;
    let containers = ws
        .app
        .readable_workspace_containers(&ws.caller.user_id, &ws.workspace_id, ws.role)
        .await?;
    let journals: Vec<ListedJournal> = containers
        .into_iter()
        .map(|c| ListedJournal {
            id: c.id,
            title: c.title,
            description: c.description,
            icon: c.icon,
            visibility: c.visibility,
            updated_at: c.updated_at,
        })
        .collect();
    Ok(to_json(&journals)?)
}

/// Lists keyset-paginated timeline entries of a readable journal.
pub(super) async fn list_journal_entries(
    app: &App,
    caller: &Caller,
    args: ListJournalEntriesArguments,
) -> Result<McpPayload, ToolError> {
    if args.before_recorded_at.is_some() != args.before_id.is_some() {
        return Err(ToolError::arguments(
            "beforeRecordedAt and beforeId must be provided together",
        ));
    }
    if let Some(ts) = args.before_recorded_at
        && !is_valid_recorded_at(ts)
    {
        return Err(ToolError::arguments("beforeRecordedAt is out of range"));
    }
    if let Some(id) = args.before_id.as_deref()
        && !is_id(id)
    {
        return Err(ToolError::arguments("beforeId must be a valid entry ID"));
    }
    if let Some(f) = args.from
        && !is_valid_recorded_at(f)
    {
        return Err(ToolError::arguments("from is out of range"));
    }
    if let Some(t) = args.to
        && !is_valid_recorded_at(t)
    {
        return Err(ToolError::arguments("to is out of range"));
    }
    if let (Some(f), Some(t)) = (args.from, args.to)
        && f > t
    {
        return Err(ToolError::arguments("from must be at or before to"));
    }
    let limit = args.limit.unwrap_or(JOURNAL_ENTRIES_DEFAULT_LIMIT);
    if !(1..=JOURNAL_ENTRIES_MAX_LIMIT).contains(&limit) {
        return Err(ToolError::arguments("limit must be between 1 and 100"));
    }
    let normalized_tag = match args.tag.as_deref() {
        Some(raw) => Some(
            check_journal_tag_filter(raw)
                .map_err(|_| ToolError::arguments("invalid tag filter"))?,
        ),
        None => None,
    };
    let ws = enter(
        app,
        caller,
        &args.workspace_id,
        ApiTokenScope::Read,
        ContainerKinds::JOURNALS,
    )
    .await?;
    let on = ws.app.reach(&ws.caller.user_id, &args.journal_id).await?;
    on.require(ContainerPermission::View, READ_DENIED)?;
    let filter = JournalEntryFilter {
        before_recorded_at: args.before_recorded_at,
        before_id: args.before_id.as_deref(),
        limit,
        from: args.from,
        to: args.to,
        tag: normalized_tag.as_deref(),
    };
    let page = ws
        .app
        .list_journal_entries(&args.journal_id, &filter)
        .await?;
    Ok(to_json(&page)?)
}

/// Reads a single journal entry with its body rendered as Markdown.
pub(super) async fn get_journal_entry(
    app: &App,
    caller: &Caller,
    args: GetJournalEntryArguments,
) -> Result<McpPayload, ToolError> {
    let ws = enter(
        app,
        caller,
        &args.workspace_id,
        ApiTokenScope::Read,
        ContainerKinds::JOURNALS,
    )
    .await?;
    let block = journal_entry_with_permission(
        &ws,
        &args.journal_id,
        &args.entry_id,
        ContainerPermission::View,
        READ_DENIED,
    )
    .await?;
    let mut entry = JournalEntry::from(block);
    ws.app
        .put_journal_entry_in_markdown(ws.markdown_reader(), &mut entry)
        .await?;
    Ok(to_json(&entry)?)
}

/// Creates a new timestamped journal entry from Markdown.
pub(super) async fn create_journal_entry(
    app: &App,
    caller: &Caller,
    args: CreateJournalEntryArguments,
) -> Result<McpPayload, ToolError> {
    let ws = enter(
        app,
        caller,
        &args.workspace_id,
        ApiTokenScope::Write,
        ContainerKinds::JOURNALS,
    )
    .await?;
    let on = ws.app.reach(&ws.caller.user_id, &args.journal_id).await?;
    on.require(
        ContainerPermission::ManageCards,
        CREATE_JOURNAL_ENTRY_DENIED,
    )?;
    let body = match args.body_markdown.as_deref() {
        Some(md) => match ws
            .app
            .body_of_markdown_in_container(&args.journal_id, None, md)
            .await?
        {
            BodyChange::Set(doc) => Some(doc),
            BodyChange::Clear | BodyChange::Keep => None,
        },
        None => None,
    };
    if let Some(doc) = body.as_ref() {
        ws.app
            .check_body_files(&args.journal_id, Some(doc))
            .await
            .map_err(|error| error.moved("/body", "/bodyMarkdown"))?;
    }
    let validated = NewJournalEntry {
        title: args.title.unwrap_or_default(),
        recorded_at: args.recorded_at,
        tags: args.tags.unwrap_or_default(),
        body,
    }
    .check_request(now_millis())
    .map_err(AppError::from)?;
    let mut entry = ws.app.create_journal_entry(&on, validated).await?;
    ws.app
        .put_journal_entry_in_markdown(ws.markdown_reader(), &mut entry)
        .await?;
    Ok(to_json(&entry)?)
}

/// Updates an existing journal entry's metadata or Markdown body.
pub(super) async fn update_journal_entry(
    app: &App,
    caller: &Caller,
    args: UpdateJournalEntryArguments,
) -> Result<McpPayload, ToolError> {
    if args.body_markdown.is_some() && args.append_markdown.is_some() {
        return Err(ToolError::arguments(
            "bodyMarkdown writes the body whole and appendMarkdown adds to it: send one",
        ));
    }
    if args.body_markdown.is_some() && args.read_at.is_none() {
        return Err(ToolError::arguments(
            "bodyMarkdown requires readAt (the updatedAt of the entry as previously read)",
        ));
    }
    let ws = enter(
        app,
        caller,
        &args.workspace_id,
        ApiTokenScope::Write,
        ContainerKinds::JOURNALS,
    )
    .await?;
    let (on, existing) = journal_entry_reached(
        &ws,
        &args.journal_id,
        &args.entry_id,
        ContainerPermission::ManageCards,
        PATCH_JOURNAL_ENTRY_DENIED,
    )
    .await?;
    let body = match args.body_markdown.as_deref() {
        Some(md) => {
            let change = ws
                .app
                .body_of_markdown_in_container(&args.journal_id, existing.body.as_ref(), md)
                .await?;
            ws.app
                .check_body_files(&args.journal_id, change.new_body())
                .await
                .map_err(|error| error.moved("/body", "/bodyMarkdown"))?;
            change
        }
        None => BodyChange::Keep,
    };
    if let Some(md) = args.append_markdown.as_deref() {
        ws.app
            .markdown_to_append(&args.journal_id, md)
            .await
            .map_err(|error| error.moved("/markdown", "/appendMarkdown"))?;
    }
    let has_patch = args.title.is_some()
        || args.recorded_at.is_some()
        || args.tags.is_some()
        || !body.is_keep()
        || args.read_at.is_some();
    let updated = if has_patch {
        let validated = JournalEntryPatch {
            title: args.title,
            recorded_at: args.recorded_at,
            tags: args.tags,
            body,
            append_body: None,
            read_at: args.read_at,
        }
        .check_request()
        .map_err(AppError::from)?;
        ws.app
            .patch_journal_entry(
                &on,
                &existing,
                &validated,
                ChangeNotification::Send,
                ws.caller.agent(),
            )
            .await?
    } else {
        existing
    };
    if let Some(md) = args.append_markdown.as_deref() {
        ws.app
            .append_markdown(&ws.caller, &updated.id, &args.journal_id, md)
            .await
            .map_err(|error| error.moved("/markdown", "/appendMarkdown"))?;
    }
    let mut entry = JournalEntry::from(updated);
    ws.app
        .put_journal_entry_in_markdown(ws.markdown_reader(), &mut entry)
        .await?;
    Ok(to_json(&entry)?)
}
