//! The descriptions of the reasons archive imports, media covers, and container exports
//! are refused for.

use crate::error::Reason;

/// The descriptions of the reasons an archive import, cover upload, or container export is
/// refused for.
pub(super) fn describe_archive(reason: Reason) -> Option<&'static str> {
    Some(match reason {
        Reason::ArchiveTooLarge => {
            "Status 413. The archive is larger than the largest the server imports (`limit`, \
             the `maxImportBytes` of `getClientConfig`)."
        }
        Reason::ArchiveEntryTooLarge => {
            "Status 413. An entry of the archive unpacks to more than an entry of its kind \
             may (`limit`, in bytes): a file to more than the largest the server stores (the \
             `maxFileBytes` of `getClientConfig`), a `container.jsonl` to more than the server \
             reads of one. Nothing of the archive is stored."
        }
        Reason::ArchiveEntriesCollide => {
            "Status 400. Two entries of the archive have names that are one path once \
             composed (NFC): `café.md` written composed and decomposed, which an archive made \
             on Linux can hold side by side. The server knows a file by its composed name, \
             and would keep one of the two; the detail names both, each character outside \
             ASCII as its code point. Rename one and zip the archive again. Nothing of the \
             archive is stored."
        }
        other => return describe_media_and_exports(other),
    })
}

/// The descriptions of media format and container export/import-scope refusals.
fn describe_media_and_exports(reason: Reason) -> Option<&'static str> {
    Some(match reason {
        Reason::UnsupportedImageFormat => {
            "Status 400 (`uploadAppearanceCover`) or 422 (`putCatalogEntryCover`): the uploaded \
             cover is not a supported raster image (PNG, JPEG, WebP, GIF, or AVIF) by its leading \
             bytes. Convert or choose a supported raster image and try again."
        }
        Reason::ArchiveUnsupportedKind => {
            "Status 400 (`exportContainerArchive`, `exportContainerMarkdown`): this container \
             kind (such as a trip) has no archive export. Use the kind's own export endpoints \
             (for example `exportTripIcs`, `exportTripGpx`, or the trip workbook)."
        }
        Reason::PersonalSpaceOnly => {
            "Status 403 (`importArchive` with `format: \"dayone\"`): Day One diary imports are \
             permitted only into a diary inside the caller's own personal space via \
             `importDiaryDayOne`."
        }
        _ => return None,
    })
}
