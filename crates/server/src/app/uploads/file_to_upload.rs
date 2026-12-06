//! The file a client says it is about to send in parts, and what of it is refused
//! before a session is opened.

use std::num::NonZeroU64;

use fvoci_model::{CleanFilename, RefusalReason, Refusals, UploadPurpose};

use super::MAX_UPLOAD_CONTENT_TYPE_CHARS;
use crate::error::{AppError, Reason};

/// A session to open: the file the client is about to send.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileToUpload {
    /// The name of the file as the client sent it.
    pub name: String,
    /// Its size in bytes.
    pub size: i64,
    /// Its content type as the client knows it, or empty.
    pub content_type: String,
}

impl FileToUpload {
    /// Checks what a request says of the file it is going to send, all of it, and returns
    /// the name of the file.
    ///
    /// # Errors
    ///
    /// Returns every member that is refused: a name that is none of a file
    /// ([`CleanFilename::parse`]), a content type that is too long, a size below zero.
    pub(super) fn check(&self) -> Result<CleanFilename, Refusals> {
        // Every member that is refused, not the first alone.
        let mut refused = Refusals::new();
        let name = CleanFilename::parse(&self.name).inspect_err(|unfit| {
            refused.refuse("name", unfit.reason(), format!("the name {unfit}"));
        });
        if self.content_type.chars().count() > MAX_UPLOAD_CONTENT_TYPE_CHARS {
            refused.refuse(
                "contentType",
                RefusalReason::TooLong,
                format!("the content type is at most {MAX_UPLOAD_CONTENT_TYPE_CHARS} characters"),
            );
        }
        if self.size < 0 {
            refused.refuse(
                "size",
                RefusalReason::Invalid,
                "the size is 0 or more bytes",
            );
        }
        match name {
            Ok(name) => refused.into_result().map(|()| name),
            // Its refusal is among the others.
            Err(_) => Err(refused),
        }
    }
}

/// The refusal of a file of more than `limit` bytes, the largest an upload for
/// `purpose` takes: 413 with the limit and the reason of the purpose.
pub(super) fn too_large(purpose: UploadPurpose, limit: NonZeroU64) -> AppError {
    let (what, reason) = match purpose {
        UploadPurpose::File => ("file", Reason::FileTooLarge),
        UploadPurpose::Import => ("archive", Reason::ArchiveTooLarge),
    };
    let limit = limit.get();
    AppError::too_large(
        format_args!("the {what} is larger than {limit} bytes"),
        limit,
    )
    .with_reason(reason)
}
