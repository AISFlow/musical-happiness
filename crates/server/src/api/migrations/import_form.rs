//! The form of an import of one file (`multipart/form-data`): its part `file`, and a few
//! short text parts beside it. Read as `trip_xlsx` reads its workbook: a request that
//! says it is longer than the file may be is refused before any of it is read, the file
//! is refused once it passes its bound as it is read, a form of more parts than an
//! import has is refused, and a part that sends nothing for a minute ends the read. What
//! is left of a refused request is read and thrown away so that the client reads the
//! refusal, unless it waits to be told it may send it (`Expect: 100-continue`).

use axum::extract::multipart::{Field, MultipartError, MultipartRejection};
use axum::extract::{DefaultBodyLimit, Multipart};
use axum::http::header::CONTENT_LENGTH;
use axum::http::{HeaderMap, StatusCode};
use fvoci_model::CleanFilename;

use super::super::file_part::file_name_of;
use super::super::limits;
use crate::error::{AppError, Reason};

/// The part that carries the file.
const FILE_PART: &str = "file";
/// The most parts an import's form has.
const MOST_PARTS: usize = 8;
/// The most bytes of a text part.
const TEXT_PART_BYTES: u64 = 1024;
/// What a form may hold besides its file: the parts' heads and their texts.
const FORM_ALLOWANCE: usize = 64 * 1024;

/// What a form of an import carries.
#[derive(Debug)]
pub(in crate::api) struct ImportForm {
    /// The name of the file.
    pub(in crate::api) file_name: CleanFilename,
    /// The file.
    pub(in crate::api) bytes: Vec<u8>,
    /// The text parts the import reads, by name.
    texts: Vec<(&'static str, String)>,
}

impl ImportForm {
    /// The text part `name`, if the form has it.
    pub(in crate::api) fn text(&self, name: &str) -> Option<&str> {
        self.texts
            .iter()
            .find(|(part, _)| *part == name)
            .map(|(_, text)| text.as_str())
    }
}

/// The limit on the bodies of the routes that take an import of a file of at most
/// `max_bytes`.
pub(in crate::api) fn body_limit(max_bytes: usize) -> DefaultBodyLimit {
    DefaultBodyLimit::max(max_bytes.saturating_add(FORM_ALLOWANCE))
}

/// `refused`, sent after the form is read to be thrown away, unless the client waits to
/// be told it may send it: none of it is kept.
pub(in crate::api) async fn refuse_unread(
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

/// The form of an import of a file of at most `max_bytes`, with the text parts `texts`
/// (each at most 1 KiB); any other part is read and dropped.
///
/// # Errors
///
/// Returns 413 for a file past `max_bytes` (before the body is read, when the request
/// says its length, and for a body past the route's limit), 400 for a body that is no
/// form, a form of more than 8 parts or with two files, no file, a text that is not
/// UTF-8 or longer than 1 KiB (naming its part), and a part that sends nothing for a
/// minute.
pub(in crate::api) async fn read(
    headers: &HeaderMap,
    multipart: Result<Multipart, MultipartRejection>,
    max_bytes: usize,
    texts: &[&'static str],
) -> Result<ImportForm, AppError> {
    let max_bytes = u64::try_from(max_bytes).unwrap_or(u64::MAX);
    let mut multipart =
        multipart.map_err(|_| AppError::bad_request("expected multipart/form-data body"))?;
    let declared = headers
        .get(CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<u64>().ok());
    let allowance = u64::try_from(FORM_ALLOWANCE).unwrap_or(u64::MAX);
    if declared.is_some_and(|length| length > max_bytes.saturating_add(allowance)) {
        if !limits::waits_to_send(headers) {
            limits::discard(&mut multipart, 0).await;
        }
        return Err(AppError::payload_too_large(max_bytes).with_reason(Reason::FileTooLarge));
    }
    match read_parts(&mut multipart, max_bytes, texts).await {
        Ok(form) => Ok(form),
        Err(error) => {
            limits::discard(&mut multipart, 0).await;
            Err(error)
        }
    }
}

async fn read_parts(
    multipart: &mut Multipart,
    max_bytes: u64,
    texts: &[&'static str],
) -> Result<ImportForm, AppError> {
    let mut file: Option<(CleanFilename, Vec<u8>)> = None;
    let mut read_texts = Vec::new();
    let mut parts = 0_usize;
    while let Some(field) =
        tokio::time::timeout(crate::app::PART_IDLE_TIMEOUT, multipart.next_field())
            .await
            .map_err(|_| AppError::bad_request("the upload timed out waiting for data"))?
            .map_err(|error| unreadable(&error, max_bytes, &error))?
    {
        parts += 1;
        if parts > MOST_PARTS {
            return Err(AppError::bad_request("too many multipart form fields"));
        }
        let name = field.name().unwrap_or_default().to_owned();
        if name == FILE_PART {
            if file.is_some() {
                return Err(
                    AppError::bad_request("the form carries more than one `file` part")
                        .with_parameter(FILE_PART),
                );
            }
            let Some(file_name) = file_name_of(&field, FILE_PART)? else {
                return Err(
                    AppError::bad_request("missing `file` upload part").with_parameter(FILE_PART)
                );
            };
            let too_large =
                || AppError::payload_too_large(max_bytes).with_reason(Reason::FileTooLarge);
            file = Some((
                file_name,
                bounded(field, (max_bytes, too_large), max_bytes).await?,
            ));
        } else if let Some(text) = texts.iter().find(|text| **text == name) {
            let bytes = bounded(field, text_bound(text), max_bytes).await?;
            let value = String::from_utf8(bytes).map_err(|_| {
                AppError::bad_request(format_args!("`{text}` must be valid UTF-8"))
                    .with_parameter(text)
            })?;
            read_texts.push((*text, value));
        } else {
            bounded(field, text_bound(&name), max_bytes).await?;
        }
    }
    let Some((file_name, bytes)) = file else {
        return Err(AppError::bad_request("missing `file` upload part").with_parameter(FILE_PART));
    };
    if bytes.is_empty() {
        return Err(AppError::bad_request("cannot import an empty file").with_parameter(FILE_PART));
    }
    Ok(ImportForm {
        file_name,
        bytes,
        texts: read_texts,
    })
}

/// The bound of the text part `name`: 1 KiB, past which it is refused as a request
/// that names it (400), never as a file too large.
fn text_bound(name: &str) -> (u64, impl Fn() -> AppError + '_) {
    let refused = move || {
        AppError::bad_request(format_args!(
            "`{name}` is longer than {TEXT_PART_BYTES} bytes"
        ))
        .with_parameter(name)
    };
    (TEXT_PART_BYTES, refused)
}

/// A form that could not be read: 413 of the file's `max_bytes` where its body passed
/// the route's limit (a body that says no length is stopped there), else 400.
fn unreadable(error: &MultipartError, max_bytes: u64, why: impl std::fmt::Display) -> AppError {
    if error.status() == StatusCode::PAYLOAD_TOO_LARGE {
        AppError::payload_too_large(max_bytes).with_reason(Reason::FileTooLarge)
    } else {
        AppError::bad_request(why)
    }
}

/// The bytes of a part, refused by `refused` once they pass `most`; `max_bytes` is the
/// file's, which a body past the route's limit is refused by.
async fn bounded(
    mut field: Field<'_>,
    (most, refused): (u64, impl Fn() -> AppError),
    max_bytes: u64,
) -> Result<Vec<u8>, AppError> {
    let mut out = Vec::new();
    let mut received = 0_u64;
    while let Some(chunk) = tokio::time::timeout(crate::app::PART_IDLE_TIMEOUT, field.chunk())
        .await
        .map_err(|_| AppError::bad_request("the upload timed out waiting for data"))?
        .map_err(|error| unreadable(&error, max_bytes, "the upload field could not be read"))?
    {
        received = received.saturating_add(u64::try_from(chunk.len()).unwrap_or(u64::MAX));
        if received > most {
            return Err(refused());
        }
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}
