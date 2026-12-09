//! An uploaded archive imported into a workspace, by `importArchive` and by
//! `importObsidianVault`.

use crate::api::workspace::InWorkspace;
use crate::api::{ApiResult, json_response};
use crate::app::{ImportFormat, NoteImport};
use crate::error::AppError;
use fvoci_model::UploadPurpose;

/// Imports the upload `upload_id` of the caller, of `format` (its notes laid out as
/// `notes` asks), into the workspace of `ws`, as `importArchive` does; answers what it made.
pub(super) async fn import_uploaded(
    ws: InWorkspace,
    upload_id: &str,
    format: ImportFormat,
    notes: NoteImport,
) -> ApiResult {
    let user_id = ws.caller.user_id.clone();
    // Ownership, workspace, liveness and purpose come BEFORE an import slot: another user's
    // upload is 404 even when the server is busy, and a 429 never closes the caller's upload.
    let preview = ws.app.workspace_upload(upload_id, &user_id).await?;
    if preview.closed_at.is_some() {
        return Err(AppError::not_found("upload"));
    }
    if preview.purpose != UploadPurpose::Import {
        return Err(
            AppError::bad_request("the upload is for a file, not an archive import")
                .with_field("uploadId"),
        );
    }
    // Refused, the upload stays: the import can be asked for again.
    let slot = ws.app.start_import(&user_id)?;
    let (upload, archive_path) = ws
        .app
        .claim_import_upload(upload_id, &user_id, &ws.workspace_id)
        .await?;
    let app = ws.app.clone();
    // Run inside `spawn_tracked` so a client disconnect mid-import never drops an
    // in-flight S3 multipart upload or leaves staged objects uncleaned.
    let summary = ws
        .app
        .spawn_tracked(async move {
            let _slot = slot;
            app.import_upload_grouped(&upload, &archive_path, format, notes)
                .await
        })
        .await
        .map_err(|error| AppError::internal(format_args!("import task failed: {error}")))?
        .map_err(AppError::outside_the_request)?;
    Ok(json_response(&summary))
}
