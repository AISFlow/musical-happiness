//! Importing a document as a page: the multipart form, read within its bounds, and the
//! page made of the file.

use axum::extract::multipart::{Field, MultipartRejection};
use axum::extract::{Multipart, Path};
use axum::http::HeaderMap;
use axum::http::header::CONTENT_LENGTH;
use fvoci_model::{Page, Problem};
use unicode_normalization::UnicodeNormalization as _;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::super::contract::bodies::ImportPageForm;
use super::super::contract::params::{MemberWorkspaceId, WikiId};
use super::super::contract::tag;
use super::super::file_part::file_name_of;
use super::super::files::NOT_MULTIPART;
use super::super::limits;
use super::super::workspace::InWiki;
use super::super::{ApiResult, created};
use super::super::{Delegated, Write};
use crate::app::{App, CREATE_PAGE_DENIED};
use crate::error::{AppError, Reason};
use crate::permissions::ContainerPermission;

use super::LOG_TARGET;

/// Upload routes under wikis whose request bodies are bounded by document import limits.
pub(in crate::api) fn upload_routes() -> OpenApiRouter<App> {
    OpenApiRouter::new().routes(routes!(handle_import_page))
}

const IMPORT_FILE_FIELD: &str = "file";
const NO_IMPORT_FILE_PART: &str = "the request has no part named `file` with a file name";
const IMPORT_FORM_ALLOWANCE: u64 = 128 * 1024;
const MAX_IMPORT_FIELDS: usize = 16;
const MAX_IMPORT_TITLE_BYTES: usize = 64 * 1024;
const MAX_IMPORT_PARENT_ID_BYTES: usize = 256;

/// Parsed fields from an `importPage` multipart form.
struct ImportFormData {
    filename: String,
    bytes: Vec<u8>,
    title: Option<String>,
    parent_id: String,
}

/// Import a document file as a wiki page
///
/// Converts an uploaded `.hwp`, `.hwpx`, or `.docx` document into an editable wiki page
/// (extracting headings, paragraphs, and tables into a validated page body) and inserts it
/// at the top of the wiki or below `parentId`. For editors of the wiki.
///
/// The request is a `multipart/form-data` form whose part `file` carries the document and
/// its name, read as `uploadFile` reads one, with optional `parentId` and
/// `title` text parts. When `title` is omitted or blank, the page title is derived from the
/// file name without its extension. Files larger than the extraction limit (32 MiB, or
/// `maxFileBytes` where smaller) are refused with 413 (`file_too_large`).
///
/// Encrypted, password-protected, DRM-protected, or distribution-locked documents are
/// refused with 422 (`document_encrypted`); files that are not `.hwp`, `.hwpx`, or `.docx`
/// are refused with 422 (`document_unsupported`); corrupt, truncated, or over-limit
/// documents are refused with 422 (`document_unreadable`). Tree limits (`page_too_deep`,
/// `too_many_pages`) and invalid `parentId` or `title` values are refused with 400.
#[utoipa::path(
    post,
    path = "/w/{workspaceId}/wikis/{wikiId}/pages/import",
    operation_id = "importPage",
    tag = tag::WIKIS,
    params(MemberWorkspaceId, WikiId),
    request_body(content = ImportPageForm, content_type = "multipart/form-data"),
    responses(
        (status = 201, description = "The page that was made from the document.", body = Page),
        (
            status = 422,
            description = "The uploaded document cannot be processed (`document_encrypted`, `document_unsupported`, or `document_unreadable`).",
            body = Problem,
            content_type = "application/problem+json",
        ),
    ),
)]
async fn handle_import_page(
    Delegated(InWiki(ws), ..): Delegated<Write, InWiki>,
    Path((_, wiki_id)): Path<(String, String)>,
    headers: HeaderMap,
    multipart: Result<Multipart, MultipartRejection>,
) -> ApiResult {
    let on = ws.app.reach(&ws.caller.user_id, &wiki_id).await?;
    on.require(ContainerPermission::ManageCards, CREATE_PAGE_DENIED)?;

    let max_bytes = u64::try_from(crate::file_text::MAX_EXTRACT_INPUT_BYTES)
        .unwrap_or(u64::MAX)
        .min(ws.app.file_limits().await?.largest_file);
    let mut multipart = multipart.map_err(|_| AppError::bad_request(NOT_MULTIPART))?;
    let declared = headers
        .get(CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<u64>().ok());
    if declared.is_some_and(|length| length > max_bytes.saturating_add(IMPORT_FORM_ALLOWANCE)) {
        if !limits::waits_to_send(&headers) {
            limits::discard(&mut multipart, 0).await;
        }
        return Err(AppError::payload_too_large(max_bytes).with_reason(Reason::FileTooLarge));
    }

    let form = match read_import_form(&mut multipart, max_bytes).await {
        Ok(form) => form,
        Err(error) => {
            limits::discard(&mut multipart, 0).await;
            return Err(error);
        }
    };
    let page = ws
        .app
        .import_document_page(&on, form.bytes, &form.filename, form.title, form.parent_id)
        .await?;
    tracing::debug!(target: LOG_TARGET, wiki_id, page_id = %page.id, user_id = on.user_id(), "ImportPage");
    Ok(created(&page))
}

async fn read_import_form(
    multipart: &mut Multipart,
    max_file_bytes: u64,
) -> Result<ImportFormData, AppError> {
    let mut file_part: Option<(String, Vec<u8>)> = None;
    let mut title: Option<String> = None;
    let mut parent_id = String::new();
    let mut fields_seen = 0_usize;

    loop {
        let field = tokio::time::timeout(crate::app::PART_IDLE_TIMEOUT, multipart.next_field())
            .await
            .map_err(|_| AppError::bad_request("the upload timed out waiting for data"))?
            .map_err(|error| AppError::bad_request(error.to_string()))?;
        let Some(field) = field else {
            break;
        };
        fields_seen += 1;
        if fields_seen > MAX_IMPORT_FIELDS {
            return Err(AppError::bad_request("too many multipart form fields"));
        }
        match field.name() {
            Some(IMPORT_FILE_FIELD) => {
                if file_part.is_some() {
                    return Err(AppError::bad_request(
                        "the form carries more than one `file` part",
                    )
                    .with_parameter(IMPORT_FILE_FIELD));
                }
                let Some(filename) = file_name_of(&field, IMPORT_FILE_FIELD)? else {
                    return Err(AppError::bad_request(NO_IMPORT_FILE_PART)
                        .with_parameter(IMPORT_FILE_FIELD));
                };
                let bytes = read_file_field_bounded(field, max_file_bytes).await?;
                file_part = Some((filename.into_string(), bytes));
            }
            Some("title") => {
                let raw = read_text_field_bounded(field, MAX_IMPORT_TITLE_BYTES, "title").await?;
                title = Some(raw.nfc().collect());
            }
            Some("parentId") => {
                parent_id =
                    read_text_field_bounded(field, MAX_IMPORT_PARENT_ID_BYTES, "parentId").await?;
            }
            _ => {
                let _ = read_text_field_bounded(field, MAX_IMPORT_TITLE_BYTES, "field").await?;
            }
        }
    }

    let Some((filename, bytes)) = file_part else {
        return Err(AppError::bad_request(NO_IMPORT_FILE_PART).with_parameter(IMPORT_FILE_FIELD));
    };
    Ok(ImportFormData {
        filename,
        bytes,
        title,
        parent_id,
    })
}

pub(in crate::api) async fn read_file_field_bounded(
    mut field: Field<'_>,
    max_bytes: u64,
) -> Result<Vec<u8>, AppError> {
    let mut out = Vec::new();
    let mut received = 0_u64;
    while let Some(chunk) = tokio::time::timeout(crate::app::PART_IDLE_TIMEOUT, field.chunk())
        .await
        .map_err(|_| AppError::bad_request("the upload timed out waiting for data"))?
        .map_err(|_| AppError::bad_request("the file could not be read"))?
    {
        received = received.saturating_add(u64::try_from(chunk.len()).unwrap_or(u64::MAX));
        if received > max_bytes {
            return Err(AppError::payload_too_large(max_bytes).with_reason(Reason::FileTooLarge));
        }
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}

pub(in crate::api) async fn read_text_field_bounded(
    mut field: Field<'_>,
    max_bytes: usize,
    name: &str,
) -> Result<String, AppError> {
    let mut out = Vec::new();
    while let Some(chunk) = tokio::time::timeout(crate::app::PART_IDLE_TIMEOUT, field.chunk())
        .await
        .map_err(|_| AppError::bad_request("the upload timed out waiting for data"))?
        .map_err(|_| AppError::bad_request("the form field could not be read"))?
    {
        if out.len().saturating_add(chunk.len()) > max_bytes {
            return Err(
                AppError::bad_request(format_args!("the form field `{name}` is too long"))
                    .with_field(name),
            );
        }
        out.extend_from_slice(&chunk);
    }
    String::from_utf8(out).map_err(|_| {
        AppError::bad_request(format_args!("the form field `{name}` is not valid UTF-8"))
            .with_field(name)
    })
}
