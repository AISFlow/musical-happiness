//! Deterministic mapping between a container's uploaded files and standard `CommonMark`
//! relative attachment links (`attachments/<display_name>`).

use std::collections::HashMap;

use fvoci_model::{FileRecord, is_id};
use unicode_normalization::UnicodeNormalization as _;

use super::USER_SCHEME;
use crate::app::export_markdown::names::{Folder, file_name_of};
use crate::app::import::bundle::{has_url_scheme, percent_decode_utf8};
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
    /// Builds deterministic attachment names from container file records ordered oldest-first.
    #[must_use]
    pub(crate) fn from_records(records: &[FileRecord]) -> Self {
        let mut out = Self {
            entries: HashMap::with_capacity(records.len()),
            display_names: HashMap::with_capacity(records.len()),
            original_names: HashMap::with_capacity(records.len()),
        };
        let mut folder = Folder::default();
        for record in records {
            let original_name: String = record.name.nfc().collect();
            let source = if original_name.is_empty() {
                record.stored_name.as_str()
            } else {
                original_name.as_str()
            };
            let (stem, extension) = file_name_of(source);
            let display_name: String = folder.take(&stem, extension).nfc().collect();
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
        format_relative_link(&format!("{ATTACHMENTS_FOLDER}/{name}"))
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

/// Formats a relative Markdown destination per `CommonMark`: bare when it contains no
/// whitespace, control characters, `<`, `>`, `(`, or `)`, and angle-bracketed otherwise.
#[must_use]
pub(crate) fn format_relative_link(path: &str) -> String {
    let needs_angles = path.is_empty()
        || path.chars().any(|ch| {
            ch.is_ascii_whitespace()
                || ch.is_whitespace()
                || ch.is_control()
                || matches!(ch, '<' | '>' | '(' | ')')
        });
    if !needs_angles {
        return path.to_owned();
    }
    let mut out = String::with_capacity(path.len() + 2);
    out.push('<');
    for ch in path.chars() {
        match ch {
            '<' => out.push_str("\\<"),
            '>' => out.push_str("\\>"),
            '\n' => out.push_str("%0A"),
            '\r' => out.push_str("%0D"),
            _ => out.push(ch),
        }
    }
    out.push('>');
    out
}

/// Resolves Markdown images, links, mentions, and block references against a container's
/// deterministic attachment map.
pub(crate) struct ContainerTargets<'a> {
    attachments: &'a ContainerAttachments,
}

impl<'a> ContainerTargets<'a> {
    /// Creates a resolver backed by `attachments`.
    #[must_use]
    pub(crate) fn new(attachments: &'a ContainerAttachments) -> Self {
        Self { attachments }
    }
}

impl AssetResolver for ContainerTargets<'_> {
    fn resolve_image(&mut self, dest: &str) -> ResolvedTarget {
        let raw = unwrap_angle_brackets(dest);
        if has_url_scheme(raw) {
            return ExternalOnlyResolver.resolve_image(raw);
        }
        let normalized = decode_and_normalize(raw);
        if normalized.is_empty() || normalized.starts_with('#') {
            return ExternalOnlyResolver.resolve_image(raw);
        }
        let file_id = strip_attachments_prefix(&normalized)
            .or_else(|| strip_bare_filename(&normalized))
            .and_then(|name| self.attachments.resolve_name(name))
            .map_or_else(|| UNMAPPED_ATTACHMENT_ID.to_owned(), str::to_owned);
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
        if has_url_scheme(raw) {
            return ExternalOnlyResolver.resolve_link(raw);
        }
        let normalized = decode_and_normalize(raw);
        if let Some(name) = strip_attachments_prefix(&normalized) {
            let file_id = self
                .attachments
                .resolve_name(name)
                .map_or_else(|| UNMAPPED_ATTACHMENT_ID.to_owned(), str::to_owned);
            return ResolvedTarget::LocalFile { file_id };
        }
        if let Some(name) = strip_bare_filename(&normalized)
            && !is_id(name)
            && let Some(file_id) = self.attachments.resolve_name(name)
        {
            return ResolvedTarget::LocalFile {
                file_id: file_id.to_owned(),
            };
        }
        ExternalOnlyResolver.resolve_link(raw)
    }
}

/// Trims surrounding whitespace and optional `CommonMark` `<...>` angle brackets.
fn unwrap_angle_brackets(dest: &str) -> &str {
    let trimmed = dest.trim();
    trimmed
        .strip_prefix('<')
        .and_then(|inner| inner.strip_suffix('>'))
        .map_or(trimmed, str::trim)
}

/// Safely percent-decodes `%XX` UTF-8 bytes (falling back to literal on invalid UTF-8 or
/// malformed escapes) and NFC-normalizes the result.
fn decode_and_normalize(raw: &str) -> String {
    let decoded = percent_decode_utf8(raw).unwrap_or_else(|| raw.to_owned());
    decoded.nfc().collect()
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
