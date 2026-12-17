//! HTTP routes of a trip as a workbook: the template, a trip's export, a new trip from a
//! workbook, and a workbook written over a trip. The workbook has two sheets, the notes
//! (`1_일정_노트`) and the money (`2_경비_정산`), after a sheet of help (`00_안내`) that is
//! never read.

use axum::extract::multipart::{Field, MultipartRejection};
use axum::extract::{DefaultBodyLimit, Multipart, Path};
use axum::http::HeaderMap;
use axum::http::header::CONTENT_LENGTH;
use fvoci_model::TripImportResult;
use utoipa::ToSchema;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::contract::bodies::Binary;
use super::contract::params::{AcceptLanguage, MemberWorkspaceId, TripId};
use super::contract::tag;
use super::file_part::file_name_of;
use super::large_bodies::slot_pace::SlotPace;
use super::limits;
use super::trip_geo::attachment_response;
use super::workspace::InTrip;
use super::{ApiResult, accept_language, created, json_response};
use crate::app::{App, MAX_XLSX_UPLOAD_BYTES, trip_template_xlsx};
use crate::error::{AppError, Reason};

const XLSX_TYPE: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet";
const IMPORT_FILE_FIELD: &str = "file";
const MAX_IMPORT_FIELDS: usize = 8;
const MAX_IMPORT_TITLE_BYTES: usize = 1024;
const IMPORT_FORM_ALLOWANCE: u64 = 64 * 1024;

pub(super) fn routes() -> OpenApiRouter<App> {
    OpenApiRouter::new()
        .routes(routes!(handle_download_trip_template_xlsx))
        .routes(routes!(handle_export_trip_xlsx))
}

pub(super) fn upload_routes() -> OpenApiRouter<App> {
    OpenApiRouter::new()
        .routes(routes!(handle_import_trip_xlsx))
        .routes(routes!(handle_replace_trip_from_xlsx))
        .layer(DefaultBodyLimit::max(
            MAX_XLSX_UPLOAD_BYTES + usize::try_from(IMPORT_FORM_ALLOWANCE).unwrap_or(65_536),
        ))
}

/// Multipart form of a trip's workbook.
#[derive(Debug, ToSchema)]
#[schema(rename_all = "camelCase")]
#[expect(dead_code, reason = "describes the multipart upload body in OpenAPI")]
pub(crate) struct ImportTripXlsxForm {
    /// The `.xlsx` workbook file (at most 32 MiB).
    #[schema(value_type = String, format = Binary)]
    file: Vec<u8>,
    /// The new trip's title when the workbook gives none (used by `importTripXlsx`).
    #[schema(nullable = false)]
    title: Option<String>,
}

/// The trip workbook template
///
/// A workbook of the two sheets a trip is read from: `1_일정_노트` with an overview, a
/// day and the Plan B, and `2_경비_정산` with the settings, travelers and expenses
/// headers, after `00_안내`, which says how to fill them in and is never read. A guest
/// of the workspace is answered as for no workspace (404).
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/trips/template.xlsx",
    operation_id = "downloadTripTemplateXlsx",
    tag = tag::TRIPS,
    params(MemberWorkspaceId),
    responses((status = 200, description = "The template workbook.", body = inline(Binary), content_type = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet")),
)]
async fn handle_download_trip_template_xlsx(InTrip(ws): InTrip) -> ApiResult {
    // A guest makes no trip: the workspace is not there for one.
    ws.require_no_guest()?;
    let bytes = trip_template_xlsx()?;
    attachment_response(XLSX_TYPE, "trip-template.xlsx", bytes)
}

/// Export a trip as a workbook
///
/// The trip in the template's shape, its notes as their editors have them now: a row
/// for each note and each line of it, then its settings, travelers and expenses. A text
/// that a spreadsheet would read as a formula (`=`, `+`, `-`, `@`, a tab, a carriage
/// return first) is written after an apostrophe, which an import takes away. For who
/// reads the trip.
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/trips/{tripId}/export.xlsx",
    operation_id = "exportTripXlsx",
    tag = tag::TRIPS,
    params(MemberWorkspaceId, TripId),
    responses((status = 200, description = "The trip's workbook.", body = inline(Binary), content_type = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet")),
)]
async fn handle_export_trip_xlsx(
    InTrip(ws): InTrip,
    Path((_, trip_id)): Path<(String, String)>,
) -> ApiResult {
    let (filename, bytes) = ws
        .app
        .export_trip_xlsx(&trip_id, &ws.caller.user_id)
        .await?;
    attachment_response(XLSX_TYPE, &filename, bytes)
}

/// Make a trip of a workbook
///
/// Reads a workbook of the template's shape (at most 32 MiB compressed and 32 MiB
/// decompressed) into a new trip, its notes, travelers and expenses, in one
/// transaction; a workbook without notes gives the starter notes. Rows that are refused
/// are skipped and said in `warnings`. Malformed files or ZIP bombs are 422. Guests are
/// refused (403).
///
/// It is an import as `importArchive` is: a user runs one import at a time, and the
/// server as many as its setting `max_concurrent_imports` (2 unless set). Over either it
/// is 429 with the reason `import_running` or `server_imports_busy`, before the workbook
/// is read.
#[utoipa::path(
    post,
    path = "/w/{workspaceId}/trips/import-xlsx",
    operation_id = "importTripXlsx",
    tag = tag::TRIPS,
    params(MemberWorkspaceId, AcceptLanguage),
    request_body(content = ImportTripXlsxForm, content_type = "multipart/form-data"),
    responses((status = 201, description = "The trip made and what was written.", body = TripImportResult)),
)]
async fn handle_import_trip_xlsx(
    InTrip(ws): InTrip,
    headers: HeaderMap,
    multipart: Result<Multipart, MultipartRejection>,
) -> ApiResult {
    // Who may not import, or not now, is told so before the workbook is read.
    let slot = match ws
        .require_container_maker("access denied to import trip")
        .and_then(|()| ws.app.start_import(&ws.caller.user_id))
    {
        Ok(slot) => slot,
        Err(err) => return Err(refuse_unread(&headers, multipart, err).await),
    };
    let (filename, bytes, title) = read_upload(&headers, multipart).await?;
    let fallback_title = title
        .filter(|t| !t.trim().is_empty())
        .unwrap_or_else(|| fallback_title_from_filename(&filename));
    let result = ws
        .app
        .import_trip_xlsx(
            &ws.workspace_id,
            &ws.caller.user_id,
            bytes,
            fallback_title,
            accept_language(&headers),
            slot,
        )
        .await?;
    Ok(created(&result))
}

/// Write a workbook over a trip
///
/// Reads a workbook of the template's shape, which must have both sheets (422
/// otherwise), and writes it over the trip in one transaction under the trip's lock:
/// its dates, currencies, rates and budget; its travelers and expenses anew; and its
/// notes, each over the trip's note of the same section and day, the rest added, and
/// the trip's notes the workbook has none for moved to the trash. What the notes'
/// editors typed is written first and kept as a version, and they are sent the new
/// bodies. An untitled trip adopts the workbook's title (or a non-template filename
/// stem); a named trip keeps its title, and every trip keeps its privacy settings and
/// the settings the workbook leaves out. A workbook with two sheets of notes or of
/// money is 422, and so is one whose note's lines cannot be its body, or that changes
/// the home currency of a trip with a budget without saying the budget. Requires
/// editor access, checked again where the workbook is written (404 for an editor
/// demoted or removed meanwhile); an import as `importTripXlsx` is.
#[utoipa::path(
    put,
    path = "/w/{workspaceId}/trips/{tripId}/import-xlsx",
    operation_id = "replaceTripFromXlsx",
    tag = tag::TRIPS,
    params(MemberWorkspaceId, TripId),
    request_body(content = ImportTripXlsxForm, content_type = "multipart/form-data"),
    responses((status = 200, description = "The trip and what was written.", body = TripImportResult)),
)]
async fn handle_replace_trip_from_xlsx(
    InTrip(ws): InTrip,
    Path((_, trip_id)): Path<(String, String)>,
    headers: HeaderMap,
    multipart: Result<Multipart, MultipartRejection>,
) -> ApiResult {
    // Who may not write over the trip, or not now, is told so before the workbook is read.
    let user_id = &ws.caller.user_id;
    let ready = match ws.app.trip_to_write_over(&trip_id, user_id).await {
        Ok(on) => ws.app.start_import(user_id).map(|slot| (on, slot)),
        Err(err) => Err(err),
    };
    let (on, slot) = match ready {
        Ok(ready) => ready,
        Err(err) => return Err(refuse_unread(&headers, multipart, err).await),
    };
    let (filename, bytes, _) = read_upload(&headers, multipart).await?;
    let fallback_title = fallback_title_from_filename(&filename);
    let result = ws
        .app
        .replace_trip_from_xlsx(&on, bytes, fallback_title, slot)
        .await?;
    Ok(json_response(&result))
}

/// `refused`, sent after the form of the request is read to be thrown away, unless the
/// client waits to be told it may send it (`Expect: 100-continue`): none of it is kept.
async fn refuse_unread(
    headers: &HeaderMap,
    multipart: Result<Multipart, MultipartRejection>,
    refused: AppError,
) -> AppError {
    if let Ok(mut multipart) = multipart
        && !limits::waits_to_send(headers)
    {
        limits::discard(&mut multipart, 0).await;
    }
    refused
}

/// The workbook a form carries, its name and the title it gives, refused past
/// [`MAX_XLSX_UPLOAD_BYTES`] before it is read when the request says its length.
async fn read_upload(
    headers: &HeaderMap,
    multipart: Result<Multipart, MultipartRejection>,
) -> Result<(String, Vec<u8>, Option<String>), AppError> {
    let max_bytes = u64::try_from(MAX_XLSX_UPLOAD_BYTES).unwrap_or(u64::MAX);
    let mut multipart =
        multipart.map_err(|_| AppError::bad_request("expected multipart/form-data body"))?;
    let declared = headers
        .get(CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<u64>().ok());
    if declared.is_some_and(|len| len > max_bytes.saturating_add(IMPORT_FORM_ALLOWANCE)) {
        if !limits::waits_to_send(headers) {
            limits::discard(&mut multipart, 0).await;
        }
        return Err(AppError::payload_too_large(max_bytes).with_reason(Reason::FileTooLarge));
    }
    // The import's slot is held from here: the workbook comes at a large body's pace.
    let mut pace = SlotPace::start();
    match read_xlsx_form(&mut multipart, max_bytes, &mut pace).await {
        Ok(data) => Ok(data),
        Err(err) => {
            limits::discard(&mut multipart, 0).await;
            Err(err)
        }
    }
}

async fn read_xlsx_form(
    multipart: &mut Multipart,
    max_file_bytes: u64,
    pace: &mut SlotPace,
) -> Result<(String, Vec<u8>, Option<String>), AppError> {
    let mut file_part: Option<(String, Vec<u8>)> = None;
    let mut title: Option<String> = None;
    let mut seen = 0_usize;
    while let Some(field) = pace
        .wait_for(multipart.next_field())
        .await?
        .map_err(|err| AppError::bad_request(err.to_string()))?
    {
        seen += 1;
        if seen > MAX_IMPORT_FIELDS {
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
                    return Err(AppError::bad_request("missing `file` upload part")
                        .with_parameter(IMPORT_FILE_FIELD));
                };
                let bytes = read_bounded_bytes(field, max_file_bytes, pace).await?;
                file_part = Some((filename.into_string(), bytes));
            }
            Some("title") => {
                let limit = u64::try_from(MAX_IMPORT_TITLE_BYTES).unwrap_or(1024);
                let raw = read_bounded_bytes(field, limit, pace).await?;
                title = Some(String::from_utf8(raw).map_err(|_| {
                    AppError::bad_request("`title` must be valid UTF-8").with_field("title")
                })?);
            }
            _ => {
                let _ = read_bounded_bytes(field, 1024, pace).await?;
            }
        }
    }
    let Some((filename, bytes)) = file_part else {
        return Err(
            AppError::bad_request("missing `file` upload part").with_parameter(IMPORT_FILE_FIELD)
        );
    };
    Ok((filename, bytes, title))
}

/// Default trip title derived from an uploaded `.xlsx` filename, returning empty for
/// unrenamed downloads of the blank template (`trip-template.xlsx`, `trip-template (1).xlsx`).
fn fallback_title_from_filename(filename: &str) -> String {
    let trimmed = filename.trim();
    let stem = trimmed
        .len()
        .checked_sub(5)
        .filter(|&at| trimmed.is_char_boundary(at) && trimmed[at..].eq_ignore_ascii_case(".xlsx"))
        .map_or(trimmed, |at| trimmed[..at].trim());
    if is_unrenamed_trip_template_stem(stem) {
        String::new()
    } else {
        stem.to_owned()
    }
}

fn is_unrenamed_trip_template_stem(stem: &str) -> bool {
    const TEMPLATE_STEM: &str = "trip-template";
    let Some(head) = stem.get(..TEMPLATE_STEM.len()) else {
        return false;
    };
    if !head.eq_ignore_ascii_case(TEMPLATE_STEM) {
        return false;
    }
    let rest = stem[TEMPLATE_STEM.len()..].trim_start();
    if rest.is_empty() {
        return true;
    }
    rest.strip_prefix('(')
        .and_then(|inner| inner.strip_suffix(')'))
        .is_some_and(|digits| !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()))
}

async fn read_bounded_bytes(
    mut field: Field<'_>,
    max_bytes: u64,
    pace: &mut SlotPace,
) -> Result<Vec<u8>, AppError> {
    let mut out = Vec::new();
    let mut received = 0_u64;
    while let Some(chunk) = pace
        .wait_for(field.chunk())
        .await?
        .map_err(|_| AppError::bad_request("the upload field could not be read"))?
    {
        pace.came(chunk.len());
        received = received.saturating_add(u64::try_from(chunk.len()).unwrap_or(u64::MAX));
        if received > max_bytes {
            return Err(AppError::payload_too_large(max_bytes).with_reason(Reason::FileTooLarge));
        }
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::fallback_title_from_filename;

    #[test]
    fn unrenamed_template_filenames_fall_back_to_empty_title() {
        for name in [
            "trip-template.xlsx",
            "TRIP-TEMPLATE.XLSX",
            "trip-template (1).xlsx",
            "trip-template(2).xlsx",
            "  trip-template (12).XLSX  ",
            "trip-template",
        ] {
            assert_eq!(fallback_title_from_filename(name), "", "{name:?}");
        }
        for (name, want) in [
            ("jeju-plan.xlsx", "jeju-plan"),
            ("제주 여행.xlsx", "제주 여행"),
            ("trip-template-jeju.xlsx", "trip-template-jeju"),
            ("trip-template (jeju).xlsx", "trip-template (jeju)"),
        ] {
            assert_eq!(fallback_title_from_filename(name), want, "{name:?}");
        }
    }
}
