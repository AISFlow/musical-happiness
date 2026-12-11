//! Unified TUS v1.0.0 resumable upload sessions.

use serde::{Deserialize, Serialize};

use crate::Sha256Digest;

/// The largest number of parts an S3 multipart upload may have.
pub const MAX_UPLOAD_PARTS: i64 = 10_000;

/// What an upload is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum UploadPurpose {
    /// A file attached to a board or wiki container.
    #[default]
    File,
    /// An archive to import into a workspace.
    Import,
    /// A file uploaded into a WebDAV collection via oCIS/TUS v1.0.0.
    Dav,
}

impl UploadPurpose {
    /// The wire and database spelling of the purpose.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::File => "file",
            Self::Import => "import",
            Self::Dav => "dav",
        }
    }

    /// Parses a purpose string, returning `None` for any unknown name.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "file" => Some(Self::File),
            "import" => Some(Self::Import),
            "dav" => Some(Self::Dav),
            _ => None,
        }
    }
}

/// One flushed S3 multipart upload part recorded on a TUS upload session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UploadPartEtag {
    /// 1-based S3 part number.
    pub part_number: usize,
    /// `ETag` returned by `UploadPart`.
    pub etag: String,
    /// Byte length flushed for this part (`BLOB_PART_BYTES` for all non-trailing parts).
    pub size: u64,
}

/// A TUS v1.0.0 resumable upload session as stored in PostgreSQL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Upload {
    /// UUID identifier of the TUS session.
    pub id: String,
    /// The user who created the session; no other user may read or patch it.
    pub user_id: String,
    /// Whether this upload produces a container file or a staged workspace archive.
    pub purpose: UploadPurpose,
    /// Target container identifier for [`UploadPurpose::File`]; empty for imports.
    pub container_id: String,
    /// Target workspace identifier for [`UploadPurpose::Import`]; empty for files.
    pub workspace_id: String,
    /// Validated filename (`CleanFilename`).
    pub name: String,
    /// Declared total byte length (`Upload-Length`).
    pub size: i64,
    /// Current committed TUS byte offset (`Upload-Offset`).
    pub offset: i64,
    /// Optional content type supplied in `Upload-Metadata`, or empty.
    pub content_type: String,
    /// Creation timestamp in milliseconds since the Unix epoch.
    pub created_at: i64,
    /// Expiration timestamp (`Upload-Expires`) in milliseconds since the Unix epoch.
    pub expires_at: i64,
    /// When the session was closed (ready for import, completed file, or awaiting cleanup);
    /// `None` while open.
    pub closed_at: Option<i64>,
    /// Active S3 multipart upload identifier, or empty while single-part / not yet started.
    pub multipart_id: String,
    /// Target object storage path (`blobs/{blob_id}` for files, empty for local imports).
    pub path: String,
    /// Pre-allocated UUID for `blobs/{blob_id}` when uploading a file, or `None` for imports.
    pub blob_id: Option<String>,
    /// Active `storage_reservations.id` holding the organization's quota for this session.
    pub reservation_id: Option<String>,
    /// Serialized incremental `Sha256` core state at the last flushed part boundary (or full
    /// received offset for imports).
    pub sha256_state: Option<Vec<u8>>,
    /// Completed S3 multipart parts (`1..=N`) flushed so far.
    pub part_etags: Vec<UploadPartEtag>,
    /// Bytes currently held in the session's residual `< 10 MiB` staged tail file.
    pub staged_tail_bytes: i64,
    /// True while a `PATCH` request actively owns the session's stream.
    pub patching: bool,
    /// When the active `PATCH` acquired or refreshed the lease, in milliseconds since the Unix epoch.
    pub patching_since: Option<i64>,
    /// Fencing token for the active `PATCH` lease, or `None` when not patching.
    pub patch_lease: Option<String>,
    /// Lease token identifying the currently committed `tus-tails/{id}.{tail_lease}.tail` file.
    pub tail_lease: Option<String>,
    /// SHA-256 digest of the currently committed residual tail bytes, when `staged_tail_bytes > 0`.
    pub tail_sha256: Option<Sha256Digest>,
    /// Stored `files.name` (`Fvoci-File-Id`) once a file upload has completed, for `HEAD` recovery.
    pub completed_file_id: String,
    /// Optional client-supplied modification time (ms since Unix epoch) from TUS `Upload-Metadata` `mtime`.
    pub client_mtime: Option<i64>,
}

impl Default for Upload {
    fn default() -> Self {
        Self {
            id: String::new(),
            user_id: String::new(),
            purpose: UploadPurpose::File,
            container_id: String::new(),
            workspace_id: String::new(),
            name: String::new(),
            size: 0,
            offset: 0,
            content_type: String::new(),
            created_at: 0,
            expires_at: 0,
            closed_at: None,
            multipart_id: String::new(),
            path: String::new(),
            blob_id: None,
            reservation_id: None,
            sha256_state: None,
            part_etags: Vec::new(),
            staged_tail_bytes: 0,
            patching: false,
            patching_since: None,
            patch_lease: None,
            tail_lease: None,
            tail_sha256: None,
            completed_file_id: String::new(),
            client_mtime: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn purpose_round_trips() {
        assert_eq!(UploadPurpose::from_name("file"), Some(UploadPurpose::File));
        assert_eq!(
            UploadPurpose::from_name("import"),
            Some(UploadPurpose::Import)
        );
        assert_eq!(UploadPurpose::from_name("dav"), Some(UploadPurpose::Dav));
        assert_eq!(UploadPurpose::from_name("other"), None);
    }
}

/// A file a browser sends to the bucket itself, on URLs the server signs, until the
/// server makes it a file or gives it up (`signed_uploads`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SignedUpload {
    /// UUID identifier, the one the commit names.
    pub id: String,
    /// The user who asked for it; no other user may sign for it or commit it.
    pub user_id: String,
    /// The board the file goes to.
    pub container_id: String,
    /// The workspace and the kind of that board when the upload was asked for: what a
    /// request must reach to give the upload up, also once the board is gone.
    pub workspace_id: String,
    /// See `workspace_id`.
    pub container_kind: crate::ContainerKind,
    /// Validated filename (`CleanFilename`).
    pub name: String,
    /// The exact length the object must have, in bytes.
    pub size: i64,
    /// The type the browser declared and the URL signs.
    pub content_type: String,
    /// The blob the object becomes, unless its bytes are a blob's already.
    pub blob_id: String,
    /// The fresh key of the object, `blobs/{blob_id}`.
    pub path: String,
    /// The upload in parts the server opened at `path`; empty for an object sent whole,
    /// and for a longer one until the store has opened its upload.
    pub multipart_id: String,
    /// The `ETag`s of the parts, in order, that the first commit named: the one object
    /// the upload may become. `None` until a commit begins.
    pub manifest: Option<Vec<String>>,
    /// The reservation holding `size` bytes of the organization's storage until the file
    /// is made or the upload given up.
    pub reservation_id: Option<String>,
    /// When it was asked for, in milliseconds since the Unix epoch.
    pub created_at: i64,
    /// After this no URL is signed for it and no commit takes it.
    pub expires_at: i64,
    /// The end of the last URL signed for it: no request of its URLs is good after it.
    pub signed_until: i64,
    /// From when the sweep takes it: an open one is given up, a closed one forgotten.
    pub sweep_after: i64,
    /// The commit that holds it, if one does.
    pub commit_lease: Option<String>,
    /// When that commit took it or last said it was still at work.
    pub committing_since: Option<i64>,
    /// When it was made a file or given up.
    pub closed_at: Option<i64>,
    /// The stored name of the file it was made (`Fvoci-File-Id`); empty until then, and
    /// for one given up.
    pub completed_file_id: String,
}
