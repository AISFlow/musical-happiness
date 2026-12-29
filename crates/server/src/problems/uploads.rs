//! The descriptions of the reasons of uploads in parts, of archives, and of a spreadsheet
//! that is not imported.

use crate::error::Reason;

/// The descriptions of the reasons a spreadsheet is not imported for.
pub(super) fn describe_spreadsheet(reason: Reason) -> Option<&'static str> {
    Some(match reason {
        Reason::SpreadsheetUnsupported => {
            "Status 422. The uploaded file is no spreadsheet the server imports: not a CSV or \
             TSV text, nor an `.xlsx` workbook (a workbook of Excel 97–2003, `.xls`, is not \
             read). Save it as `.xlsx` or `.csv` and try again."
        }
        Reason::SpreadsheetEncrypted => {
            "Status 422. The uploaded workbook is encrypted with a password. Save it without \
             one and try again."
        }
        Reason::SpreadsheetUnreadable => {
            "Status 422. The uploaded spreadsheet is corrupt or truncated, or its text is in \
             no encoding the server reads (UTF-8, UTF-16 with its byte order mark, or CP949 \
             (EUC-KR)). Save a fresh copy as UTF-8 CSV or `.xlsx` and try again."
        }
        Reason::SpreadsheetTooLarge => {
            "Status 422. The uploaded spreadsheet is past a bound of what an import reads: \
             a workbook that unpacks to more than 32 MiB or has more than 32 sheets, or a \
             sheet with more than 64 columns, more than 5,000 rows below its header, or a \
             cell of more than 64 KiB. Split it and try again."
        }
        Reason::SpreadsheetSheetMissing => {
            "Status 422. The uploaded workbook has no sheet of the name the request asked \
             for. Its preview lists its sheets."
        }
        Reason::SpreadsheetEmpty => {
            "Status 422. The sheet of the uploaded spreadsheet has nothing in it: not even a \
             header."
        }
        _ => return None,
    })
}

/// The descriptions of the reasons of uploads in parts and of archives.
pub(super) fn describe_transfer(reason: Reason) -> Option<&'static str> {
    Some(match reason {
        Reason::TooManyUploads => {
            "Status 429. The user has as many uploads in parts open as one user may. Complete \
             or abandon one first. No wait is told: what makes room is the user's own doing."
        }
        Reason::UploadsPending => {
            "Status 429. The user's open uploads in parts hold back as many bytes as one \
             user's may. Complete or abandon one first."
        }
        Reason::ServerUploadsPending => {
            "Status 429. The open uploads in parts of all users hold back as many bytes as the \
             server lets them. Try again later."
        }
        Reason::FileVersionStale => {
            "Status 409. A version of a file was written from a version (`baseVersion`) that \
             is the file's newest no more: somebody wrote one meanwhile. Nothing is changed, \
             and an uploaded file that was to become the version (`addFileVersion`) is still \
             a file of the board. Read the versions again (`getFileVersions`), and write \
             from the newest or attach the uploaded file on its own."
        }
        Reason::FileBeingEdited => {
            "Status 409. The file's lease (`holdFileLease`) is held by another editor: \
             somebody else, or the caller in another window, has the file open in the \
             editor. `getFileLease` says who, where the caller may know. Nothing keeps a \
             version from being written meanwhile (`addFileVersion` is held to \
             `baseVersion`); the lease is let go of when that editor is closed, and ends \
             90 seconds after it was last held on to otherwise."
        }
        Reason::ExportRunning => {
            "Status 429. The user has an export running, and runs one at a time. Try again \
             when it is done."
        }
        Reason::ServerExportsBusy => {
            "Status 429. The server runs as many exports as it may at once. Try again later."
        }
        Reason::ImportRunning => {
            "Status 429. The user has an import running, and runs one at a time. Try again \
             when it is done."
        }
        Reason::ServerImportsBusy => {
            "Status 429. The server runs as many imports as it may; retry after `Retry-After`."
        }
        Reason::FileTooLarge => {
            "Status 413. The file is larger than the largest the server stores (`limit`, the \
             `maxFileBytes` of `getClientConfig`), sent in one request or in parts."
        }
        Reason::DocumentEncrypted => {
            "Status 422. The uploaded document (`.hwp`, `.hwpx`, or `.docx`) is encrypted, \
             password-protected, DRM-protected, or distribution-locked, so the server cannot \
             convert it into a wiki page. Remove password protection and try again."
        }
        Reason::DocumentUnsupported => {
            "Status 422. The uploaded file is not a supported `.hwp` (HWP 5.0), `.hwpx`, or \
             `.docx` document. Convert the file to one of those formats and try again."
        }
        Reason::DocumentUnreadable => {
            "Status 422. The uploaded document is corrupt, truncated, exceeds safe \
             decompression or structure bounds, or cannot be converted into a valid wiki page \
             body. Save a fresh copy of the document and try again."
        }
        Reason::RequestTooLarge => {
            "Status 413. The body of the request is larger than its route reads (`limit`, in \
             bytes), by the length it declares or by what it sends. A request without a \
             session is read no further than the sign-in and the registration need. A file \
             is not sent in such a body: `uploadFile` and the parts of an upload have limits \
             and reasons of their own."
        }
        Reason::DatabaseBusy => {
            "Status 503. The database did not take a statement of the request in the time \
             it had: no connection to the database was to be had (all in use, or the \
             database not reached). That statement did nothing, and may be taken a moment \
             later; what the request had done before it is done."
        }
        _ => return None,
    })
}
