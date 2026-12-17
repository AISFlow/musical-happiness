//! Deterministic UTF-8 Markdown rendering and Wiki `[[link]]` resolution for `/dav/vault/**`.
//!
//! `PROPFIND`, `HEAD`, and `GET` all call [`VaultWorkspace::render_note`] on the same
//! projected [`ContainerTree`] so `Content-Length` and strong SHA-256 `ETag` match
//! byte-for-byte across all WebDAV methods.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::sync::Arc;

use fvoci_model::journal::{journal_entry_recorded_at, journal_entry_tags};
use fvoci_model::knowledge::{frontmatter_of, name_key};
use fvoci_model::{Block, ContainerKind, PAGE_ICON_FIELD, Unit, is_id, note_fields};
use unicode_normalization::UnicodeNormalization as _;

use super::parse::strip_md_ext;
use super::tree::{ContainerTree, VaultNoteEntry, VaultRenderContext};
use super::{VaultWorkspace, sha256_hex};
use crate::app::body_markdown::{Exported, Names, body_to_markdown};
use crate::app::export::utc;
use crate::app::export_markdown::names::yaml_text;
use crate::app::export_markdown::vault::{title_links_restored, yaml_key, yaml_value};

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
    /// `reference` syntax, and Wiki `[[path|title]]` links, using preloaded `render_ctx`.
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
        let raw_body = match note.block.body.as_ref() {
            Some(body) => {
                let names = Names {
                    attachments: tree.attachments.clone(),
                    users: render_ctx.users.clone(),
                    views: render_ctx.views.clone(),
                    export: Some(Exported {
                        from: note.folder.clone(),
                        places: Arc::clone(&render_ctx.places),
                    }),
                };
                body_to_markdown(body.document(), &names).markdown
            }
            None => String::new(),
        };
        let body = if tree.container.kind == ContainerKind::Wiki {
            title_links_restored(&raw_body)
        } else {
            raw_body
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

/// Rewrites Wiki `[[path|title]]` and `![[attachment]]` links outside fenced code blocks
/// and inline code spans into `[[<block_id>]]` and standard `CommonMark` attachment links.
pub(super) fn rewrite_wikilinks(markdown: &str, tree: &ContainerTree) -> String {
    let lookup = WikiNoteLookup::from_tree(tree);
    let mut out = String::with_capacity(markdown.len());
    let mut fence: Option<String> = None;
    for line in markdown.split_inclusive('\n') {
        let opened = line.trim_start_matches(' ');
        let marker: String = opened
            .chars()
            .take_while(|c| matches!(c, '`' | '~'))
            .collect();
        if let Some(open) = &fence {
            if marker.len() >= open.len() && marker.starts_with(&open[..1]) {
                fence = None;
            }
            out.push_str(line);
            continue;
        }
        if marker.len() >= 3 && line.len() - opened.len() <= 3 {
            fence = Some(marker);
            out.push_str(line);
            continue;
        }
        let mut rest = line;
        while let Some(tick) = rest.find('`') {
            rewrite_inline_segment(&rest[..tick], &lookup, tree, &mut out);
            let run = rest[tick..].chars().take_while(|c| *c == '`').count();
            let after = &rest[tick + run..];
            let ticks = &rest[tick..tick + run];
            let end = after
                .find(ticks)
                .map_or(tick + run, |close| tick + run + close + run);
            out.push_str(&rest[tick..end]);
            rest = &rest[end..];
        }
        rewrite_inline_segment(rest, &lookup, tree, &mut out);
    }
    out
}

struct WikiNoteLookup {
    by_path: HashMap<String, String>,
    by_name: HashMap<String, Option<String>>,
}

impl WikiNoteLookup {
    fn from_tree(tree: &ContainerTree) -> Self {
        let mut by_path = HashMap::new();
        let mut by_name: HashMap<String, Option<String>> = HashMap::new();
        let mut insert_name = |key: String, id: &str| {
            if key.is_empty() {
                return;
            }
            match by_name.get_mut(&key) {
                None => {
                    by_name.insert(key, Some(id.to_owned()));
                }
                Some(slot) if slot.as_deref() != Some(id) => *slot = None,
                Some(_) => {}
            }
        };
        for note in &tree.notes {
            let rel_joined = note.rel_path.join("/");
            let rel_no_ext = strip_md_ext(&rel_joined);
            by_path.insert(name_key(rel_no_ext), note.block.id.clone());
            let stem = strip_md_ext(&note.name);
            insert_name(name_key(stem), &note.block.id);
            insert_name(name_key(&note.title), &note.block.id);
            for alias in &frontmatter_of(&note.block.fields).aliases {
                insert_name(name_key(alias), &note.block.id);
            }
        }
        Self { by_path, by_name }
    }

    fn resolve(&self, raw_target: &str) -> Option<&str> {
        let trimmed = raw_target.trim();
        let without_anchor = trimmed.split('#').next().unwrap_or(trimmed).trim();
        let cleaned = without_anchor.trim_start_matches("./");
        let without_ext = strip_md_ext(cleaned);
        let key = name_key(without_ext);
        if let Some(id) = self.by_path.get(&key) {
            return Some(id.as_str());
        }
        self.by_name.get(&key).and_then(Option::as_deref)
    }
}

fn rewrite_inline_segment(
    text: &str,
    lookup: &WikiNoteLookup,
    tree: &ContainerTree,
    out: &mut String,
) {
    let mut rest = text;
    while let Some(open) = rest.find("[[") {
        if open > 0 && rest.as_bytes()[open - 1] == b'\\' {
            out.push_str(&rest[..open + 2]);
            rest = &rest[open + 2..];
            continue;
        }
        let embed = open > 0 && rest.as_bytes()[open - 1] == b'!';
        let prefix_end = if embed { open - 1 } else { open };
        let inside = &rest[open + 2..];
        let Some(close) = inside.find("]]") else {
            out.push_str(rest);
            return;
        };
        let raw_inner = &inside[..close];
        if raw_inner.is_empty() || raw_inner.contains(['[', '\n']) {
            out.push_str(&rest[..open + 2]);
            rest = inside;
            continue;
        }
        out.push_str(&rest[..prefix_end]);
        let (target, alias) = split_wikilink_inner(raw_inner);
        if embed {
            let base_target = target.split('#').next().unwrap_or(target).trim();
            if is_id(base_target) {
                out.push_str(&rest[prefix_end..open + 2 + close + 2]);
            } else if let Some((stored, display_name)) = resolve_embed_attachment(target, tree) {
                let alt = alias.unwrap_or(display_name);
                let link = tree.attachments.relative_link(stored);
                if is_image_filename(display_name) {
                    let _ = write!(out, "![{alt}]({link})");
                } else {
                    let _ = write!(out, "[{alt}]({link})");
                }
            } else {
                out.push_str(&rest[prefix_end..open + 2 + close + 2]);
            }
        } else if is_id(target.trim()) {
            let _ = write!(out, "[[{}]]", target.trim());
        } else if let Some(block_id) = lookup.resolve(target) {
            let _ = write!(out, "[[{block_id}]]");
        } else {
            out.push_str(&rest[prefix_end..open + 2 + close + 2]);
        }
        rest = &inside[close + 2..];
    }
    out.push_str(rest);
}

fn split_wikilink_inner(inner: &str) -> (&str, Option<&str>) {
    if let Some((target, alias)) = inner.split_once("\\|") {
        return (target.trim(), Some(alias.trim()).filter(|s| !s.is_empty()));
    }
    if let Some((target, alias)) = inner.split_once('|') {
        return (target.trim(), Some(alias.trim()).filter(|s| !s.is_empty()));
    }
    (inner.trim(), None)
}

fn resolve_embed_attachment<'a>(
    target: &str,
    tree: &'a ContainerTree,
) -> Option<(&'a str, &'a str)> {
    let mut cursor = target.trim();
    while let Some(next) = cursor
        .strip_prefix("../")
        .or_else(|| cursor.strip_prefix("./"))
    {
        cursor = next;
    }
    let name = cursor.strip_prefix("attachments/").unwrap_or(cursor);
    let nfc: String = name.nfc().collect();
    let stored = tree.attachments.resolve_name(&nfc)?;
    let display = tree.attachments.display_name(stored)?;
    Some((stored, display))
}

fn is_image_filename(name: &str) -> bool {
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
    matches!(
        ext.as_deref(),
        Some("png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "bmp" | "avif")
    )
}
