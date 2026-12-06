//! The path of an entry of a bundle as the import reads it: relative, without traversal,
//! drive prefixes or backslashes, within the bundle's depth and lengths, and without the
//! characters that hide a path or turn it around. What it refuses is said of the entry by
//! the caller, which knows the archives it is nested in ([`super::zip_name::EntryPath`]).
//!
//! A path is a page's title as much as a file's name, and a title is a block's: the soft
//! hyphen, the word joiner, the Hangul filler, the blank Braille pattern and the flag of a
//! region are in titles people write, and a bundle takes them. A file of the bundle meets
//! [`fvoci_model::CleanFilename`] where it becomes a file (`staged::upload_name_of`).

use super::summary::BundleLimits;
use super::zip_name::is_macos_metadata;

/// Classification of a validated raw ZIP entry path.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum PathCheck {
    /// A regular relative file path (normalized with `/` separators).
    File(String),
    /// A directory entry (validated for safety, holds no file bytes).
    Directory,
    /// macOS archive metadata (`__MACOSX/...`, `.DS_Store`), validated for safety then ignored.
    MetadataIgnored,
}

/// Whether `ch` has no place in a bundle's path: a control character, a line or paragraph
/// separator, a zero-width space or mark, a mark that turns the direction of the text, or
/// the byte order mark.
pub(crate) fn is_control_or_bidi(ch: char) -> bool {
    ch.is_control()
        || matches!(
            ch,
            '\u{061C}'
                | '\u{200B}'..='\u{200F}'
                | '\u{2028}'..='\u{202E}'
                | '\u{2066}'..='\u{2069}'
                | '\u{FEFF}'
        )
}

/// Validates a raw ZIP entry path against traversal, absolute paths, drive prefixes,
/// backslashes, the characters [`is_control_or_bidi`] refuses, depth, and name length
/// limits.
///
/// # Errors
///
/// Returns why the path is refused, which the caller says of the entry.
pub(crate) fn validate_bundle_path(raw: &str, limits: &BundleLimits) -> Result<PathCheck, String> {
    if raw.is_empty() {
        return Err("has an empty name".to_owned());
    }
    if raw.len() > limits.max_path_bytes {
        return Err(format!("is longer than {} bytes", limits.max_path_bytes));
    }
    if raw.chars().any(is_control_or_bidi) {
        return Err("holds a control, zero-width or bidirectional character".to_owned());
    }
    if raw.contains('\\') {
        return Err("holds a backslash".to_owned());
    }
    if raw.starts_with('/') {
        return Err("is an absolute path".to_owned());
    }
    if has_drive_prefix(raw) {
        return Err("has a drive prefix".to_owned());
    }

    let is_dir = raw.ends_with('/');
    let trimmed = raw.trim_end_matches('/');
    let mut parts = Vec::new();
    for segment in trimmed.split('/') {
        match segment {
            "" if !trimmed.is_empty() => return Err("has an empty segment".to_owned()),
            "" | "." => {}
            ".." => return Err("goes up a folder (`..`)".to_owned()),
            other if has_drive_prefix(other) => return Err("has a drive prefix".to_owned()),
            other if other.chars().count() > limits.max_entry_name_chars => {
                return Err(format!(
                    "has a name longer than {} characters",
                    limits.max_entry_name_chars
                ));
            }
            other => parts.push(other),
        }
    }
    if parts.len() > limits.max_path_depth {
        return Err(format!("is deeper than {} levels", limits.max_path_depth));
    }
    if is_dir || parts.is_empty() {
        return Ok(PathCheck::Directory);
    }
    if is_macos_metadata(&parts) {
        return Ok(PathCheck::MetadataIgnored);
    }
    Ok(PathCheck::File(parts.join("/")))
}

/// Joins a nested ZIP entry's validated relative path onto its enclosing directory prefix,
/// re-checking combined path length and depth bounds.
///
/// # Errors
///
/// Returns why the joined path is refused, which the caller says of the entry.
pub(crate) fn join_bundle_prefix(
    prefix: &str,
    path: &str,
    limits: &BundleLimits,
) -> Result<String, String> {
    if prefix.is_empty() {
        return Ok(path.to_owned());
    }
    let joined = format!("{prefix}/{path}");
    if joined.len() > limits.max_path_bytes {
        return Err(format!(
            "is longer than {} bytes in the archive it is nested in",
            limits.max_path_bytes
        ));
    }
    if joined.split('/').count() > limits.max_path_depth {
        return Err(format!(
            "is deeper than {} levels in the archive it is nested in",
            limits.max_path_depth
        ));
    }
    Ok(joined)
}

/// Whether `segment` begins with a drive (`C:`).
pub(crate) fn has_drive_prefix(segment: &str) -> bool {
    let bytes = segment.as_bytes();
    bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'
}
