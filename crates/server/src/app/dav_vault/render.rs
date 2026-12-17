//! Deterministic UTF-8 Markdown rendering for `/dav/vault/**`.
//!
//! `PROPFIND`, `HEAD`, and `GET` all call [`VaultWorkspace::render_note`] on the same
//! projected [`ContainerTree`] so `Content-Length` and strong SHA-256 `ETag` match
//! byte-for-byte across all WebDAV methods without cloning container maps per note.

use std::fmt::Write as _;

use fvoci_model::journal::{journal_entry_recorded_at, journal_entry_tags};
use fvoci_model::knowledge::frontmatter_of;
use fvoci_model::{Block, ContainerKind, PAGE_ICON_FIELD, Unit, note_fields};

use super::tree::{ContainerTree, VaultNoteEntry, VaultRenderContext};
use super::{VaultWorkspace, sha256_hex};
use crate::app::body_markdown::{ExportedRef, NamesRef, body_to_markdown_ref};
use crate::app::export::utc;
use crate::app::export_markdown::names::yaml_text;
use crate::app::export_markdown::vault::{yaml_key, yaml_value};

/// Exact rendered UTF-8 Markdown payload and metadata of one vault note.
#[derive(Debug, Clone)]
pub(crate) struct RenderedNote {
    /// Exact UTF-8 bytes served on `GET` and measured on `HEAD`/`PROPFIND`.
    pub(crate) bytes: Vec<u8>,
    /// Unquoted strong SHA-256 hex digest of `bytes`.
    pub(crate) etag: String,
    /// Exact byte length of `bytes`.
    pub(crate) size: u64,
    /// Block creation timestamp in Unix milliseconds.
    pub(crate) created_at: i64,
    /// Block update timestamp in Unix milliseconds.
    pub(crate) updated_at: i64,
}

impl VaultWorkspace {
    /// Renders `note` inside `tree` into deterministic UTF-8 Markdown with front matter,
    /// standard `CommonMark` `attachments/` links, lossless `transclusion` / `@mention` /
    /// `reference` syntax, and Wiki `[[path|title]]` links, borrowing `render_ctx` without
    /// cloning container lookup maps.
    #[must_use]
    #[expect(
        clippy::unused_self,
        reason = "method belongs to VaultWorkspace alongside prepare_render_context"
    )]
    pub(crate) fn render_note(
        &self,
        tree: &ContainerTree,
        note: &VaultNoteEntry,
        render_ctx: &VaultRenderContext,
    ) -> RenderedNote {
        // In `ExportMode::LiveVault`, `body_to_markdown_ref` already emits real Wiki links
        // as unescaped `[[path|title]]` while escaping literal plain text `[[Text]]` as
        // `\[\[Text\]\]`, so literal plain text survives `GET -> PUT` round-trips intact.
        let body = match note.block.body.as_ref() {
            Some(body) => {
                let names = NamesRef {
                    attachments: &tree.attachments,
                    users: &render_ctx.users,
                    views: &render_ctx.views,
                    export: Some(ExportedRef {
                        from: &note.folder,
                        places: &render_ctx.places,
                    }),
                };
                body_to_markdown_ref(body.document(), names).markdown
            }
            None => String::new(),
        };
        let mut text = render_front_matter(tree.container.kind, &note.block, &note.title);
        if !body.is_empty() {
            text.push_str(&body);
        }
        if !text.ends_with('\n') {
            text.push('\n');
        }
        let bytes = text.into_bytes();
        let size = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
        let etag = sha256_hex(&bytes);
        RenderedNote {
            bytes,
            etag,
            size,
            created_at: note.block.created_at,
            updated_at: note.block.updated_at,
        }
    }
}

/// Renders YAML front matter tailored to `kind` (`Wiki`, `Trip`, `Journal`, `Board`, `Course`).
fn render_front_matter(kind: ContainerKind, block: &Block, title: &str) -> String {
    let mut out = String::from("---\n");
    let _ = writeln!(out, "id: {}", yaml_text(&block.id));
    match kind {
        ContainerKind::Wiki => write_wiki_front_matter(&mut out, block, title),
        ContainerKind::Trip => write_trip_front_matter(&mut out, block, title),
        ContainerKind::Journal => write_journal_front_matter(&mut out, block, title),
        ContainerKind::Board => write_board_front_matter(&mut out, block, title),
        ContainerKind::Course => write_course_front_matter(&mut out, block, title),
        ContainerKind::Diary => {}
    }
    out.push_str("---\n");
    out
}

fn write_wiki_front_matter(out: &mut String, block: &Block, title: &str) {
    let fm = frontmatter_of(&block.fields);
    let _ = writeln!(out, "title: {}", yaml_text(title));
    write_yaml_list(out, "aliases", &fm.aliases);
    write_yaml_list(out, "tags", &fm.tags);
    if let Some(icon) = block
        .fields
        .get(PAGE_ICON_FIELD)
        .and_then(serde_json::Value::as_str)
        && !icon.is_empty()
    {
        let _ = writeln!(out, "icon: {}", yaml_text(icon));
    }
    write_timestamps(out, block);
    for property in &fm.properties {
        let _ = writeln!(out, "{}: {}", yaml_key(&property.key), yaml_value(property));
    }
}

fn write_trip_front_matter(out: &mut String, block: &Block, title: &str) {
    let (section, day_date) = note_fields(&block.fields);
    let _ = writeln!(out, "title: {}", yaml_text(title));
    let _ = writeln!(out, "section: {}", section.as_str());
    if let Some(day) = day_date {
        let _ = writeln!(out, "dayDate: {day}");
    }
    write_timestamps(out, block);
}

fn write_journal_front_matter(out: &mut String, block: &Block, title: &str) {
    let recorded_at = journal_entry_recorded_at(block);
    let tags = journal_entry_tags(block);
    let _ = writeln!(out, "title: {}", yaml_text(title));
    let _ = writeln!(out, "recordedAt: {}", utc(recorded_at));
    write_yaml_list(out, "tags", &tags);
    write_timestamps(out, block);
}

fn write_board_front_matter(out: &mut String, block: &Block, title: &str) {
    if let Some(number) = block.shown_number() {
        let _ = writeln!(out, "number: {number}");
    }
    let _ = writeln!(out, "title: {}", yaml_text(title));
    write_timestamps(out, block);
}

fn write_course_front_matter(out: &mut String, block: &Block, title: &str) {
    let unit = Unit::from(block.clone());
    let _ = writeln!(out, "title: {}", yaml_text(title));
    if let Some(scheduled) = unit.scheduled_date {
        let _ = writeln!(out, "scheduledDate: {scheduled}");
    }
    if let Some(amount) = unit.amount {
        let _ = writeln!(out, "amount: {amount}");
    }
    if let Some(amount_unit) = unit.amount_unit {
        let _ = writeln!(out, "amountUnit: {}", amount_unit.as_str());
    }
    write_timestamps(out, block);
}

fn write_yaml_list(out: &mut String, key: &str, values: &[String]) {
    if values.is_empty() {
        return;
    }
    let _ = writeln!(out, "{key}:");
    for value in values {
        let _ = writeln!(out, "  - {}", yaml_text(value));
    }
}

fn write_timestamps(out: &mut String, block: &Block) {
    let _ = writeln!(out, "created: {}", utc(block.created_at));
    let _ = writeln!(out, "updated: {}", utc(block.updated_at));
}
