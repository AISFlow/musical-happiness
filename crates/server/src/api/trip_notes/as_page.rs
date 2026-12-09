//! The comments on a note of a trip and the versions kept of its body: the operations of
//! a page's (`page_comments`, `page_versions`) under the trip's wall (`InTrip`), which no
//! token passes.

use axum::body::Bytes;
use fvoci_model::{
    Block, Body, BodyChange, BodyVersion, BodyVersionContent, CommentVersion, CommentWithReactions,
    KeptBodyVersion, TripNote,
};
use serde::Deserialize;
use utoipa::ToSchema;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::super::ApiResult;
use super::super::body_versions::{
    body_version_of, body_versions_of, keep_body_version_of, restore_body_version_of,
};
use super::super::comments::{
    CommenterOf, comment_versions_of, create_comment_of, delete_comment_of, list_comments_of,
    patch_comment_of, restore_comment_of,
};
use super::super::contract::params::{
    CommentId, MemberWorkspaceId, TripId, TripNoteId, TripNoteVersionNumber,
};
use super::super::contract::tag;
use super::super::items::{ItemOf, TripNoteItem};
use crate::app::{App, ChangeNotification};

pub(super) fn routes() -> OpenApiRouter<App> {
    OpenApiRouter::new()
        .routes(routes!(
            handle_get_note_comments,
            handle_create_note_comment
        ))
        .routes(routes!(
            handle_patch_note_comment,
            handle_delete_note_comment
        ))
        .routes(routes!(handle_get_note_comment_versions))
        .routes(routes!(handle_restore_note_comment))
        .routes(routes!(
            handle_get_note_body_versions,
            handle_keep_note_body_version
        ))
        .routes(routes!(handle_get_note_body_version))
        .routes(routes!(handle_restore_note_body_version))
}

/// A comment to write on a note.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct NewTripNoteComment {
    /// The comment's text, as a note's body is written; neither empty nor `null`.
    #[serde(default)]
    #[schema(value_type = Body)]
    #[expect(
        dead_code,
        reason = "body is extracted via decode_with_document while ToSchema exposes it"
    )]
    body: BodyChange,
}

/// What a comment on a note is changed to, written over the comment as it was read.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct TripNoteCommentPatch {
    /// The comment's new text; neither empty nor `null`.
    #[serde(default)]
    #[schema(value_type = Body)]
    #[expect(
        dead_code,
        reason = "body is extracted via decode_with_document while ToSchema exposes it"
    )]
    body: BodyChange,
    /// The `updatedAt` of the comment as the client read it: 409 if it changed since.
    #[schema(value_type = i64)]
    read_at: Option<i64>,
}

/// The comments on a note
///
/// Every comment on the note, oldest first, as a page's (`getPageComments`). For who
/// reads the trip. A note in the trash is not there (404).
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/trips/{tripId}/notes/{noteId}/comments",
    operation_id = "getTripNoteComments",
    tag = tag::TRIPS,
    params(MemberWorkspaceId, TripId, TripNoteId),
    responses((status = 200, description = "The comments, oldest first.", body = Vec<CommentWithReactions>)),
)]
async fn handle_get_note_comments(note: ItemOf<TripNoteItem>) -> ApiResult {
    list_comments_of(note).await
}

/// Write a comment on a note
///
/// As `createPageComment`: for the trip's members from the commenter's role up; every
/// image shows a file of the trip, and the text has no file block (400).
#[utoipa::path(
    post,
    path = "/w/{workspaceId}/trips/{tripId}/notes/{noteId}/comments",
    operation_id = "createTripNoteComment",
    tag = tag::TRIPS,
    params(MemberWorkspaceId, TripId, TripNoteId),
    request_body = NewTripNoteComment,
    responses((status = 201, description = "The comment as it was stored.", body = Block)),
)]
async fn handle_create_note_comment(
    commenter: CommenterOf<TripNoteItem>,
    body: Bytes,
) -> ApiResult {
    create_comment_of::<_, NewTripNoteComment>(commenter, &body, ChangeNotification::Send).await
}

/// Change a comment on a note
///
/// As `patchPageComment`: by its author, and another's by the trip's admins only.
#[utoipa::path(
    patch,
    path = "/w/{workspaceId}/trips/{tripId}/notes/{noteId}/comments/{commentId}",
    operation_id = "patchTripNoteComment",
    tag = tag::TRIPS,
    params(MemberWorkspaceId, TripId, TripNoteId, CommentId),
    request_body = TripNoteCommentPatch,
    responses((status = 200, description = "The comment as it is now.", body = Block)),
)]
async fn handle_patch_note_comment(commenter: CommenterOf<TripNoteItem>, body: Bytes) -> ApiResult {
    patch_comment_of::<_, TripNoteCommentPatch>(
        commenter,
        &body,
        ChangeNotification::Send,
        |patch| patch.read_at,
    )
    .await
}

/// Delete a comment on a note
///
/// As `deletePageComment`: by its author, and another's by the trip's admins only.
#[utoipa::path(
    delete,
    path = "/w/{workspaceId}/trips/{tripId}/notes/{noteId}/comments/{commentId}",
    operation_id = "deleteTripNoteComment",
    tag = tag::TRIPS,
    params(MemberWorkspaceId, TripId, TripNoteId, CommentId),
    responses((status = 204, description = "The comment is deleted.")),
)]
async fn handle_delete_note_comment(commenter: CommenterOf<TripNoteItem>) -> ApiResult {
    delete_comment_of(commenter, ChangeNotification::Send).await
}

/// Bring a deleted comment on a note back
#[utoipa::path(
    post,
    path = "/w/{workspaceId}/trips/{tripId}/notes/{noteId}/comments/{commentId}/restore",
    operation_id = "restoreTripNoteComment",
    tag = tag::TRIPS,
    params(MemberWorkspaceId, TripId, TripNoteId, CommentId),
    responses((status = 200, description = "The comment as it is again.", body = Block)),
)]
async fn handle_restore_note_comment(commenter: CommenterOf<TripNoteItem>) -> ApiResult {
    restore_comment_of(commenter).await
}

/// What a comment on a note said before
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/trips/{tripId}/notes/{noteId}/comments/{commentId}/versions",
    operation_id = "getTripNoteCommentVersions",
    tag = tag::TRIPS,
    params(MemberWorkspaceId, TripId, TripNoteId, CommentId),
    responses((status = 200, description = "The earlier versions, the first one first.", body = Vec<CommentVersion>)),
)]
async fn handle_get_note_comment_versions(note: ItemOf<TripNoteItem>) -> ApiResult {
    comment_versions_of(note).await
}

/// The versions kept of a note's body
///
/// As `getPageBodyVersions`: the newest first, without the bodies. For who reads the
/// trip.
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/trips/{tripId}/notes/{noteId}/body-versions",
    operation_id = "getTripNoteBodyVersions",
    tag = tag::TRIPS,
    params(MemberWorkspaceId, TripId, TripNoteId),
    responses((status = 200, description = "The versions, the newest first.", body = Vec<BodyVersion>)),
)]
async fn handle_get_note_body_versions(note: ItemOf<TripNoteItem>) -> ApiResult {
    body_versions_of(note).await
}

/// Keep a note's body as a version now
///
/// As `keepPageBodyVersion`, for the trip's editors.
#[utoipa::path(
    post,
    path = "/w/{workspaceId}/trips/{tripId}/notes/{noteId}/body-versions",
    operation_id = "keepTripNoteBodyVersion",
    tag = tag::TRIPS,
    params(MemberWorkspaceId, TripId, TripNoteId),
    responses((status = 200, description = "What was kept, or why nothing was.", body = KeptBodyVersion)),
)]
async fn handle_keep_note_body_version(note: ItemOf<TripNoteItem>) -> ApiResult {
    keep_body_version_of(note).await
}

/// One version kept of a note's body
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/trips/{tripId}/notes/{noteId}/body-versions/{version}",
    operation_id = "getTripNoteBodyVersion",
    tag = tag::TRIPS,
    params(MemberWorkspaceId, TripId, TripNoteId, TripNoteVersionNumber),
    responses((status = 200, description = "The version with its body.", body = BodyVersionContent)),
)]
async fn handle_get_note_body_version(note: ItemOf<TripNoteItem>) -> ApiResult {
    body_version_of(note).await
}

/// Go back to a version of a note's body
///
/// As `restorePageBodyVersion`, for the trip's editors: the body becomes the version's,
/// and who edits it now is sent it.
#[utoipa::path(
    post,
    path = "/w/{workspaceId}/trips/{tripId}/notes/{noteId}/body-versions/{version}/restore",
    operation_id = "restoreTripNoteBodyVersion",
    tag = tag::TRIPS,
    params(MemberWorkspaceId, TripId, TripNoteId, TripNoteVersionNumber),
    responses((status = 200, description = "The note as it is now.", body = TripNote)),
)]
async fn handle_restore_note_body_version(note: ItemOf<TripNoteItem>) -> ApiResult {
    restore_body_version_of(note).await
}
