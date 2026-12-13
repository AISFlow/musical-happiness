//! Personal-space-only Day One (`.zip` JSON + `photos/`) diary import route.

use axum::body::Bytes;
use fvoci_model::{ContainerKind, OrgKind, Problem, UploadPurpose};
use serde::Deserialize;
use utoipa::ToSchema;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::api::contract::params::OwnWorkspaceId;
use crate::api::contract::tag;
use crate::api::workspace::InDiary;
use crate::api::{ApiResult, decode_object, json_response};
use crate::app::{App, CREATE_ENTRY_DENIED, ImportSummary};
use crate::error::{AppError, Reason};
use crate::permissions::ContainerPermission;

/// Request body for importing a Day One `.zip` export into a personal-space diary.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ImportDiaryDayOneRequest {
    /// Identifier of the target `diary` container in the caller's personal space.
    diary_id: String,
    /// Completed TUS upload identifier (`purpose=import`) holding the Day One `.zip`.
    upload_id: String,
}

pub(super) fn routes() -> OpenApiRouter<App> {
    OpenApiRouter::new().routes(routes!(handle_import_diary_day_one))
}

/// Import a Day One `.zip` export into a personal diary
///
/// Imports entries and `photos/*` from a Day One `.zip` archive uploaded via TUS v1.0.0
/// (`purpose=import`) into `diaryId` in the authenticated user's own personal space.
/// Refused outside the caller's personal space (`403` `personal_space_only` / `404`) and without a password-confirmed
/// session (`401` `password_sign_in_required`). Multiple entries on the same local date
/// or entries landing on a date that already has diary text append cleanly beneath an
/// `HH:MM` divider without overwriting existing diary text.
#[utoipa::path(
    post,
    path = "/w/{workspaceId}/diaries/import",
    operation_id = "importDiaryDayOne",
    tag = tag::DIARIES,
    params(OwnWorkspaceId),
    request_body = ImportDiaryDayOneRequest,
    responses(
        (
            status = 200,
            description = "Summary of the diary entries and photos imported.",
            body = ImportSummary,
        ),
        (
            status = 507,
            description = "Personal space storage quota is full (`reason` is `storage_full`).",
            body = Problem,
            content_type = "application/problem+json",
        ),
    ),
)]
async fn handle_import_diary_day_one(InDiary(ws): InDiary, body: Bytes) -> ApiResult {
    if ws.kind != OrgKind::Personal {
        return Err(AppError::forbidden(
            "Day One imports are permitted only in a personal-space diary",
        )
        .with_reason(Reason::PersonalSpaceOnly));
    }
    let user_id = ws.caller.user_id.clone();
    let ImportDiaryDayOneRequest {
        diary_id,
        upload_id,
    } = decode_object(&body)?;
    let diary_id = diary_id.trim().to_owned();
    if diary_id.is_empty() {
        return Err(AppError::bad_request("diaryId must not be empty").with_field("diaryId"));
    }

    let reached = ws.app.reach(&user_id, &diary_id).await?;
    let diary = reached.require(ContainerPermission::ManageCards, CREATE_ENTRY_DENIED)?;
    if diary.kind != ContainerKind::Diary || diary.workspace_id != ws.workspace_id {
        return Err(AppError::not_found("diary"));
    }

    let preview = ws.app.workspace_upload(&upload_id, &user_id).await?;
    if preview.closed_at.is_some() {
        return Err(AppError::not_found("upload"));
    }
    if preview.purpose != UploadPurpose::Import {
        return Err(
            AppError::bad_request("the upload is for a file, not an archive import")
                .with_field("uploadId"),
        );
    }

    let slot = ws.app.start_import(&user_id)?;
    let (upload, archive_path) = ws
        .app
        .claim_import_upload(&upload_id, &user_id, &ws.workspace_id)
        .await?;
    let app = ws.app.clone();
    let summary = ws
        .app
        .spawn_tracked(async move {
            let import = app.import_dayone_upload(&upload, &archive_path, &diary_id);
            slot.hold(Box::pin(import)).await
        })
        .await
        .map_err(|error| AppError::internal(format_args!("diary import task failed: {error}")))?
        .map_err(AppError::outside_the_request)?;
    Ok(json_response(&summary))
}
