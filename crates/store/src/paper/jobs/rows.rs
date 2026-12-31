//! The rows of `library_ingest_jobs` as the store reads them: a job as a worker claimed
//! it, and what a file's row says of its extraction.

use std::fmt;
use std::str::FromStr;

use fvoci_model::paper::passages::PieceKind;
use fvoci_model::paper::{IngestStatus, SkipReason};

use super::IngestJobKind;
use crate::db::{FromRow, Row};
use crate::error::StoreError;

/// One job row leased by [`crate::Store::claim_library_ingest_jobs`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClaimedIngestJob {
    /// Job UUID.
    pub id: String,
    /// Owning organization UUID.
    pub org_id: String,
    /// Target WebDAV node UUID.
    pub dav_node_id: String,
    /// `dav_nodes.etag` when the job was queued.
    pub node_etag: String,
    /// `extract` or `reindex`.
    pub job_kind: IngestJobKind,
    /// Attempt count after incrementing for this claim (`1` on first run).
    pub attempts: i32,
    /// Configured maximum retry count.
    pub max_attempts: i32,
}

impl FromRow for ClaimedIngestJob {
    fn from_row(row: &Row) -> Result<Self, StoreError> {
        let job_kind = match row.text(4)?.as_str() {
            "extract" => IngestJobKind::Extract,
            "reindex" => IngestJobKind::Reindex,
            other => {
                return Err(StoreError::Corrupt {
                    column: "job_kind",
                    reason: format!("unknown job_kind {other:?}"),
                });
            }
        };
        Ok(Self {
            id: row.id(0)?,
            org_id: row.id(1)?,
            dav_node_id: row.id(2)?,
            node_etag: row.text(3)?,
            job_kind,
            attempts: row.int32(5)?,
            max_attempts: row.int32(6)?,
        })
    }
}

/// Summary of extraction state for a WebDAV node, joined into [`fvoci_model::paper::LibraryItemView`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NodeIngestInfo {
    /// Current job status.
    pub status: IngestStatus,
    /// Optional skip reason.
    pub skip_reason: Option<SkipReason>,
    /// Number of indexed pages (`0` if not yet extracted).
    pub page_count: u32,
    /// What the pieces read are, once a file was read.
    pub piece_kind: Option<PieceKind>,
    /// Whether a bound cut the text kept.
    pub truncated: bool,
}

impl FromRow for NodeIngestInfo {
    /// Of `status`, `skip_reason`, the page count (0 for none), `piece_kind` and `truncated`.
    fn from_row(row: &Row) -> Result<Self, StoreError> {
        let skip_reason: Option<String> = row.opt_text(1)?;
        Ok(Self {
            status: parse_text_column::<IngestStatus>(&row.text(0)?, "status")?,
            skip_reason: skip_reason
                .map(|reason| parse_text_column::<SkipReason>(&reason, "skip_reason"))
                .transpose()?,
            page_count: u32::try_from(row.int(2)?.max(0)).unwrap_or(u32::MAX),
            piece_kind: decode_piece_kind(row.opt_text(3)?)?,
            truncated: row.bool(4)?,
        })
    }
}

/// The kind of piece a row's `piece_kind` names, if any.
pub(crate) fn decode_piece_kind(text: Option<String>) -> Result<Option<PieceKind>, StoreError> {
    text.map(|kind| parse_text_column(&kind, "piece_kind"))
        .transpose()
}

/// What the text of `column` names. A text that names nothing is a corrupt row, and why is
/// told in the words of the value's own error.
pub(crate) fn parse_text_column<T>(text: &str, column: &'static str) -> Result<T, StoreError>
where
    T: FromStr<Err: fmt::Display>,
{
    text.parse().map_err(|error: T::Err| StoreError::Corrupt {
        column,
        reason: error.to_string(),
    })
}
