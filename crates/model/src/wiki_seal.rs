//! Wiki revision line-diff and immutable SHA-256 ELN revision sealing (`연구노트 시점 봉인`)
//! & reviewer/PI counter-sign (`점검자 확인`) domain types and canonical digest framing.

use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use unicode_normalization::UnicodeNormalization as _;

use crate::digest::lower_hex;
use crate::file_version::FileVersionDiffHunk;

/// Maximum Unicode scalar values allowed in a seal or counter-sign note.
pub const SEAL_NOTE_MAX_CHARS: usize = 500;

/// Canonical digest framing version identifier recorded in verification responses and receipts.
pub const SEAL_DIGEST_VERSION: &str = "fvoci-eln-seal-v1";

/// Cryptographic digest algorithm name reported in verification responses and receipts.
pub const SEAL_DIGEST_ALGORITHM: &str = "SHA-256";

/// Line-by-line Markdown diff between two kept revisions of a wiki page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct WikiRevisionDiff {
    /// Base revision number compared from.
    pub from_version: i64,
    /// Target revision number compared to.
    pub to_version: i64,
    /// Whether either side or the diff computation hit safety limits and was truncated.
    pub truncated: bool,
    /// Total number of `added` lines across all returned hunks.
    pub added_lines: u32,
    /// Total number of `removed` lines across all returned hunks.
    pub removed_lines: u32,
    /// Changed unified diff hunks with surrounding context lines.
    pub hunks: Vec<FileVersionDiffHunk>,
}

/// Request body for creating an immutable SHA-256 seal on a kept wiki revision.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CreateRevisionSealRequest {
    /// Optional bounded seal note (at most 500 characters).
    #[serde(default)]
    pub note: String,
}

/// Request body for a reviewer or PI counter-signing a sealed wiki revision.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CounterSignSealRequest {
    /// Optional bounded inspection note (at most 500 characters).
    #[serde(default)]
    pub note: String,
}

/// An immutable reviewer/PI counter-sign (`점검자 확인`) on a sealed wiki revision.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SealSignOff {
    /// Unique identifier of this counter-sign record.
    pub id: String,
    /// User identifier of the reviewer or PI who counter-signed.
    pub reviewer_id: String,
    /// When the reviewer counter-signed, in milliseconds since the Unix epoch.
    pub signed_at: i64,
    /// Optional bounded inspection note recorded at sign-off time.
    pub note: String,
}

/// An immutable SHA-256 timestamp seal (`연구노트 시점 봉인`) on a wiki page revision.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct WikiRevisionSeal {
    /// Unique identifier of this seal record.
    pub id: String,
    /// Identifier of the wiki holding the page.
    pub wiki_id: String,
    /// Identifier of the wiki page.
    pub page_id: String,
    /// Kept body version number that was sealed.
    pub version: i64,
    /// Canonical lowercase hex SHA-256 digest covering content, attachments, timestamp, and author.
    pub content_sha256: String,
    /// Lexicographically sorted lowercase hex SHA-256 digests of attachments referenced by the revision.
    pub attachment_digests: Vec<String>,
    /// User identifier of the author who created the seal.
    pub sealed_by: String,
    /// When the revision was sealed, in milliseconds since the Unix epoch.
    pub sealed_at: i64,
    /// Optional bounded note recorded when sealing.
    pub note: String,
    /// Immutable reviewer/PI counter-sign records, oldest first.
    #[serde(default)]
    pub sign_offs: Vec<SealSignOff>,
}

/// Deterministic cryptographic verification outcome for a sealed wiki revision.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SealVerification {
    /// `true` iff the stored revision body and all referenced attachments recompute to `expectedSha256`.
    pub verified: bool,
    /// Digest recorded when the revision was sealed.
    pub expected_sha256: String,
    /// Digest freshly recomputed from stored content, or `null` if revision/attachments are missing.
    pub computed_sha256: Option<String>,
    /// Cryptographic algorithm (`SHA-256`).
    pub digest_algorithm: String,
    /// Canonical byte framing version (`fvoci-eln-seal-v1`).
    pub digest_version: String,
    /// RFC3339 millisecond UTC timestamp encoded in the canonical digest.
    pub sealed_at_rfc3339: String,
    /// Number of attachment blob digests included in the seal.
    pub attachment_count: usize,
    /// Stored names of any referenced attachments missing during verification.
    #[serde(default)]
    pub missing_attachments: Vec<String>,
    /// The sealed revision record and its reviewer/PI counter-signs.
    pub seal: WikiRevisionSeal,
}

/// Validation error for a seal or counter-sign note.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum SealNoteError {
    /// Note contains forbidden NUL or control characters.
    #[error("seal note contains forbidden control characters")]
    ControlChars,
    /// Note exceeds [`SEAL_NOTE_MAX_CHARS`] characters.
    #[error("seal note exceeds {SEAL_NOTE_MAX_CHARS} characters")]
    TooLong,
}

/// Trims and validates a seal or counter-sign note against length and control-character bounds.
///
/// # Errors
///
/// Returns [`SealNoteError::ControlChars`] or [`SealNoteError::TooLong`].
pub fn validate_seal_note(raw: &str) -> Result<String, SealNoteError> {
    let trimmed: String = raw.trim().nfc().collect();
    if trimmed
        .chars()
        .any(|ch| ch.is_control() && !matches!(ch, '\n' | '\r' | '\t'))
    {
        return Err(SealNoteError::ControlChars);
    }
    if trimmed.chars().count() > SEAL_NOTE_MAX_CHARS {
        return Err(SealNoteError::TooLong);
    }
    Ok(trimmed)
}

/// Formats `millis` since Unix epoch into canonical RFC3339 UTC with millisecond precision
/// (`YYYY-MM-DDTHH:MM:SS.sssZ`), matching PostgreSQL `timestamptz` millisecond round-trips.
#[must_use]
pub fn format_sealed_at_rfc3339(millis: i64) -> String {
    let ts = jiff::Timestamp::from_millisecond(millis).unwrap_or(jiff::Timestamp::UNIX_EPOCH);
    let dt = jiff::tz::TimeZone::UTC.to_datetime(ts);
    let ms = dt.subsec_nanosecond().unsigned_abs() / 1_000_000;
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z",
        dt.year(),
        dt.month(),
        dt.day(),
        dt.hour(),
        dt.minute(),
        dt.second(),
        ms
    )
}

/// Computes the canonical lowercase hex `SHA-256` digest for an ELN wiki revision seal
/// using unambiguous length-prefixed framing over:
/// - domain tag `fvoci-eln-seal-v1`
/// - NFC-normalized revision Markdown
/// - lexicographically sorted attachment blob SHA-256 hex digests
/// - canonical RFC3339 millisecond UTC timestamp (`sealed_at_millis`)
/// - sealing `author_id` UUID string
#[must_use]
pub fn compute_revision_seal_digest(
    markdown: &str,
    attachment_digests: &[String],
    sealed_at_millis: i64,
    author_id: &str,
) -> String {
    let nfc_markdown: String = markdown.nfc().collect();
    let mut sorted_attachments: Vec<String> = attachment_digests
        .iter()
        .map(|d| d.trim().to_ascii_lowercase())
        .collect();
    sorted_attachments.sort();

    let sealed_at_rfc3339 = format_sealed_at_rfc3339(sealed_at_millis);
    let mut hasher = Sha256::new();
    hasher.update(SEAL_DIGEST_VERSION.as_bytes());
    hasher.update(b"\n");
    push_framed(&mut hasher, b"markdown", nfc_markdown.as_bytes());
    hasher.update(format!("attachments:{}\n", sorted_attachments.len()).as_bytes());
    for digest in &sorted_attachments {
        push_framed(&mut hasher, b"blob", digest.as_bytes());
    }
    push_framed(&mut hasher, b"sealed_at", sealed_at_rfc3339.as_bytes());
    push_framed(&mut hasher, b"author_id", author_id.trim().as_bytes());

    let out = hasher.finalize();
    lower_hex(&out)
}

fn push_framed(hasher: &mut Sha256, label: &[u8], payload: &[u8]) {
    hasher.update(label);
    hasher.update(b":");
    hasher.update(payload.len().to_string().as_bytes());
    hasher.update(b":");
    hasher.update(payload);
    hasher.update(b"\n");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_digest_is_deterministic_nfc_and_order_invariant() {
        let a = "000000000000000000000000000000000000000000000000000000000000000a".to_owned();
        let b = "000000000000000000000000000000000000000000000000000000000000000b".to_owned();
        let author = "01950000-0000-7000-8000-000000000001";
        let ts = 1_765_000_123_456_i64;

        let d1 = compute_revision_seal_digest("caf\u{00e9}\n", &[a.clone(), b.clone()], ts, author);
        let d2 = compute_revision_seal_digest("cafe\u{0301}\n", &[b, a], ts, author);
        assert_eq!(d1, d2, "NFC and attachment ordering yield identical digest");
        assert_eq!(d1.len(), 64, "64 lowercase hex chars");

        let d3 = compute_revision_seal_digest("caf\u{00e9}!\n", &[], ts, author);
        assert_ne!(d1, d3, "tampered content changes digest");

        let d4 = compute_revision_seal_digest("caf\u{00e9}\n", &[], ts + 1, author);
        assert_ne!(d1, d4, "timestamp millisecond change changes digest");
    }

    #[test]
    fn format_rfc3339_millis_is_stable() {
        assert_eq!(format_sealed_at_rfc3339(0), "1970-01-01T00:00:00.000Z");
        assert_eq!(
            format_sealed_at_rfc3339(1_735_689_600_789),
            "2025-01-01T00:00:00.789Z"
        );
    }
}
