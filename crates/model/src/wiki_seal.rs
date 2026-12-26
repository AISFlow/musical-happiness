//! Wiki revision line diffs, immutable SHA-256 ELN revision seals (`연구노트 시점 봉인`)
//! with reviewer/PI counter-signs (`점검자 확인`), and the canonical digest framing.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest as _, Sha256};
use unicode_normalization::UnicodeNormalization as _;

use crate::Body;
use crate::digest::lower_hex;
use crate::file_version::FileVersionDiffHunk;

/// Maximum Unicode scalar values allowed in a seal or counter-sign note.
pub const SEAL_NOTE_MAX_CHARS: usize = 500;

/// The most seals one page holds: each pins a body version (up to 8 MiB) past every
/// retention limit, so the count is bounded per page.
pub const MAX_SEALS_PER_PAGE: i64 = 500;

/// The most seals one page of `listPageRevisionSeals` returns, and its default.
pub const SEAL_LIST_MAX: u32 = 100;

/// Canonical digest framing version identifier recorded in verification responses and receipts.
pub const SEAL_DIGEST_VERSION: &str = "fvoci-eln-seal-v0";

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
    #[schema(max_length = 500)]
    pub note: String,
}

/// Request body for a reviewer or PI counter-signing a sealed wiki revision.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CounterSignSealRequest {
    /// Optional bounded inspection note (at most 500 characters).
    #[serde(default)]
    #[schema(max_length = 500)]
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

/// One attachment of a sealed revision, as the version of the file it was when sealed:
/// later versions of the file leave it as it is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SealedAttachment {
    /// Stored name the revision's body refers to the file by.
    pub name: String,
    /// Identifier of the file.
    pub file_id: String,
    /// The file's version that was sealed; kept while the seal names it.
    pub file_version: i64,
    /// Content-addressed blob holding that version's bytes, or `null` for a file stored
    /// outside the blob store.
    pub blob_id: Option<String>,
    /// Lowercase hex SHA-256 of that version's bytes.
    pub sha256: String,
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
    /// Canonical lowercase hex SHA-256 digest over the page revision, its stored body,
    /// its attachments, the time, and the author (`fvoci-eln-seal-v0`).
    pub content_sha256: String,
    /// The attachments the revision referenced, by stored name, each as the file version
    /// that was sealed.
    pub attachments: Vec<SealedAttachment>,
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
    /// `true` iff the stored revision body and every sealed attachment version recompute
    /// to `expectedSha256`.
    pub verified: bool,
    /// Digest recorded when the revision was sealed.
    pub expected_sha256: String,
    /// Digest freshly recomputed from stored content, or `null` if the revision or a
    /// sealed attachment's bytes are missing.
    pub computed_sha256: Option<String>,
    /// Cryptographic algorithm (`SHA-256`).
    pub digest_algorithm: String,
    /// Canonical byte framing version (`fvoci-eln-seal-v0`).
    pub digest_version: String,
    /// RFC3339 millisecond UTC timestamp encoded in the canonical digest.
    pub sealed_at_rfc3339: String,
    /// Number of attachments the seal holds.
    pub attachment_count: usize,
    /// Stored names of sealed attachments whose bytes were not found during verification.
    #[serde(default)]
    pub missing_attachments: Vec<String>,
    /// The sealed revision record and its reviewer/PI counter-signs.
    pub seal: WikiRevisionSeal,
}

/// What a seal's digest is computed over: the page revision it names, the revision's
/// stored body, its attachments, and who sealed it when.
#[derive(Debug, Clone, Copy)]
pub struct SealDigestInput<'a> {
    /// Organization holding the wiki.
    pub org_id: &'a str,
    /// Wiki holding the page.
    pub wiki_id: &'a str,
    /// The page.
    pub page_id: &'a str,
    /// The page's kept body version.
    pub version: i64,
    /// That version's body as [`canonical_body_json`] writes it.
    pub body_json: &'a str,
    /// The attachments, in any order.
    pub attachments: &'a [SealedAttachment],
    /// Seal time in milliseconds since the Unix epoch.
    pub sealed_at: i64,
    /// Sealing author's user identifier.
    pub author_id: &'a str,
}

/// A time in milliseconds since the Unix epoch that a seal cannot name: outside the
/// years `-9999..=9999`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("{0} ms since the Unix epoch is outside the times a seal can name")]
pub struct SealTimeError(pub i64);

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
///
/// # Errors
///
/// Returns [`SealTimeError`] for a time outside the years `-9999..=9999`, which
/// PostgreSQL can hold but RFC3339 cannot write.
pub fn format_sealed_at_rfc3339(millis: i64) -> Result<String, SealTimeError> {
    let ts = jiff::Timestamp::from_millisecond(millis).map_err(|_| SealTimeError(millis))?;
    let dt = jiff::tz::TimeZone::UTC.to_datetime(ts);
    let ms = dt.subsec_nanosecond().unsigned_abs() / 1_000_000;
    Ok(format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z",
        dt.year(),
        dt.month(),
        dt.day(),
        dt.hour(),
        dt.minute(),
        dt.second(),
        ms
    ))
}

/// The body of a revision as its seal's digest reads it: the stored document as JSON
/// with every object's keys sorted and no whitespace, NFC-normalized. An absent body is
/// `null`. The Markdown rendering of a body drops content (merged cells, breaks in
/// headings) and changes with the dialect, so it is never hashed.
#[must_use]
pub fn canonical_body_json(body: Option<&Body>) -> String {
    let mut out = String::new();
    match body {
        Some(body) => write_canonical(&body.document().0, &mut out),
        None => out.push_str("null"),
    }
    out.nfc().collect()
}

fn write_canonical(value: &Value, out: &mut String) {
    match value {
        Value::Object(fields) => {
            let mut keys: Vec<&String> = fields.keys().collect();
            keys.sort_unstable();
            out.push('{');
            for (index, key) in keys.into_iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                out.push_str(&Value::String(key.clone()).to_string());
                out.push(':');
                write_canonical(&fields[key.as_str()], out);
            }
            out.push('}');
        }
        Value::Array(items) => {
            out.push('[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                write_canonical(item, out);
            }
            out.push(']');
        }
        scalar => out.push_str(&scalar.to_string()),
    }
}

/// Computes the canonical lowercase hex `SHA-256` digest of an ELN revision seal, with
/// unambiguous length-prefixed framing over, in order:
/// - domain tag `fvoci-eln-seal-v0`
/// - the organization, wiki, page and body version sealed
/// - the canonical stored body ([`canonical_body_json`])
/// - each attachment's stored name, file, file version and SHA-256, sorted by name
/// - canonical RFC3339 millisecond UTC timestamp
/// - sealing author's user identifier
///
/// # Errors
///
/// Returns [`SealTimeError`] if `sealed_at` cannot be written as RFC3339.
pub fn compute_revision_seal_digest(input: &SealDigestInput<'_>) -> Result<String, SealTimeError> {
    let sealed_at = format_sealed_at_rfc3339(input.sealed_at)?;
    let mut attachments: Vec<&SealedAttachment> = input.attachments.iter().collect();
    attachments.sort_by(|a, b| (&a.name, &a.sha256).cmp(&(&b.name, &b.sha256)));

    let mut hasher = Sha256::new();
    hasher.update(SEAL_DIGEST_VERSION.as_bytes());
    hasher.update(b"\n");
    push_framed(&mut hasher, b"org_id", input.org_id.as_bytes());
    push_framed(&mut hasher, b"wiki_id", input.wiki_id.as_bytes());
    push_framed(&mut hasher, b"page_id", input.page_id.as_bytes());
    push_framed(
        &mut hasher,
        b"version",
        input.version.to_string().as_bytes(),
    );
    push_framed(&mut hasher, b"body", input.body_json.as_bytes());
    hasher.update(format!("attachments:{}\n", attachments.len()).as_bytes());
    for attachment in attachments {
        push_framed(&mut hasher, b"name", attachment.name.as_bytes());
        push_framed(&mut hasher, b"file_id", attachment.file_id.as_bytes());
        let file_version = attachment.file_version.to_string();
        push_framed(&mut hasher, b"file_version", file_version.as_bytes());
        push_framed(&mut hasher, b"sha256", attachment.sha256.as_bytes());
    }
    push_framed(&mut hasher, b"sealed_at", sealed_at.as_bytes());
    push_framed(&mut hasher, b"author_id", input.author_id.as_bytes());
    Ok(lower_hex(&hasher.finalize()))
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
#[path = "wiki_seal_tests.rs"]
mod tests;
