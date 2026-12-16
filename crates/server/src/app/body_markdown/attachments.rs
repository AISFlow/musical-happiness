//! Deterministic mapping between a container's uploaded files and standard `CommonMark`
//! relative attachment links (`attachments/<display_name>`).

use std::collections::{HashMap, HashSet};

use fvoci_model::{FileRecord, is_id};
use unicode_normalization::UnicodeNormalization as _;

use super::USER_SCHEME;
use crate::app::import::bundle::has_url_scheme;
use crate::app::import::markdown::{AssetResolver, ExternalOnlyResolver, ResolvedTarget};

/// Folder name holding a container's attachments in Markdown bodies, exports, and WebDAV vaults.
pub(crate) const ATTACHMENTS_FOLDER: &str = "attachments";

/// Placeholder `fileId` returned for an unresolved local attachment target.
///
/// Well-formed under `fvoci_model`'s `fileId` allowlist so `Body::parse` accepts the node,
/// while guaranteed never to match any generated `stored_name` so `check_body_files` refuses
/// it with `400 BodyFileNotOfContainer` and spreadsheet imports emit `BodyFilesDropped`.
const UNMAPPED_ATTACHMENT_ID: &str = "__missing__";

/// Display and original filenames assigned to a single container file record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AttachmentEntry {
    /// Deterministic, collision-free name inside `attachments/` (e.g. `photo (2).jpg`).
    pub(crate) display_name: String,
    /// NFC-normalized uploaded filename (`FileRecord::name`).
    pub(crate) original_name: String,
}

/// Deterministic two-way mapping between a container's stored file IDs and standard
/// `CommonMark` attachment filenames inside `attachments/`.
#[derive(Debug, Clone, Default)]
pub(crate) struct ContainerAttachments {
    entries: HashMap<String, AttachmentEntry>,
    display_names: HashMap<String, String>,
    original_names: HashMap<String, String>,
}

impl ContainerAttachments {
    /// Builds deterministic attachment names from container file records ordered oldest-first,
    /// matching web `buildAttachmentLookup` (`attachments-markdown.ts`).
    #[must_use]
    pub(crate) fn from_records(records: &[FileRecord]) -> Self {
        let mut out = Self {
            entries: HashMap::with_capacity(records.len()),
            display_names: HashMap::with_capacity(records.len()),
            original_names: HashMap::with_capacity(records.len()),
        };
        let mut taken: HashSet<String> = HashSet::with_capacity(records.len());
        for record in records {
            if record.stored_name.is_empty() || out.entries.contains_key(&record.stored_name) {
                continue;
            }
            let original_name: String = record.name.nfc().collect();
            let fallback_source: String;
            let source = if original_name.is_empty() {
                fallback_source = record.stored_name.nfc().collect();
                fallback_source.as_str()
            } else {
                original_name.as_str()
            };
            let display_name = take_display_name(source, &mut taken);
            let file_id = record.stored_name.clone();
            out.display_names
                .insert(display_name.clone(), file_id.clone());
            if !original_name.is_empty() {
                out.original_names
                    .entry(original_name.clone())
                    .or_insert_with(|| file_id.clone());
            }
            out.entries.insert(
                file_id,
                AttachmentEntry {
                    display_name,
                    original_name,
                },
            );
        }
        out
    }

    /// Returns the number of mapped container files.
    #[must_use]
    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }

    /// Returns whether the container has no mapped files.
    #[must_use]
    #[cfg(test)]
    pub(crate) fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Returns the collision-free display filename inside `attachments/` for `file_id`.
    #[must_use]
    pub(crate) fn display_name(&self, file_id: &str) -> Option<&str> {
        self.entries
            .get(file_id)
            .map(|entry| entry.display_name.as_str())
    }

    /// Returns the NFC original uploaded filename for `file_id`, when non-empty.
    #[must_use]
    pub(crate) fn original_name(&self, file_id: &str) -> Option<&str> {
        self.entries
            .get(file_id)
            .filter(|entry| !entry.original_name.is_empty())
            .map(|entry| entry.original_name.as_str())
    }

    /// Formats the `CommonMark` destination `attachments/<display_name>` for `file_id`,
    /// falling back to `attachments/<file_id>` when `file_id` has no record.
    #[must_use]
    pub(crate) fn relative_link(&self, file_id: &str) -> String {
        let name = self.display_name(file_id).unwrap_or(file_id);
        format_attachment_target(name)
    }

    /// Resolves an NFC-normalized attachment filename (display name first, then original name)
    /// to its canonical `stored_name` (`file_id`).
    #[must_use]
    pub(crate) fn resolve_name(&self, nfc_name: &str) -> Option<&str> {
        self.display_names
            .get(nfc_name)
            .or_else(|| self.original_names.get(nfc_name))
            .map(String::as_str)
    }
}

/// Splits `name` into `(stem, extension)` when the suffix after the last `.` is 1..=16 ASCII
/// alphanumerics and the stem is non-empty; otherwise returns `(name, "")`.
fn split_plain_extension(name: &str) -> (&str, &str) {
    let Some((stem, extension)) = name.rsplit_once('.') else {
        return (name, "");
    };
    if stem.is_empty()
        || !(1..=16).contains(&extension.len())
        || !extension.bytes().all(|byte| byte.is_ascii_alphanumeric())
    {
        return (name, "");
    }
    (stem, &name[stem.len()..])
}

/// Disambiguates `name` case-insensitively (`stem (2).ext`, `stem (3).ext`, ...), skipping
/// names already present in `taken`.
fn take_display_name(name: &str, taken: &mut HashSet<String>) -> String {
    let (stem, extension) = split_plain_extension(name);
    let mut count = 1_usize;
    loop {
        let candidate = if count == 1 {
            name.to_owned()
        } else {
            format!("{stem} ({count}){extension}")
        };
        if taken.insert(candidate.to_lowercase()) {
            return candidate;
        }
        count += 1;
    }
}

/// Formats `display_name` as a `CommonMark` destination under `attachments/`, matching web
/// `formatAttachmentTarget` (`attachments-markdown.ts`) byte-for-byte.
#[must_use]
pub(crate) fn format_attachment_target(display_name: &str) -> String {
    let leading_spaces = display_name
        .bytes()
        .take_while(|&byte| byte == b' ')
        .count();
    let after_leading = &display_name[leading_spaces..];
    let trailing_spaces = after_leading
        .bytes()
        .rev()
        .take_while(|&byte| byte == b' ')
        .count();
    let middle = &after_leading[..after_leading.len() - trailing_spaces];

    let needs_angles = display_name.chars().any(|ch| {
        ch.is_whitespace() || ch.is_ascii_control() || matches!(ch, '<' | '>' | '(' | ')')
    });
    let mut out = String::with_capacity(
        ATTACHMENTS_FOLDER.len() + 1 + display_name.len() + usize::from(needs_angles) * 2,
    );
    if needs_angles {
        out.push('<');
    }
    out.push_str(ATTACHMENTS_FOLDER);
    out.push('/');
    for _ in 0..leading_spaces {
        out.push_str("%20");
    }
    push_destination_encoded(middle, &mut out);
    for _ in 0..trailing_spaces {
        out.push_str("%20");
    }
    if needs_angles {
        out.push('>');
    }
    out
}

/// Formats a relative Markdown destination per `CommonMark`: bare when it contains no
/// whitespace, control characters, `<`, `>`, `(`, or `)`, and angle-bracketed otherwise,
/// while percent-encoding `%XX` hex prefixes and HTML-entity/destination delimiters.
#[must_use]
pub(crate) fn format_relative_link(path: &str) -> String {
    let needs_angles = path.is_empty()
        || path
            .chars()
            .any(|ch| ch.is_whitespace() || ch.is_control() || matches!(ch, '<' | '>' | '(' | ')'));
    let mut out = String::with_capacity(path.len() + usize::from(needs_angles) * 2);
    if needs_angles {
        out.push('<');
    }
    push_destination_encoded(path, &mut out);
    if needs_angles {
        out.push('>');
    }
    out
}

/// Appends `text` to `out`, percent-encoding `%` before 2 ASCII hex digits (`%25`), `\`, `&`,
/// `<`, `>`, `\r`, and `\n` so `CommonMark` parsers preserve exact filenames on round-trip.
fn push_destination_encoded(text: &str, out: &mut String) {
    let bytes = text.as_bytes();
    for (idx, ch) in text.char_indices() {
        match ch {
            '%' if is_percent_hex_at(bytes, idx) => out.push_str("%25"),
            '\\' => out.push_str("%5C"),
            '&' => out.push_str("%26"),
            '<' => out.push_str("%3C"),
            '>' => out.push_str("%3E"),
            '\r' => out.push_str("%0D"),
            '\n' => out.push_str("%0A"),
            _ => out.push(ch),
        }
    }
}

fn is_percent_hex_at(bytes: &[u8], idx: usize) -> bool {
    bytes.get(idx + 1).is_some_and(u8::is_ascii_hexdigit)
        && bytes.get(idx + 2).is_some_and(u8::is_ascii_hexdigit)
}

/// Resolves Markdown images, links, mentions, and block references against a container's
/// deterministic attachment map.
pub(crate) struct ContainerTargets<'a> {
    attachments: &'a ContainerAttachments,
}

/// Scope for raw-NFC fallback lookup when a destination contains `%`.
#[derive(Clone, Copy)]
enum RawNfcScope {
    /// Only match `attachments/<name>` paths (used for explicit attachment links).
    AttachmentsOnly,
    /// Match either `attachments/<name>` or a bare filename (never matching a `UUIDv7` ID).
    AttachmentsOrBare,
}

impl<'a> ContainerTargets<'a> {
    /// Creates a resolver backed by `attachments`.
    #[must_use]
    pub(crate) fn new(attachments: &'a ContainerAttachments) -> Self {
        Self { attachments }
    }

    /// Fallback lookup against the raw NFC target for filenames literally containing `%XX`.
    /// Callers must only invoke this after confirming the decoded path is traversal-safe.
    fn resolve_raw_nfc(&self, raw: &str, scope: RawNfcScope) -> Option<String> {
        if !raw.contains('%') {
            return None;
        }
        let raw_nfc: String = raw.nfc().collect();
        let name = match scope {
            RawNfcScope::AttachmentsOnly => strip_attachments_prefix(&raw_nfc)?,
            RawNfcScope::AttachmentsOrBare => {
                let candidate =
                    strip_attachments_prefix(&raw_nfc).or_else(|| strip_bare_filename(&raw_nfc))?;
                if is_id(candidate) {
                    return None;
                }
                candidate
            }
        };
        self.attachments.resolve_name(name).map(str::to_owned)
    }
}

impl AssetResolver for ContainerTargets<'_> {
    fn resolve_image(&mut self, dest: &str) -> ResolvedTarget {
        let raw = unwrap_angle_brackets(dest);
        let lead = raw.trim_start();
        if lead.is_empty() || has_url_scheme(lead) || lead.starts_with(['#', '/']) {
            return ExternalOnlyResolver.resolve_image(raw);
        }
        let normalized = decode_and_normalize(raw);
        let norm_lead = normalized.trim_start();
        if norm_lead.is_empty() || has_url_scheme(norm_lead) || norm_lead.starts_with(['#', '/']) {
            return ExternalOnlyResolver.resolve_image(raw);
        }
        let Some(decoded_name) =
            strip_attachments_prefix(&normalized).or_else(|| strip_bare_filename(&normalized))
        else {
            return ExternalOnlyResolver.resolve_image(raw);
        };
        let file_id = self
            .attachments
            .resolve_name(decoded_name)
            .map(str::to_owned)
            .or_else(|| self.resolve_raw_nfc(raw, RawNfcScope::AttachmentsOrBare))
            .unwrap_or_else(|| UNMAPPED_ATTACHMENT_ID.to_owned());
        ResolvedTarget::LocalImage { file_id }
    }

    fn resolve_link(&mut self, dest: &str) -> ResolvedTarget {
        let raw = unwrap_angle_brackets(dest);
        if let Some(id) = raw.strip_prefix(USER_SCHEME)
            && !id.is_empty()
            && !id.contains(['/', '?', '#'])
            && is_id(id)
        {
            return ResolvedTarget::Mention {
                user_id: id.to_owned(),
            };
        }
        if is_id(raw) {
            return ResolvedTarget::InternalReference {
                block_id: raw.to_owned(),
            };
        }
        let lead = raw.trim_start();
        if lead.is_empty() || has_url_scheme(lead) || lead.starts_with(['#', '/']) {
            return ExternalOnlyResolver.resolve_link(raw);
        }
        let normalized = decode_and_normalize(raw);
        let norm_lead = normalized.trim_start();
        if norm_lead.is_empty() || has_url_scheme(norm_lead) || norm_lead.starts_with(['#', '/']) {
            return ExternalOnlyResolver.resolve_link(raw);
        }
        if let Some(name) = strip_attachments_prefix(&normalized) {
            let file_id = self
                .attachments
                .resolve_name(name)
                .map(str::to_owned)
                .or_else(|| self.resolve_raw_nfc(raw, RawNfcScope::AttachmentsOnly))
                .unwrap_or_else(|| UNMAPPED_ATTACHMENT_ID.to_owned());
            return ResolvedTarget::LocalFile { file_id };
        }
        if let Some(name) = strip_bare_filename(&normalized)
            && !is_id(name)
        {
            let found = self
                .attachments
                .resolve_name(name)
                .map(str::to_owned)
                .or_else(|| self.resolve_raw_nfc(raw, RawNfcScope::AttachmentsOrBare));
            if let Some(file_id) = found {
                return ResolvedTarget::LocalFile { file_id };
            }
        }
        ExternalOnlyResolver.resolve_link(raw)
    }
}

/// Unwraps outer `^\s*<([^>\r\n]*)>\s*$` without trimming the inner content, leaving
/// destinations that are not angle-bracketed untouched.
fn unwrap_angle_brackets(dest: &str) -> &str {
    let trimmed = dest.trim();
    if let Some(inner) = trimmed
        .strip_prefix('<')
        .and_then(|rest| rest.strip_suffix('>'))
        && !inner.contains(['>', '\r', '\n'])
    {
        inner
    } else {
        dest
    }
}

/// Piecewise UTF-8 percent-decoding followed by NFC normalization: contiguous valid UTF-8
/// `(?:%[0-9A-Fa-f]{2})+` runs are decoded while malformed escapes and invalid UTF-8 byte
/// runs stay literal.
fn decode_and_normalize(raw: &str) -> String {
    safe_percent_decode(raw).nfc().collect()
}

fn safe_percent_decode(raw: &str) -> String {
    if !raw.contains('%') {
        return raw.to_owned();
    }
    let bytes = raw.as_bytes();
    let mut out = String::with_capacity(raw.len());
    let mut literal_start = 0;
    let mut idx = 0;
    while idx < bytes.len() {
        if bytes[idx] == b'%' && parse_percent_byte(bytes, idx).is_some() {
            out.push_str(&raw[literal_start..idx]);
            let run_start = idx;
            let mut decoded = Vec::new();
            while let Some(byte) = parse_percent_byte(bytes, idx) {
                decoded.push(byte);
                idx += 3;
            }
            match std::str::from_utf8(&decoded) {
                Ok(valid) => out.push_str(valid),
                Err(_) => out.push_str(&raw[run_start..idx]),
            }
            literal_start = idx;
        } else {
            idx += 1;
        }
    }
    out.push_str(&raw[literal_start..]);
    out
}

fn parse_percent_byte(bytes: &[u8], at: usize) -> Option<u8> {
    if bytes.get(at) != Some(&b'%') {
        return None;
    }
    let hi = hex_nibble(*bytes.get(at + 1)?)?;
    let lo = hex_nibble(*bytes.get(at + 2)?)?;
    Some((hi << 4) | lo)
}

fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// Extracts `<name>` from `(?:(?:\.\./)+|\./)?attachments/([^/]+)`.
fn strip_attachments_prefix(path: &str) -> Option<&str> {
    let rest = if let Some(after_dot) = path.strip_prefix("./") {
        after_dot
    } else {
        let mut cursor = path;
        while let Some(after_parent) = cursor.strip_prefix("../") {
            cursor = after_parent;
        }
        cursor
    };
    let name = rest.strip_prefix(ATTACHMENTS_FOLDER)?.strip_prefix('/')?;
    if name.is_empty() || name == "." || name == ".." || name.contains('/') {
        return None;
    }
    Some(name)
}

/// Extracts `<name>` from a bare filename `(?:\./)?([^/]+)` that does not start with `#`.
fn strip_bare_filename(path: &str) -> Option<&str> {
    if path.starts_with('#') {
        return None;
    }
    let name = path.strip_prefix("./").unwrap_or(path);
    if name.is_empty() || name.starts_with('#') || name == "." || name == ".." || name.contains('/')
    {
        return None;
    }
    Some(name)
}
