//! Signed uploads (`/w/{workspaceId}/signed-uploads`): the browser sends a file to the
//! bucket itself, on URLs the server signs, when the file storage is S3 with a public URL
//! (`signedUploads` in the client configuration). The ask goes through the checks of a
//! TUS create; the commit makes the object a file of the board.

use std::collections::{BTreeMap, HashMap};

use axum::body::Bytes;
use axum::extract::Path;
use fvoci_model::Problem;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::super::contract::params::{MemberWorkspaceId, SignedUploadId};
use super::super::contract::tag;
use super::super::workspace::{InContainer, InWorkspace};
use super::super::{
    ApiResult, Delegated, Write, created, decode_object, json_response, no_content,
    require_container_permission,
};
use super::{DENIAL, validate_create_request};
use crate::app::{App, SignedUrls};
use crate::error::AppError;
use crate::permissions::ContainerPermission;
use crate::storage::SignedRequest;

/// The signed upload routes, which take JSON behind the session body limit.
pub(in crate::api) fn routes() -> OpenApiRouter<App> {
    OpenApiRouter::new()
        .routes(routes!(handle_open_signed_upload))
        .routes(routes!(handle_sign_signed_upload))
        .routes(routes!(handle_commit_signed_upload))
        .routes(routes!(handle_cancel_signed_upload))
}

/// Refuses `ws`'s user the upload `upload_id` unless they may still change its board's
/// cards: the board's permissions may have changed since it was opened.
async fn require_upload_board(ws: &InWorkspace, upload_id: &str) -> Result<(), AppError> {
    let board = ws
        .app
        .signed_upload_board(&ws.caller.user_id, upload_id)
        .await?;
    require_container_permission(
        &ws.app,
        &ws.caller.user_id,
        &board,
        ContainerPermission::ManageCards,
        DENIAL,
    )
    .await
}

/// A file the browser means to send to the bucket itself.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct NewSignedUpload {
    /// The board the file goes to.
    container_id: String,
    /// The file's name.
    name: String,
    /// The file's exact length in bytes; at least 1.
    size: u64,
    /// The file's type, at most 255 bytes. One no header can carry is signed as
    /// `application/octet-stream`; the `PUT` sends the type the answer names.
    #[serde(default)]
    content_type: String,
}

/// A request the browser sends to the bucket: a `PUT` of the file's bytes, or of a part.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct SignedPut {
    /// The part it sends, from 1; 0 for the whole file.
    part_number: usize,
    /// The signed URL. It is a secret for its life: it is not logged or reported.
    url: String,
    /// The headers to send with exactly these values. `Content-Length` is the file's or
    /// the part's length, and the store refuses any other.
    headers: BTreeMap<String, String>,
    /// When the URL stops being good, in milliseconds since the Unix epoch.
    expires_at: i64,
}

/// Shown, its URL carries no signature or key, as [`SignedRequest`] shows its.
impl std::fmt::Debug for SignedPut {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let request = SignedRequest {
            url: self.url.clone(),
            headers: self.headers.clone().into_iter().collect(),
        };
        f.debug_struct("SignedPut")
            .field("part_number", &self.part_number)
            .field("request", &request)
            .field("expires_at", &self.expires_at)
            .finish()
    }
}

impl SignedPut {
    fn of(part_number: usize, request: SignedRequest, expires_at: i64) -> Self {
        Self {
            part_number,
            url: request.url,
            headers: request.headers.into_iter().collect(),
            expires_at,
        }
    }
}

/// A signed upload as the server opened it.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct OpenedSignedUpload {
    /// The upload's identifier, which its URLs and its commit name.
    id: String,
    /// The type the `PUT` of the whole file sends.
    content_type: String,
    /// The length of every part but the last.
    part_size: u64,
    /// How many parts the file is sent in: 1 is the `PUT` of the whole file in `put`;
    /// more are signed with `signSignedUpload`.
    part_count: usize,
    /// When URLs stop being signed for it, in milliseconds since the Unix epoch.
    expires_at: i64,
    /// The `PUT` of the whole file, for a file of one part.
    put: Option<SignedPut>,
}

/// The parts to sign.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct SignParts {
    /// Part numbers from 1, at most 32; none for the `PUT` of a file of one part.
    #[serde(default)]
    parts: Vec<usize>,
}

/// URLs signed for an upload.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct SignedPuts {
    /// One request for each part asked for, in the order asked.
    requests: Vec<SignedPut>,
}

impl From<SignedUrls> for SignedPuts {
    fn from(urls: SignedUrls) -> Self {
        let expires_at = urls.expires_at;
        Self {
            requests: urls
                .requests
                .into_iter()
                .map(|(number, request)| SignedPut::of(number, request, expires_at))
                .collect(),
        }
    }
}

/// The commit of a signed upload.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct CommitSignedUpload {
    /// The `ETag` the bucket answered each part's `PUT` with, in part order; none for a
    /// file sent whole.
    #[serde(default)]
    etags: Vec<String>,
}

/// The file a signed upload was made.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct SignedFile {
    /// The file's stored identifier, as `Fvoci-File-Id` gives it for a TUS upload.
    file_id: String,
    /// The file's name.
    name: String,
}

/// Open a signed upload
///
/// Opens an upload the browser sends to the bucket itself, through the checks of
/// `tusCreate`: the member must be able to change the board's cards, the file must be
/// within the largest file and the organization's storage, and the user's open uploads
/// within their limits. A file of one part comes with the signed `PUT` of the whole file;
/// it sends `If-None-Match: *`, so the store takes it once. 404 when the server signs no
/// uploads (`signedUploads` is false): then files go through `tusCreate`.
#[utoipa::path(
    post,
    path = "/w/{workspaceId}/signed-uploads",
    operation_id = "openSignedUpload",
    tag = tag::FILES,
    params(MemberWorkspaceId),
    request_body = NewSignedUpload,
    responses(
        (status = 201, description = "The upload, and the `PUT` of a file of one part.", body = OpenedSignedUpload),
        (status = 413, description = "The file exceeds the largest file (`file_too_large`).", body = Problem, content_type = "application/problem+json"),
        (status = 429, description = "Upload limit reached (`too_many_uploads`, `uploads_pending` or `server_uploads_pending`).", body = Problem, content_type = "application/problem+json"),
        (status = 507, description = "Organization storage quota is full (`reason` is `storage_full`).", body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn handle_open_signed_upload(
    Delegated(InContainer(ws), ..): Delegated<Write, InContainer>,
    Path(workspace_id): Path<String>,
    body: Bytes,
) -> ApiResult {
    let new: NewSignedUpload = decode_object(&body)?;
    let meta = HashMap::from([
        ("filename".to_owned(), new.name),
        ("contentType".to_owned(), new.content_type),
        ("containerId".to_owned(), new.container_id),
        ("purpose".to_owned(), "file".to_owned()),
    ]);
    let req = validate_create_request(&ws, &workspace_id, new.size, meta).await?;
    let opened = ws.app.open_signed_upload(&ws.caller.user_id, req).await?;
    let put_expires_at = opened.put_expires_at;
    Ok(created(&OpenedSignedUpload {
        id: opened.upload.id,
        content_type: opened.upload.content_type,
        part_size: opened.part_size,
        part_count: opened.part_count,
        expires_at: opened.upload.expires_at,
        put: opened.put.map(|put| SignedPut::of(0, put, put_expires_at)),
    }))
}

/// Sign URLs of a signed upload
///
/// Signs the `PUT` of each part named, at most 32 at once, or with none the `PUT` of a
/// file of one part again. Each URL is good for five minutes. 404 when the upload is not
/// the user's, is closed or under a commit, or URLs are no longer signed for it.
#[utoipa::path(
    post,
    path = "/w/{workspaceId}/signed-uploads/{uploadId}/urls",
    operation_id = "signSignedUpload",
    tag = tag::FILES,
    params(MemberWorkspaceId, SignedUploadId),
    request_body = SignParts,
    responses((status = 200, description = "The signed requests.", body = SignedPuts)),
)]
async fn handle_sign_signed_upload(
    Delegated(InContainer(ws), ..): Delegated<Write, InContainer>,
    Path((_, upload_id)): Path<(String, String)>,
    body: Bytes,
) -> ApiResult {
    let SignParts { parts } = decode_object(&body)?;
    require_upload_board(&ws, &upload_id).await?;
    let urls = ws
        .app
        .sign_signed_upload(&ws.caller.user_id, &upload_id, &parts)
        .await?;
    Ok(json_response(&SignedPuts::from(urls)))
}

/// Commit a signed upload
///
/// Makes the object the browser sent a file of the board. The server completes a file
/// sent in parts with their `ETag`s, then reads the object once: its length must be the
/// one asked for, and its text is read as for `tusPatch`. The file is recorded with its
/// content, which the organization stores once. Any other object is refused with 409 and
/// removed, and the upload is closed. The parts the first commit names are the upload's:
/// a commit that names others is refused with 409, and the upload stays open. A commit
/// sent again after one that made the file answers with the same file; one that met no
/// answer, or 429 or a fault of the server's, is sent again as it was.
#[utoipa::path(
    post,
    path = "/w/{workspaceId}/signed-uploads/{uploadId}/commit",
    operation_id = "commitSignedUpload",
    tag = tag::FILES,
    params(MemberWorkspaceId, SignedUploadId),
    request_body = CommitSignedUpload,
    responses(
        (status = 200, description = "The file the upload was made.", body = SignedFile),
        (status = 400, description = "The parts are not as many as the file has; the upload is closed.", body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "The object is not the file asked for and the upload is closed, or the parts are not those the first commit named.", body = Problem, content_type = "application/problem+json"),
        (status = 429, description = "Another commit holds the upload, or as many commits are at work as the server lets in (`uploads_busy`; retry after `Retry-After`).", body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn handle_commit_signed_upload(
    Delegated(InContainer(ws), ..): Delegated<Write, InContainer>,
    Path((_, upload_id)): Path<(String, String)>,
    body: Bytes,
) -> ApiResult {
    let CommitSignedUpload { etags } = decode_object(&body)?;
    require_upload_board(&ws, &upload_id).await?;
    let file = ws
        .app
        .commit_signed_upload(&ws.caller.user_id, &upload_id, etags)
        .await?;
    Ok(json_response(&SignedFile {
        file_id: file.file_id,
        name: file.name,
    }))
}

/// Cancel a signed upload
///
/// Gives up an upload that was not committed: it no longer counts against the user's
/// open uploads or the organization's storage, and what was sent to the bucket is
/// removed once its URLs have ended. An upload committed or closed already is left as it
/// is. It is given up under the workspace it was opened in, whatever became of its board
/// since: 404 under another, or by a token that does not reach it. 429 (`uploads_busy`)
/// while a commit holds it. 204 says it is closed: a cancel that failed is sent again.
#[utoipa::path(
    delete,
    path = "/w/{workspaceId}/signed-uploads/{uploadId}",
    operation_id = "cancelSignedUpload",
    tag = tag::FILES,
    params(MemberWorkspaceId, SignedUploadId),
    responses(
        (status = 204, description = "The upload is given up."),
        (status = 429, description = "A commit holds the upload (`uploads_busy`; retry after `Retry-After`).", body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn handle_cancel_signed_upload(
    Delegated(InContainer(ws), ..): Delegated<Write, InContainer>,
    Path((_, upload_id)): Path<(String, String)>,
) -> ApiResult {
    ws.app
        .cancel_signed_upload(&ws.caller.user_id, &upload_id)
        .await?;
    Ok(no_content())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_signed_put_shown_carries_no_signature_or_key() {
        let url = "https://bucket.example/blobs/7?X-Amz-Credential=AKIDEXAMPLE%2F20261211\
                   &X-Amz-Security-Token=TemporaryToken&X-Amz-Signature=5d672d79c15b13162d9279b0";
        let request = SignedRequest {
            url: url.to_owned(),
            headers: vec![("If-None-Match".to_owned(), "*".to_owned())],
        };
        let opened = OpenedSignedUpload {
            id: "an-upload".to_owned(),
            content_type: "text/plain".to_owned(),
            part_size: 1,
            part_count: 1,
            expires_at: 2,
            put: Some(SignedPut::of(0, request.clone(), 1)),
        };
        let puts = SignedPuts {
            requests: vec![SignedPut::of(1, request, 1)],
        };
        for shown in [format!("{opened:?}"), format!("{puts:?}")] {
            assert!(shown.contains("https://bucket.example/blobs/7"), "{shown}");
            for of_the_query in ["AKIDEXAMPLE", "TemporaryToken", "5d672d79c15b13162d9279b0"] {
                assert!(!shown.contains(of_the_query), "the query is shown");
            }
        }
    }
}
