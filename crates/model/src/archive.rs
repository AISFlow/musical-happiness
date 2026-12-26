//! The native `.fvoci` archive format used for import and export.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Maximum number of archive entries accepted in one import bundle.
pub const ARCHIVE_MAX_ENTRIES: u64 = 10_000;

/// The content of `version.json`, the first entry of an archive.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArchiveHeader {
    /// The archive format version. Required: 0 is a version, so a file that names none
    /// must not read as one.
    pub version: i64,
    /// The export time in milliseconds since the Unix epoch.
    #[serde(default)]
    pub date: i64,
}

/// The raw JSON entity payload carried by an [`ArchiveLine`], decoded according to `line_type`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ArchivePayload(pub Value);

/// One line of a container's `container.jsonl`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ArchiveLine {
    /// What `data` holds: `container`, `block`, `containerMember`, or `courseSchedule`.
    #[serde(rename = "type")]
    pub line_type: String,
    /// The entity itself, decoded according to `line_type`.
    pub data: ArchivePayload,
}
