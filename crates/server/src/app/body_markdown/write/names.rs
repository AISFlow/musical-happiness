//! What the Markdown of a body calls what the body names by identifier, and where an
//! export of Markdown files puts it.

use std::collections::HashMap;
use std::sync::Arc;

use super::super::attachments::{ContainerAttachments, format_relative_link};
use super::{as_references, destination};

/// What the Markdown of a body calls what the body names by identifier; one not here is
/// called by its identifier.
#[derive(Debug, Default)]
pub(crate) struct Names {
    /// Deterministic attachment display/original names for the container's files.
    pub(crate) attachments: ContainerAttachments,
    /// The names people are shown by, by their identifiers.
    pub(crate) users: HashMap<String, String>,
    /// The names of the views board views show (their board's title and theirs), by
    /// their identifiers.
    pub(crate) views: HashMap<String, String>,
    /// Set where the body is written into an export of Markdown files
    /// (`export_markdown`): its files and the pages, cards and units it holds are
    /// linked where the export puts them, a person is named in plain text, and what
    /// else a reference names is called by its title where the reader reads it.
    pub(crate) export: Option<Exported>,
}

/// Whether an exported Markdown rendering targets a one-way ZIP archive or a live
/// two-way WebDAV vault (where `GET -> edit -> PUT` must preserve `transclusion`,
/// `mention`, and `reference` nodes losslessly).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum ExportMode {
    /// One-way ZIP/Obsidian archive export (plain-text mentions, titles for external refs).
    #[default]
    Archive,
    /// Two-way live WebDAV vault (`![[id#heading]]`, `@[name](fvoci-user://id)`, `[[id]]`).
    LiveVault,
}

/// Borrowed view of [`Exported`] so vault `PROPFIND Depth: 1` renders notes without
/// cloning container maps or path slices per note.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ExportedRef<'a> {
    /// The folders of the file the body is written to, from the root of the export.
    pub(crate) from: &'a [String],
    /// What the export holds, and the titles of what else the reader reads.
    pub(crate) places: &'a ExportPlaces,
}

/// Borrowed view of [`Names`] for zero-clone rendering across many notes in one container.
#[derive(Debug, Clone, Copy)]
pub(crate) struct NamesRef<'a> {
    pub(crate) attachments: &'a ContainerAttachments,
    pub(crate) users: &'a HashMap<String, String>,
    pub(crate) views: &'a HashMap<String, String>,
    pub(crate) export: Option<ExportedRef<'a>>,
}

impl Names {
    /// Borrows all lookup maps without cloning.
    #[must_use]
    pub(crate) fn as_ref(&self) -> NamesRef<'_> {
        NamesRef {
            attachments: &self.attachments,
            users: &self.users,
            views: &self.views,
            export: self.export.as_ref().map(Exported::as_ref),
        }
    }
}

impl<'a> NamesRef<'a> {
    /// Label text for a file block: its original uploaded name, display name, or ID.
    pub(super) fn file_label(&self, id: &'a str) -> &'a str {
        self.attachments
            .original_name(id)
            .or_else(|| self.attachments.display_name(id))
            .unwrap_or(id)
    }

    /// Whether this rendering is a one-way archive export (not a live round-trip vault).
    pub(super) fn is_archive_export(&self) -> bool {
        self.export
            .is_some_and(|e| e.places.mode == ExportMode::Archive)
    }
}

/// The path from a file in the folder `from` to the file `to`, both from the root of an
/// export: out of the folders `to` is not in, then down into those it is.
pub(crate) fn relative(from: &[String], to: &[String]) -> String {
    let (folders, _) = to
        .split_last()
        .map_or((to, None), |(name, folders)| (folders, Some(name)));
    let common = from
        .iter()
        .zip(folders)
        .take_while(|(one, other)| one == other)
        .count();
    let mut path = "../".repeat(from.len() - common);
    path.push_str(&to[common..].join("/"));
    path
}

/// Where an export of Markdown files puts what a body names, and where the body is.
#[derive(Debug, Clone)]
pub(crate) struct Exported {
    /// The folders of the file the body is written to, from the root of the export.
    pub(crate) from: Vec<String>,
    /// What the export holds, and the titles of what else the reader reads.
    pub(crate) places: Arc<ExportPlaces>,
}

/// What an export of Markdown files holds, by identifier: where each is, from the root
/// of the export.
#[derive(Debug, Default)]
pub(crate) struct ExportPlaces {
    /// The files, by their stored names (a body's `fileId`).
    pub(crate) files: HashMap<String, Vec<String>>,
    /// The pages, cards and units, and their titles.
    pub(crate) blocks: HashMap<String, (Vec<String>, String)>,
    /// The titles of what a reference names that the reader reads and the export does
    /// not hold.
    pub(crate) titles: HashMap<String, String>,
    /// Whether what the export holds is linked by title, as a vault of notes links
    /// ([`super::vault_links`]).
    pub(crate) wiki_links: bool,
    /// One-way archive export (`Archive`) vs live two-way WebDAV vault (`LiveVault`).
    pub(crate) mode: ExportMode,
}

impl Exported {
    /// Borrows `from` and `places` without cloning.
    #[must_use]
    pub(crate) fn as_ref(&self) -> ExportedRef<'_> {
        ExportedRef {
            from: &self.from,
            places: &self.places,
        }
    }
}

impl ExportedRef<'_> {
    /// The link from the body's file to `to`, using `CommonMark` angle brackets only when
    /// required by whitespace, parentheses, angle brackets, or control characters.
    pub(super) fn link(&self, to: &[String]) -> String {
        format_relative_link(&relative(self.from, to))
    }

    /// The link to `to` in a toggle's summary, a block of HTML: without `<…>`, its
    /// spaces written `%20` and the letters HTML reads as markup as references.
    pub(super) fn link_in_summary(&self, to: &[String]) -> String {
        as_references(&destination(&relative(self.from, to).replace(' ', "%20")))
    }

    /// The link to a file the export holds.
    pub(super) fn file(&self, id: &str) -> Option<String> {
        self.places.files.get(id).map(|to| self.link(to))
    }
}

/// Formats a `boardView` node as Markdown for export or inline display.
pub(super) fn board_view_markdown(
    names: NamesRef<'_>,
    id: &str,
    scheme: &str,
    escape_fn: impl Fn(&str, bool) -> String,
) -> String {
    let name = names.views.get(id).map_or("Board view", String::as_str);
    if names.is_archive_export() {
        return escape_fn(name, true);
    }
    format!("[{}]({scheme}{id})", escape_fn(name, false))
}

/// Formats a `syncedBlock` or `actionButton` node as Markdown. An export carries no link
/// into the app, as a board view's does not: a synced block is its label alone there.
pub(super) fn synced_or_button_markdown(
    names: NamesRef<'_>,
    kind: &str,
    attr: &str,
    escape_fn: impl Fn(&str) -> String,
) -> String {
    if kind == "syncedBlock" {
        if names.is_archive_export() {
            return "Synced block".to_owned();
        }
        format!("[Synced block](fvoci://synced-block/{attr})")
    } else {
        format!("[{}]", escape_fn(attr))
    }
}

/// Formats a `callout` block as a GitHub-style alert blockquote.
pub(super) fn callout_markdown(
    tone: &str,
    inner: &str,
    prefix_fn: impl Fn(&str) -> String,
) -> String {
    let marker = match tone {
        "tip" => "TIP",
        "warn" => "WARNING",
        "danger" => "CAUTION",
        _ => "NOTE",
    };
    if inner.is_empty() {
        format!("> [!{marker}]")
    } else {
        format!("> [!{marker}]\n{}", prefix_fn(inner))
    }
}
