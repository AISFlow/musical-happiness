//! Inline text-range comment threads on Wiki pages, Board cards, and Course units:
//! listing, creating threads, posting replies, editing/deleting messages, and
//! resolving or reopening threads.

use axum::body::Bytes;
use axum::extract::Path;
use fvoci_model::inline_comment::{
    InlineCommentMessage, InlineCommentMessagePatch, InlineCommentStatus,
    InlineCommentStatusFilter, InlineCommentThread, NewInlineCommentMessage,
    NewInlineCommentThread,
};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::contract::params::{
    InlineCommentBlockId, InlineCommentMessageId, InlineCommentStatusParam, InlineCommentThreadId,
    MemberWorkspaceId,
};
use super::contract::tag;
use super::query::QueryParams;
use super::workspace::InLinked;
use super::{
    ApiResult, Delegated, Read, Write, created, decode_json, json_object, json_response, no_content,
};
use crate::app::App;
use crate::error::AppError;

pub(super) fn routes() -> OpenApiRouter<App> {
    OpenApiRouter::new()
        .routes(routes!(
            handle_list_inline_comment_threads,
            handle_create_inline_comment_thread
        ))
        .routes(routes!(handle_create_inline_comment_message))
        .routes(routes!(
            handle_patch_inline_comment_message,
            handle_delete_inline_comment_message
        ))
        .routes(routes!(handle_resolve_inline_comment_thread))
        .routes(routes!(handle_reopen_inline_comment_thread))
}

fn decode_payload<T: DeserializeOwned>(body: &[u8]) -> Result<T, AppError> {
    let members = json_object(decode_json(body)?)?;
    serde_json::from_value(serde_json::Value::Object(members)).map_err(AppError::bad_request)
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct InlineThreadsQuery {
    status: String,
}

fn parse_status_filter(raw: &str) -> Result<InlineCommentStatusFilter, AppError> {
    if raw.is_empty() {
        return Ok(InlineCommentStatusFilter::All);
    }
    raw.parse::<InlineCommentStatusFilter>()
        .map_err(|error| AppError::bad_request(error).with_parameter("status"))
}

/// List inline comment threads on a block
///
/// Lists anchored inline text-range comment threads on a live Wiki page, Board card, or
/// Course unit, ordered oldest first with their messages. Filter by `status` (`open`,
/// `resolved`, or `all`, default `all`). Requires read permission on the block's
/// container; diaries and unreadable blocks answer 404.
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/blocks/{blockId}/inline-threads",
    operation_id = "listInlineCommentThreads",
    tag = tag::CONTAINERS,
    params(MemberWorkspaceId, InlineCommentBlockId, InlineCommentStatusParam),
    responses((
        status = 200,
        description = "Inline comment threads on the block, oldest first.",
        body = Vec<InlineCommentThread>,
    )),
)]
async fn handle_list_inline_comment_threads(
    Delegated(InLinked(ws), ..): Delegated<Read, InLinked>,
    Path((workspace_id, block_id)): Path<(String, String)>,
    QueryParams(query): QueryParams<InlineThreadsQuery>,
) -> ApiResult {
    let filter = parse_status_filter(&query.status)?;
    let threads = ws
        .app
        .list_inline_comment_threads(&workspace_id, &ws.caller.user_id, &block_id, filter)
        .await?;
    Ok(json_response(&threads))
}

/// Create an inline comment thread on a block
///
/// Atomically creates an anchored inline comment thread (`<= 300` per block), its initial
/// message (`1..=4,000` characters), and `@mention` notifications for shared non-diary
/// containers. The threads of a block hold at most 2,000 messages and 500,000 characters
/// together. Commenters without full edit rights may create threads, and give its
/// `anchor`: the server marks the text with the thread in the body's shared document
/// (`anchored` says whether it did; not where the text changed meanwhile or is all other
/// threads'). Diaries and unreadable blocks answer 404.
#[utoipa::path(
    post,
    path = "/w/{workspaceId}/blocks/{blockId}/inline-threads",
    operation_id = "createInlineCommentThread",
    tag = tag::CONTAINERS,
    params(MemberWorkspaceId, InlineCommentBlockId),
    request_body = NewInlineCommentThread,
    responses((
        status = 201,
        description = "The created inline comment thread with its initial message.",
        body = InlineCommentThread,
    )),
)]
async fn handle_create_inline_comment_thread(
    Delegated(InLinked(ws), ..): Delegated<Write, InLinked>,
    Path((workspace_id, block_id)): Path<(String, String)>,
    body: Bytes,
) -> ApiResult {
    let thread = ws
        .app
        .create_inline_comment_thread(&workspace_id, &ws.caller.user_id, &block_id, || {
            decode_payload(&body)
        })
        .await?;
    Ok(created(&thread))
}

/// Reply to an inline comment thread
///
/// Appends a message (`<= 100` per thread; the threads of a block hold at most 2,000
/// messages and 500,000 characters together) to an existing inline comment thread and
/// enqueues `@mention` notifications on shared non-diary containers.
#[utoipa::path(
    post,
    path = "/w/{workspaceId}/blocks/{blockId}/inline-threads/{threadId}/messages",
    operation_id = "createInlineCommentMessage",
    tag = tag::CONTAINERS,
    params(MemberWorkspaceId, InlineCommentBlockId, InlineCommentThreadId),
    request_body = NewInlineCommentMessage,
    responses((
        status = 201,
        description = "The created inline comment message.",
        body = InlineCommentMessage,
    )),
)]
async fn handle_create_inline_comment_message(
    Delegated(InLinked(ws), ..): Delegated<Write, InLinked>,
    Path((workspace_id, block_id, thread_id)): Path<(String, String, String)>,
    body: Bytes,
) -> ApiResult {
    let message = ws
        .app
        .create_inline_comment_message(
            &workspace_id,
            &ws.caller.user_id,
            &block_id,
            &thread_id,
            || decode_payload(&body),
        )
        .await?;
    Ok(created(&message))
}

/// Edit an inline comment message
///
/// Replaces the text of an inline comment message and sets `editedAt`. Only the message
/// author (with comment permission) may edit it (403 otherwise). Only users the edit
/// names anew are notified; the block's 500,000-character budget counts the new text.
#[utoipa::path(
    patch,
    path = "/w/{workspaceId}/blocks/{blockId}/inline-threads/{threadId}/messages/{messageId}",
    operation_id = "patchInlineCommentMessage",
    tag = tag::CONTAINERS,
    params(
        MemberWorkspaceId,
        InlineCommentBlockId,
        InlineCommentThreadId,
        InlineCommentMessageId
    ),
    request_body = InlineCommentMessagePatch,
    responses((
        status = 200,
        description = "The updated inline comment message.",
        body = InlineCommentMessage,
    )),
)]
async fn handle_patch_inline_comment_message(
    Delegated(InLinked(ws), ..): Delegated<Write, InLinked>,
    Path((workspace_id, block_id, thread_id, message_id)): Path<(String, String, String, String)>,
    body: Bytes,
) -> ApiResult {
    let message = ws
        .app
        .patch_inline_comment_message(
            &workspace_id,
            &ws.caller.user_id,
            (&block_id, &thread_id, &message_id),
            || decode_payload(&body),
        )
        .await?;
    Ok(json_response(&message))
}

/// Delete an inline comment message
///
/// Removes an inline comment message. Permitted for its author (with comment permission)
/// or a container admin (403 otherwise). Deleting the last message in a thread removes
/// the empty thread as well.
#[utoipa::path(
    delete,
    path = "/w/{workspaceId}/blocks/{blockId}/inline-threads/{threadId}/messages/{messageId}",
    operation_id = "deleteInlineCommentMessage",
    tag = tag::CONTAINERS,
    params(
        MemberWorkspaceId,
        InlineCommentBlockId,
        InlineCommentThreadId,
        InlineCommentMessageId
    ),
    responses((status = 204, description = "The inline comment message is deleted.")),
)]
async fn handle_delete_inline_comment_message(
    Delegated(InLinked(ws), ..): Delegated<Write, InLinked>,
    Path((workspace_id, block_id, thread_id, message_id)): Path<(String, String, String, String)>,
) -> ApiResult {
    ws.app
        .delete_inline_comment_message(
            &workspace_id,
            &ws.caller.user_id,
            (&block_id, &thread_id, &message_id),
        )
        .await?;
    Ok(no_content())
}

/// Resolve an inline comment thread
///
/// Marks an inline comment thread as `resolved` (idempotent). Permitted for the thread
/// author (with comment permission) or a container editor/admin (403 otherwise).
#[utoipa::path(
    post,
    path = "/w/{workspaceId}/blocks/{blockId}/inline-threads/{threadId}/resolve",
    operation_id = "resolveInlineCommentThread",
    tag = tag::CONTAINERS,
    params(MemberWorkspaceId, InlineCommentBlockId, InlineCommentThreadId),
    responses((
        status = 200,
        description = "The resolved inline comment thread.",
        body = InlineCommentThread,
    )),
)]
async fn handle_resolve_inline_comment_thread(
    Delegated(InLinked(ws), ..): Delegated<Write, InLinked>,
    Path((workspace_id, block_id, thread_id)): Path<(String, String, String)>,
) -> ApiResult {
    let thread = ws
        .app
        .set_inline_comment_thread_status(
            &workspace_id,
            &ws.caller.user_id,
            (&block_id, &thread_id),
            InlineCommentStatus::Resolved,
        )
        .await?;
    Ok(json_response(&thread))
}

/// Reopen an inline comment thread
///
/// Reopens a resolved inline comment thread (idempotent). Permitted for the thread author
/// (with comment permission) or a container editor/admin (403 otherwise).
#[utoipa::path(
    post,
    path = "/w/{workspaceId}/blocks/{blockId}/inline-threads/{threadId}/reopen",
    operation_id = "reopenInlineCommentThread",
    tag = tag::CONTAINERS,
    params(MemberWorkspaceId, InlineCommentBlockId, InlineCommentThreadId),
    responses((
        status = 200,
        description = "The reopened inline comment thread.",
        body = InlineCommentThread,
    )),
)]
async fn handle_reopen_inline_comment_thread(
    Delegated(InLinked(ws), ..): Delegated<Write, InLinked>,
    Path((workspace_id, block_id, thread_id)): Path<(String, String, String)>,
) -> ApiResult {
    let thread = ws
        .app
        .set_inline_comment_thread_status(
            &workspace_id,
            &ws.caller.user_id,
            (&block_id, &thread_id),
            InlineCommentStatus::Open,
        )
        .await?;
    Ok(json_response(&thread))
}
