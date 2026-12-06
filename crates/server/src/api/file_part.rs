//! The name of the file a part of a `multipart/form-data` form carries: the one reading
//! of it for every route that takes a file in a form.

use axum::extract::multipart::Field;
use fvoci_model::CleanFilename;

use crate::error::AppError;

/// The name of the file the part `part` of a form carries, read as the name of a file
/// ([`CleanFilename::parse`]: its last segment, in NFC); `None` for a part without a file
/// name.
///
/// # Errors
///
/// Returns a bad request that names the part for a name that is none of a file.
pub(super) fn file_name_of(
    field: &Field<'_>,
    part: &str,
) -> Result<Option<CleanFilename>, AppError> {
    let Some(sent) = field.file_name() else {
        return Ok(None);
    };
    CleanFilename::parse(sent).map(Some).map_err(|unfit| {
        AppError::bad_request(format_args!("the file name of the part `{part}` {unfit}"))
            .with_parameter(part)
    })
}
