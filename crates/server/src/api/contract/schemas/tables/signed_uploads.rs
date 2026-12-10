//! The schemas of the uploads the browser sends to the bucket itself.

use super::super::Members;

/// The signed upload schemas.
pub(super) const SIGNED_UPLOADS: &[(&str, Members)] = &[
    // What the server answers with.
    ("OpenedSignedUpload", Members::All),
    ("SignedPut", Members::All),
    ("SignedPuts", Members::All),
    ("SignedFile", Members::All),
    // What the server takes.
    (
        "NewSignedUpload",
        Members::Only(&["containerId", "name", "size"]),
    ),
    ("SignParts", Members::Only(&[])),
    ("CommitSignedUpload", Members::Only(&[])),
];
