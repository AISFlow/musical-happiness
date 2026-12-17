//! The record kept about an uploaded file.

use serde::{Deserialize, Serialize};

/// What the server records about an uploaded file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(default, rename_all = "camelCase")]
pub struct FileRecord {
    /// The record's identifier.
    pub id: String,
    /// The board the file belongs to. Never sent to clients: they ask for a file
    /// through its board.
    #[serde(skip)]
    pub container_id: String,
    /// The name the file is stored and asked for under: random, with the extension.
    /// Never sent to clients in this record; they have it from the upload's answer.
    #[serde(skip)]
    pub stored_name: String,
    /// Creation time in milliseconds since the Unix epoch.
    pub created_at: i64,
    /// When the current version was written, in milliseconds since the Unix epoch;
    /// `None` while still on the initial upload (effective `Last-Modified` is `created_at`).
    /// Never sent to clients in this record.
    #[serde(skip)]
    pub updated_at: Option<i64>,
    /// Where the file lives in the file storage. Never sent to clients.
    #[serde(skip)]
    pub path: String,
    /// The name the file was uploaded under.
    pub name: String,
    /// The lower-cased extension of the name, with its leading dot.
    pub extension: String,
    /// The size of the file in bytes.
    pub size: i64,
    /// The number of the file's newest version, from 1: what `path` and `size` are of.
    /// Never sent to clients in this record; the list of the file's versions has it.
    #[serde(skip)]
    pub version: i64,
    /// Who uploaded the file; empty where nobody is known to have. Never sent to
    /// clients in this record; the file's first version names them.
    #[serde(skip)]
    pub created_by: String,
    /// Extracted searchable plain text of the file's current version; empty when none.
    /// Never sent to clients in this record.
    #[serde(skip)]
    pub search_text: String,
    /// Whether background text extraction completed for the file's current version
    /// (distinguishing a confirmed empty, encrypted, or unsupported file from one still
    /// awaiting async extraction).
    /// Never sent to clients in this record.
    #[serde(skip)]
    pub search_text_extracted: bool,
    /// Whether text extraction or storage byte caps truncated `search_text`.
    /// Never sent to clients in this record.
    #[serde(skip)]
    pub search_text_truncated: bool,
    /// Content-addressed blob identifier (`blobs.blob_id`), when backed by a deduplicated
    /// blob (`blobs/{blob_id}`). Never sent to clients in this record.
    #[serde(skip)]
    pub blob_id: Option<String>,
}

/// A file of a board or a wiki as a list of them gives it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ListedFile {
    /// The stored identifier used with `getFile` and JSON body blocks (`fileId`); in
    /// FVOCI Markdown bodies and vaults, reference attachments via standard `CommonMark`
    /// `attachments/{displayName}` links using the container's disambiguated display name
    /// (for example `photo (2).png` when `photo.png` is uploaded more than once, as listed
    /// under `/dav/vault/.../attachments/`).
    pub file_id: String,
    /// The name the file was uploaded under.
    pub name: String,
    /// The lower-cased extension of the name, with its leading dot.
    pub extension: String,
    /// The size of the file in bytes.
    pub size: i64,
    /// When it was uploaded, in milliseconds since the Unix epoch.
    pub created_at: i64,
}

impl From<FileRecord> for ListedFile {
    fn from(record: FileRecord) -> Self {
        Self {
            file_id: record.stored_name,
            name: record.name,
            extension: record.extension,
            size: record.size,
            created_at: record.created_at,
        }
    }
}

impl Default for FileRecord {
    /// A record of nothing, at its first version.
    fn default() -> Self {
        Self {
            id: String::new(),
            container_id: String::new(),
            stored_name: String::new(),
            created_at: 0,
            updated_at: None,
            path: String::new(),
            name: String::new(),
            extension: String::new(),
            size: 0,
            version: 1,
            created_by: String::new(),
            search_text: String::new(),
            search_text_extracted: false,
            search_text_truncated: false,
            blob_id: None,
        }
    }
}

/// Fixed non-trailing multipart part size (10 MiB = 10,485,760 bytes), shared by
/// single-request uploads, TUS v1.0.0, and WebDAV `PUT` to satisfy Cloudflare R2's
/// strict equal non-trailing part-length invariant and match `rclone`'s `10Mi` default.
pub const BLOB_PART_BYTES: usize = 10 * 1024 * 1024;

/// A validated 32-byte SHA-256 digest.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Sha256Digest([u8; 32]);

/// Error returned when a byte slice or hex string is not a 32-byte SHA-256 digest.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("invalid sha-256 digest")]
pub struct ParseSha256Error;

impl Sha256Digest {
    /// Constructs a digest from raw 32 bytes in a `const` context.
    #[must_use]
    pub const fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    /// Returns the raw 32-byte digest.
    #[must_use]
    pub const fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    /// Returns the raw 32-byte digest as a slice.
    #[must_use]
    pub const fn as_slice(&self) -> &[u8] {
        &self.0
    }

    /// Encodes the digest as 64 lowercase hexadecimal ASCII characters.
    #[must_use]
    pub fn to_hex(&self) -> String {
        crate::lower_hex(&self.0)
    }
}

impl From<[u8; 32]> for Sha256Digest {
    fn from(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }
}

impl TryFrom<&[u8]> for Sha256Digest {
    type Error = ParseSha256Error;

    fn try_from(bytes: &[u8]) -> Result<Self, Self::Error> {
        <[u8; 32]>::try_from(bytes)
            .map(Self)
            .map_err(|_| ParseSha256Error)
    }
}

impl std::str::FromStr for Sha256Digest {
    type Err = ParseSha256Error;

    fn from_str(hex: &str) -> Result<Self, Self::Err> {
        let raw = hex.as_bytes();
        if raw.len() != 64 {
            return Err(ParseSha256Error);
        }
        let mut out = [0_u8; 32];
        let (pairs, _) = raw.as_chunks::<2>();
        for (slot, pair) in out.iter_mut().zip(pairs) {
            let hi = hex_nibble(pair[0]).ok_or(ParseSha256Error)?;
            let lo = hex_nibble(pair[1]).ok_or(ParseSha256Error)?;
            *slot = (hi << 4) | lo;
        }
        Ok(Self(out))
    }
}

const fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

impl std::fmt::Display for Sha256Digest {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.to_hex())
    }
}

impl std::fmt::Debug for Sha256Digest {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_tuple("Sha256Digest")
            .field(&self.to_hex())
            .finish()
    }
}

/// The storage key of a deduplicated blob: `blobs/<uuid>`, never keyed by digest.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BlobKey<'a> {
    /// The blob's UUID identifier.
    pub blob_id: &'a str,
}

impl<'a> BlobKey<'a> {
    /// Parses a `blobs/<uuid>` key, returning `None` for any other path.
    #[must_use]
    pub fn parse(path: &'a str) -> Option<Self> {
        let blob_id = path.strip_prefix("blobs/")?;
        crate::is_id(blob_id).then_some(Self { blob_id })
    }

    /// Formats the storage key `blobs/{blob_id}`.
    #[must_use]
    pub fn for_id(blob_id: &str) -> String {
        format!("blobs/{blob_id}")
    }
}

impl std::fmt::Display for BlobKey<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "blobs/{}", self.blob_id)
    }
}

/// Reference to a committed, deduplicated organization blob.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlobRef {
    /// The UUID key in `blobs.blob_id` and `blobs/{blob_id}`.
    pub blob_id: String,
    /// Verified SHA-256 digest of the blob's bytes.
    pub sha256: Sha256Digest,
    /// Exact byte length of the blob.
    pub size: i64,
}

impl BlobRef {
    /// Returns the object storage path `blobs/{blob_id}`.
    #[must_use]
    pub fn path(&self) -> String {
        BlobKey::for_id(&self.blob_id)
    }
}

/// Whether `path` is a place of the file storage written the one way the storage takes:
/// relative, its parts parted by single slashes, none of them empty, `.` or `..`, and
/// no backslash or NUL in it. The storage refuses any other spelling, and the store
/// takes no other into a record, a mark of writing or an upload session: a place has
/// one spelling, which the checks of whether an object is held compare.
#[must_use]
pub fn is_storage_path(path: &str) -> bool {
    !path.is_empty()
        && !path.contains(['\\', '\0'])
        && path
            .split('/')
            .all(|part| !part.is_empty() && part != "." && part != "..")
}

/// The key of the file storage the server makes for a file:
/// `<organization>/<container>/<secret>`, three parts it made itself. The organization
/// comes first, so that one organization's files are the keys under its identifier,
/// whichever storage holds them; nothing of the name the file was uploaded with is in
/// it. The extension a file is asked for with is in its record, not in its key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileKey<'a> {
    /// The organization of the container.
    pub org_id: &'a str,
    /// The board or wiki the file is one of.
    pub container_id: &'a str,
    /// A secret of letters, digits, `-` and `_`.
    pub secret: &'a str,
}

impl<'a> FileKey<'a> {
    /// The key `path` is, if it has the shape of one the server makes: two identifiers
    /// and a secret. Anything else in the storage is none of the server's making,
    /// whatever names it.
    #[must_use]
    pub fn parse(path: &'a str) -> Option<Self> {
        let mut parts = path.split('/');
        let (Some(org_id), Some(container_id), Some(secret), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            return None;
        };
        let is_secret = !secret.is_empty()
            && secret
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_');
        (crate::is_id(org_id) && crate::is_id(container_id) && is_secret).then_some(Self {
            org_id,
            container_id,
            secret,
        })
    }
}

impl std::fmt::Display for FileKey<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "{}/{}/{}",
            self.org_id, self.container_id, self.secret
        )
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_place_has_one_spelling() {
        for path in ["o/b/x", "b/x.png", "x", "a/.hidden/b.c..d"] {
            assert!(is_storage_path(path), "{path}");
        }
        for path in [
            "",
            "/boards/x.png",
            "boards//x.png",
            "boards/x.png/",
            "./boards/x.png",
            "boards/./x.png",
            "boards/../x.png",
            "boards\\x.png",
            "boards/x\0.png",
        ] {
            assert!(!is_storage_path(path), "{path:?}");
        }
    }

    #[test]
    fn json_form_has_no_place_in_the_storage() {
        let record = FileRecord {
            id: "abc".to_owned(),
            container_id: "board".to_owned(),
            stored_name: "random.png".to_owned(),
            created_at: 1,
            updated_at: Some(2),
            path: "org/board/random".to_owned(),
            name: "picture.png".to_owned(),
            extension: ".png".to_owned(),
            size: 4,
            version: 3,
            created_by: "somebody".to_owned(),
            search_text: "secret extracted text".to_owned(),
            search_text_extracted: true,
            search_text_truncated: true,
            blob_id: Some("01900000-0000-7000-8000-000000000001".to_owned()),
        };
        let encoded = serde_json::to_value(&record).expect("a file record serializes");
        assert_eq!(
            encoded,
            json!({
                "id": "abc",
                "createdAt": 1,
                "name": "picture.png",
                "extension": ".png",
                "size": 4,
            }),
            "neither the path, nor the board, nor the stored name"
        );
    }

    #[test]
    fn a_key_the_server_makes_reads_back_and_nothing_else_does() {
        let org = "01890000-0000-7000-8000-00000000000a";
        let board = "01890000-0000-7000-8000-000000000001";
        let key = FileKey {
            org_id: org,
            container_id: board,
            secret: "Ab-_9",
        }
        .to_string();
        assert_eq!(key, format!("{org}/{board}/Ab-_9"), "organization first");
        assert_eq!(
            FileKey::parse(&key).map(|key| key.org_id),
            Some(org),
            "it reads back"
        );
        for other in [
            format!("{org}/{board}"),
            format!("{org}/{board}/x.png"),
            format!("{org}/{board}/x/y"),
            format!("{org}/not-an-id/x"),
            format!("not-an-id/{board}/x"),
            format!("{org}/{board}/"),
            format!("boards/20261112/{board}/x"),
            format!("{}/{board}/x", org.to_uppercase()),
            format!(".tmp/writing/{board}"),
        ] {
            assert_eq!(FileKey::parse(&other), None, "{other}");
        }
    }
}
