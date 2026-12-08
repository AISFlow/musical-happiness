//! WebDAV path segment decoding, NFC canonicalization and Windows-projection checks.
//!
//! Every request path segment, `Destination` segment, TUS `filename` and
//! `DAV:displayname` passes through [`DavSegment`], backed by [`CleanFilename`].
//! Lookups canonicalize NFD to NFC so Finder's decomposed URLs find the NFC node;
//! writes additionally refuse any segment whose Windows projection differs from
//! itself, so a Windows `WebClient` mount never encounters an unopenable name.

use std::borrow::Cow;
use std::fmt;

use fvoci_model::{CleanFilename, MAX_FILENAME_BYTES, UnfitFilename};
use percent_encoding::percent_decode_str;

use crate::xml::Status;

/// Why a raw URL segment or `DAV:displayname` cannot be used in WebDAV.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PathError {
    /// Raw URL contained an unencoded fragment (`#`).
    #[error("request path contains an unencoded '#' fragment")]
    Fragment,
    /// Percent-decoded bytes are not valid UTF-8.
    #[error("path segment is not valid UTF-8")]
    InvalidUtf8,
    /// A `%` not followed by two hexadecimal digits.
    #[error("path segment has a malformed percent escape")]
    MalformedEscape,
    /// Empty interior segment (`//`) or dot segment (`.` / `..`).
    #[error("path contains an empty or dot segment")]
    DotOrEmptySegment,
    /// Percent-decoded segment contains a path separator (`/` or `\`).
    #[error(r"filename cannot contain `/` or `\`")]
    PathSeparator,
    /// NFC segment exceeds [`MAX_FILENAME_BYTES`] bytes (never silently truncated).
    #[error("filename exceeds {MAX_FILENAME_BYTES} bytes")]
    TooLong,
    /// Rejected by [`CleanFilename`] (control/invisible characters, blank, or dots).
    #[error("filename {0}")]
    Unfit(UnfitFilename),
    /// The Windows projection ([`CleanFilename::windows_safe`]) would alter this name
    /// (`< > : " \ | ? *`, trailing space/dot, or a Windows reserved device stem).
    #[error(
        "filename is not allowed on Windows (contains a forbidden character, ends with a space or dot, or uses a reserved device name)"
    )]
    NotWindowsSafe,
}

impl PathError {
    /// Always 400 Bad Request.
    #[must_use]
    pub fn status(&self) -> Status {
        Status::BadRequest
    }
}

/// A single WebDAV path segment in canonical NFC form.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct DavSegment(CleanFilename);

impl DavSegment {
    /// Parses a single **raw** (still percent-encoded) URL segment for read-only
    /// lookup: rejects unencoded `#`, invalid UTF-8, dot segments, `%2F`/`%5C`,
    /// control/hidden chars, and overlong names, and canonicalizes NFD to NFC.
    ///
    /// # Errors
    ///
    /// Returns [`PathError`] (HTTP 400) if the raw segment is malformed.
    pub fn parse_raw_lookup(raw: &str) -> Result<Self, PathError> {
        let decoded = decode_raw_segment(raw)?;
        Self::parse_decoded_lookup(&decoded)
    }

    /// Parses a single **raw** (still percent-encoded) URL segment for a write
    /// operation (`PUT`, `MKCOL`, `COPY`/`MOVE` destination, unmapped `LOCK`):
    /// performs all [`Self::parse_raw_lookup`] checks and additionally refuses any
    /// segment whose Windows projection would change it.
    ///
    /// # Errors
    ///
    /// Returns [`PathError`] (HTTP 400) with a plain reason; never silently renames.
    pub fn parse_raw_write(raw: &str) -> Result<Self, PathError> {
        let segment = Self::parse_raw_lookup(raw)?;
        segment.require_windows_safe()
    }

    /// Parses an already-decoded filename (e.g., TUS `Upload-Metadata` `filename` or
    /// `DAV:displayname`) for a write operation: NFC-normalizes and refuses any name
    /// with `/`, `\`, control/hidden chars, length > 255 B, or non-Windows-safe forms.
    ///
    /// # Errors
    ///
    /// Returns [`PathError`] (HTTP 400) with a plain reason; never silently renames.
    pub fn parse_name_write(name: &str) -> Result<Self, PathError> {
        let segment = Self::parse_decoded_lookup(name)?;
        segment.require_windows_safe()
    }

    /// Parses a decoded segment for lookup (NFC without Windows-safe refusal).
    fn parse_decoded_lookup(decoded: &str) -> Result<Self, PathError> {
        if decoded.is_empty() || decoded == "." || decoded == ".." {
            return Err(PathError::DotOrEmptySegment);
        }
        if decoded.contains(['/', '\\']) {
            return Err(PathError::PathSeparator);
        }
        let clean = CleanFilename::parse_exact_segment(decoded).map_err(|err| match err {
            UnfitFilename::TooLong => PathError::TooLong,
            other => PathError::Unfit(other),
        })?;
        Ok(Self(clean))
    }

    fn require_windows_safe(self) -> Result<Self, PathError> {
        if !self.0.is_windows_safe() {
            return Err(PathError::NotWindowsSafe);
        }
        Ok(self)
    }

    /// The canonical NFC segment string.
    #[must_use]
    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }

    /// The underlying [`CleanFilename`].
    #[must_use]
    pub fn as_clean(&self) -> &CleanFilename {
        &self.0
    }

    /// Consumes `self` into the canonical NFC [`String`].
    #[must_use]
    pub fn into_string(self) -> String {
        self.0.into_string()
    }
}

impl AsRef<str> for DavSegment {
    fn as_ref(&self) -> &str {
        self.0.as_str()
    }
}

impl fmt::Display for DavSegment {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0.as_str())
    }
}

/// Whether path segments are being parsed for a read/lookup or a write/creation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PathMode {
    /// Lookup: canonicalizes NFD to NFC without refusing non-Windows-safe names
    /// (missing non-Windows-safe names answer 404 naturally).
    Lookup,
    /// Write: refuses any segment that Windows projection would alter with 400.
    Write,
}

/// Decodes a relative raw URL tail (after a root prefix such as `/dav/personal`) into
/// canonical NFC segments. Trailing `/` is stripped (collections allow it); interior
/// empty segments (`a//b`), dot segments (`.` / `..`), unencoded `#`, and non-UTF-8
/// percent escapes are refused.
///
/// When `mode` is [`PathMode::Write`], every segment must also be Windows-safe.
///
/// # Errors
///
/// Returns [`PathError`] (HTTP 400) if any segment is invalid.
pub fn parse_relative_path(raw_tail: &str, mode: PathMode) -> Result<Vec<DavSegment>, PathError> {
    if raw_tail.contains('#') {
        return Err(PathError::Fragment);
    }
    // The separator after the root is the caller's: `raw_tail` is what follows it.
    if raw_tail.is_empty() {
        return Ok(Vec::new());
    }
    let trimmed = raw_tail.strip_suffix('/').unwrap_or(raw_tail);
    let mut segments = Vec::new();
    for raw in trimmed.split('/') {
        if raw.is_empty() {
            return Err(PathError::DotOrEmptySegment);
        }
        let seg = match mode {
            PathMode::Lookup => DavSegment::parse_raw_lookup(raw)?,
            PathMode::Write => DavSegment::parse_raw_write(raw)?,
        };
        segments.push(seg);
    }
    Ok(segments)
}

fn decode_raw_segment(raw: &str) -> Result<String, PathError> {
    if raw.contains('#') {
        return Err(PathError::Fragment);
    }
    if raw.is_empty() || raw == "." || raw == ".." {
        return Err(PathError::DotOrEmptySegment);
    }
    // Decoding would keep a bad escape as it is, and two URLs would name one file.
    let bytes = raw.as_bytes();
    let escapes_ok = bytes.iter().enumerate().all(|(at, &byte)| {
        byte != b'%'
            || bytes
                .get(at + 1..at + 3)
                .is_some_and(|hex| hex.iter().all(u8::is_ascii_hexdigit))
    });
    if !escapes_ok {
        return Err(PathError::MalformedEscape);
    }
    percent_decode_str(raw)
        .decode_utf8()
        .map(Cow::into_owned)
        .map_err(|_| PathError::InvalidUtf8)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Decomposed (NFD) form of `한글 보고서 2026.pdf`.
    const NFD_HANGUL_REPORT: &str = "\u{1112}\u{1161}\u{11ab}\u{1100}\u{1173}\u{11af} \u{1107}\u{1169}\u{1100}\u{1169}\u{1109}\u{1165} 2026.pdf";

    /// Decomposed (NFD) form of `한글 보고서: 2026?.pdf`.
    const NFD_HANGUL_UNSAFE: &str = "\u{1112}\u{1161}\u{11ab}\u{1100}\u{1173}\u{11af} \u{1107}\u{1169}\u{1100}\u{1169}\u{1109}\u{1165}: 2026?.pdf";

    #[test]
    fn nfd_hangul_canonicalizes_to_nfc_on_both_write_and_lookup() {
        assert_ne!(NFD_HANGUL_REPORT, "한글 보고서 2026.pdf");
        let encoded = percent_encoding::utf8_percent_encode(
            NFD_HANGUL_REPORT,
            percent_encoding::NON_ALPHANUMERIC,
        )
        .to_string();
        let written = DavSegment::parse_raw_write(&encoded).expect("valid Hangul NFC");
        let looked = DavSegment::parse_raw_lookup(&encoded).expect("lookup NFC");
        assert_eq!(written.as_str(), "한글 보고서 2026.pdf");
        assert_eq!(looked, written);
    }

    #[test]
    fn windows_unsafe_names_are_refused_on_write_never_renamed() {
        for bad in [
            NFD_HANGUL_UNSAFE,
            "NUL.pdf",
            "con.txt",
            "COM1",
            "LPT9.doc",
            "trailing-space ",
            "trailing-dot.",
            "a:b.pdf",
            "a?b.pdf",
            "a*b.pdf",
            "a<b.pdf",
            "a>b.pdf",
            "a|b.pdf",
            "a\"b.pdf",
        ] {
            let err = DavSegment::parse_name_write(bad).expect_err(bad);
            assert_eq!(err, PathError::NotWindowsSafe, "{bad:?}");
            assert_eq!(err.status(), Status::BadRequest);
        }
        assert_eq!(
            DavSegment::parse_raw_write("a%5Cb.txt"),
            Err(PathError::PathSeparator)
        );
        assert_eq!(
            DavSegment::parse_raw_write("a%2Fb.txt"),
            Err(PathError::PathSeparator)
        );
    }

    #[test]
    fn percent_encoded_hash_is_allowed_while_raw_fragment_is_refused() {
        let seg = DavSegment::parse_raw_write("put%23test").expect("litmus put%23test");
        assert_eq!(seg.as_str(), "put#test");
        assert_eq!(
            parse_relative_path("frag/#ment", PathMode::Lookup),
            Err(PathError::Fragment)
        );
    }

    #[test]
    fn a_slash_after_the_root_and_a_bad_escape_are_refused() {
        assert_eq!(parse_relative_path("", PathMode::Lookup), Ok(Vec::new()));
        let collection = parse_relative_path("a/", PathMode::Lookup).expect("a collection");
        assert_eq!(collection.len(), 1);
        for tail in ["/", "//", "/a", "a//"] {
            let parsed = parse_relative_path(tail, PathMode::Lookup);
            assert_eq!(parsed, Err(PathError::DotOrEmptySegment), "{tail}");
        }
        for raw in ["report%2", "a%", "%zz", "%2G"] {
            let parsed = DavSegment::parse_raw_lookup(raw);
            assert_eq!(parsed, Err(PathError::MalformedEscape), "{raw}");
        }
        let escaped = DavSegment::parse_raw_lookup("report%252").expect("an escaped %");
        assert_eq!(escaped.as_str(), "report%2");
    }

    #[test]
    fn invalid_utf8_dots_and_overlong_segments_are_refused() {
        assert_eq!(
            DavSegment::parse_raw_lookup("%FF%FE"),
            Err(PathError::InvalidUtf8)
        );
        assert_eq!(
            parse_relative_path("a/../b", PathMode::Lookup),
            Err(PathError::DotOrEmptySegment)
        );
        assert_eq!(
            parse_relative_path("a//b", PathMode::Lookup),
            Err(PathError::DotOrEmptySegment)
        );
        let too_long = "a".repeat(MAX_FILENAME_BYTES + 1);
        assert_eq!(
            DavSegment::parse_name_write(&too_long),
            Err(PathError::TooLong)
        );
    }
}
