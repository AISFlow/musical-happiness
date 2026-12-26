//! Exporting a wiki as a vault of notes (`exportObsidianVault`): the Markdown files of
//! [`super`], but each page's front matter holds its other names, its tags and its
//! properties as such a vault reads them, a page the vault holds is linked by title
//! (`[[folder/name|title]]`), a link by title that waits for its page stays one, and the
//! files the pages show are in `attachments/`. A file has no heading of its title: a
//! vault shows its name, and its front matter has the title as it is.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::sync::Arc;

use fvoci_model::knowledge::{
    PageProperty, PropertyKind, PropertyScalar, frontmatter_of, is_address,
};
use fvoci_model::{Block, Container, ContainerKind, PAGE_ICON_FIELD};

use super::layout::{Placed, layout};
use super::names::{name_of, yaml_text};
use super::{file_places, kind_name};
use crate::app::body_markdown::{ContainerAttachments, Exported, MarkdownReader};
use crate::app::export::{ExportedArchive, utc};
use crate::app::{App, Slot};
use crate::error::AppError;
use crate::metrics::ContainerWork;

/// The folder of a vault that holds the files its notes show.
pub(crate) const VAULT_FILES_FOLDER: &str = crate::app::body_markdown::ATTACHMENTS_FOLDER;

impl App {
    /// Builds the export of the wiki `container` as a vault of notes, as `reader` reads
    /// it, in a temporary file, and returns it open with the export's `slot`, as
    /// [`App::export_markdown`] does.
    ///
    /// # Errors
    ///
    /// Returns 400 for a container that is no wiki, the store's error if what it holds
    /// cannot be read, or a server error if the archive cannot be written.
    pub async fn export_obsidian_vault(
        &self,
        reader: MarkdownReader<'_>,
        container: &Container,
        slot: Option<Slot>,
    ) -> Result<(ExportedArchive, Option<Slot>), AppError> {
        if container.kind != ContainerKind::Wiki {
            return Err(AppError::bad_request("only a wiki is exported as a vault"));
        }
        self.write_container_bodies(&container.id).await?;
        let blocks = self.blocks_for_container(&container.id).await?;
        let root = vec![name_of(&container.title, kind_name(container.kind))];
        let entries = layout(
            container.kind,
            &container.title,
            &root,
            &blocks,
            VAULT_FILES_FOLDER,
        );
        let records = self.store().get_files_of_container(&container.id).await?;
        let container_attachments = ContainerAttachments::from_records(&records);
        let files = file_places(
            &root,
            &entries,
            &HashMap::new(),
            &records,
            VAULT_FILES_FOLDER,
        );
        let mut places = self
            .export_places(reader, &entries, &files, &HashSet::default())
            .await?;
        places.wiki_links = true;
        let places = Arc::new(places);

        let mut writer = self.new_archive("zip", slot).await?;
        for one in &entries {
            let exported = Exported {
                from: one.folder.clone(),
                places: Arc::clone(&places),
            };
            let body = self
                .body_in_exported_markdown(
                    reader,
                    &container.id,
                    one.block.body.as_ref(),
                    exported,
                    Some(&container_attachments),
                )
                .await?;
            let text = note_text(one, &body);
            writer.start_entry(&one.path().join("/")).await?;
            writer.write(text.as_bytes()).await?;
        }
        for (stored, to) in &files {
            if !self
                .write_file(&mut writer, &container.id, stored, &to.join("/"))
                .await?
            {
                tracing::warn!(
                    container_id = container.id,
                    file = stored,
                    "a file a page shows is missing from the vault export"
                );
            }
        }
        writer.finish().await?;
        let archive = writer.open().await?;
        self.metrics().container_copied(
            ContainerWork::Export,
            super::super::container_copies::counted_as(container.kind),
        );
        Ok((archive, writer.take_slot()))
    }
}

/// The text of a note: its front matter, then its body with its links by title as a
/// vault reads them.
fn note_text(one: &Placed<'_>, body: &str) -> String {
    let mut text = vault_front_matter(one.block, &one.title);
    text.push_str(&title_links_restored(body));
    if !text.ends_with('\n') {
        text.push('\n');
    }
    text
}

/// The front matter of a note: its title, its other names and its tags as lists, its
/// icon, when it was made and changed, and its properties, each a value of its kind.
pub(super) fn vault_front_matter(block: &Block, title: &str) -> String {
    let frontmatter = frontmatter_of(&block.fields);
    let mut out = String::from("---\n");
    let _ = writeln!(out, "title: {}", yaml_text(title));
    for (key, values) in [
        ("aliases", &frontmatter.aliases),
        ("tags", &frontmatter.tags),
    ] {
        if !values.is_empty() {
            let _ = writeln!(out, "{key}:");
            for value in values {
                let _ = writeln!(out, "  - {}", yaml_text(value));
            }
        }
    }
    if let Some(icon) = block
        .fields
        .0
        .get(PAGE_ICON_FIELD)
        .and_then(|icon| icon.as_str())
        && !icon.is_empty()
    {
        let _ = writeln!(out, "icon: {}", yaml_text(icon));
    }
    let _ = writeln!(out, "created: {}", utc(block.created_at));
    let _ = writeln!(out, "updated: {}", utc(block.updated_at));
    for property in &frontmatter.properties {
        let _ = writeln!(out, "{}: {}", yaml_key(&property.key), yaml_value(property));
    }
    out.push_str("---\n");
    out
}

/// A name as a key of front matter: as it is where YAML reads it so, else quoted.
pub(in crate::app) fn yaml_key(key: &str) -> String {
    let plain = key
        .chars()
        .all(|letter| letter.is_alphanumeric() || matches!(letter, ' ' | '_' | '-' | '.'))
        && key.starts_with(|letter: char| letter.is_alphanumeric() || letter == '_')
        && !key.ends_with(' ');
    if plain {
        key.to_owned()
    } else {
        yaml_text(key)
    }
}

/// A property's value as front matter writes it: a number, `true` or `false`, a day and
/// an address as they are, which a vault reads as such (an address without spaces, that
/// ends in no `:`, YAML reads plain as it was); any other text quoted.
pub(in crate::app) fn yaml_value(property: &PageProperty) -> String {
    match (&property.value, property.kind) {
        (PropertyScalar::Bool(value), _) => value.to_string(),
        (PropertyScalar::Number(value), _) => value.to_string(),
        (PropertyScalar::Text(day), PropertyKind::Date) => day.clone(),
        (PropertyScalar::Text(address), PropertyKind::Url)
            if is_address(address) && !address.ends_with(':') =>
        {
            address.clone()
        }
        (PropertyScalar::Text(text), _) => yaml_text(text),
    }
}

/// The Markdown of a body with each link by title its text holds (`[[Title]]`, which
/// the writer escapes as `\[\[Title\]\]`) written as one again, the letters escaped
/// inside it as they are; in a table, a `|` in it stays escaped, as a vault reads it.
pub(in crate::app) fn title_links_restored(markdown: &str) -> String {
    let mut out = String::with_capacity(markdown.len());
    let mut fence: Option<String> = None;
    for line in markdown.split_inclusive('\n') {
        // What is code is as it was written: a block of code whole, a span of it in a line.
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
        // A `|` of a link in a row of a table stays `\|`, as the table has it.
        let bar = if opened.starts_with('|') { "\\|" } else { "|" };
        let mut rest = line;
        while let Some(tick) = code_span_at(rest) {
            restore_text(&rest[..tick], bar, &mut out);
            let run = rest[tick..].chars().take_while(|c| *c == '`').count();
            let after = &rest[tick + run..];
            let ticks = &rest[tick..tick + run];
            let end = after
                .find(ticks)
                .map_or(tick + run, |close| tick + run + close + run);
            out.push_str(&rest[tick..end]);
            rest = &rest[end..];
        }
        restore_text(rest, bar, &mut out);
    }
    out
}

/// Where the first span of code of `text` opens: a backtick no backslash escapes.
fn code_span_at(text: &str) -> Option<usize> {
    text.match_indices('`')
        .map(|(at, _)| at)
        .find(|at| !text[..*at].ends_with('\\'))
}

/// The links by title of a text outside code restored, their `|` written as `bar`.
fn restore_text(text: &str, bar: &str, out: &mut String) {
    let mut rest = text;
    while let Some(open) = rest.find("\\[\\[") {
        let inside = &rest[open + 4..];
        let Some(close) = closing_of(inside) else {
            out.push_str(&rest[..open + 2]);
            rest = &rest[open + 2..];
            continue;
        };
        out.push_str(&rest[..open]);
        out.push_str("[[");
        out.push_str(&unescaped(&inside[..close], bar));
        out.push_str("]]");
        rest = &inside[close + 4..];
    }
    out.push_str(rest);
}

/// Where an escaped link by title's `\]\]` is in `inside`: before any bracket of its own.
fn closing_of(inside: &str) -> Option<usize> {
    let mut letters = inside.char_indices();
    while let Some((at, letter)) = letters.next() {
        match letter {
            '\\' if inside[at..].starts_with("\\]\\]") => return Some(at).filter(|at| *at > 0),
            '\\' => {
                // An escaped letter is one with its backslash.
                if let Some((_, escaped)) = letters.next()
                    && matches!(escaped, '[' | ']')
                {
                    return None;
                }
            }
            '[' | ']' | '\n' => return None,
            _ => {}
        }
    }
    None
}

/// The text of a link by title as it was, from its escaped Markdown, its `|` written as
/// `bar`.
fn unescaped(escaped: &str, bar: &str) -> String {
    let mut out = String::with_capacity(escaped.len());
    let mut letters = escaped.chars().peekable();
    while let Some(letter) = letters.next() {
        if letter == '\\'
            && let Some(&next) = letters.peek()
            && next.is_ascii_punctuation()
        {
            if next == '|' {
                out.push_str(bar);
            } else {
                out.push(next);
            }
            letters.next();
            continue;
        }
        out.push(letter);
    }
    out
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_link_by_title_is_one_again() {
        assert_eq!(
            title_links_restored("See \\[\\[Plan\\_B\\|the plan\\]\\] and \\[x\\].\n"),
            "See [[Plan_B|the plan]] and \\[x\\].\n"
        );
        assert_eq!(
            title_links_restored("| \\[\\[A\\|b\\]\\] |\n"),
            "| [[A\\|b]] |\n"
        );
        assert_eq!(
            title_links_restored("\\[\\[\\]\\] \\[\\[a\\[b\\]\\]\n"),
            "\\[\\[\\]\\] \\[\\[a\\[b\\]\\]\n"
        );
        assert_eq!(
            title_links_restored("\\[\\[\\]\\] and \\[\\[Roadmap\\]\\]\n"),
            "\\[\\[\\]\\] and [[Roadmap]]\n"
        );
        assert_eq!(
            title_links_restored("\\[\\[\\[Roadmap\\]\\]\n"),
            "\\[[[Roadmap]]\n"
        );
        // What is code stays as it was written.
        let code = "`\\[\\[x\\]\\]` \\` \\[\\[y\\]\\]\n```\n\\[\\[z\\]\\]\n```\n\\[\\[w\\]\\]\n";
        assert_eq!(
            title_links_restored(code),
            "`\\[\\[x\\]\\]` \\` [[y]]\n```\n\\[\\[z\\]\\]\n```\n[[w]]\n"
        );
    }

    #[test]
    fn the_front_matter_holds_names_tags_and_typed_properties() {
        let mut block = Block {
            title: "Plan".into(),
            ..Block::default()
        };
        block.fields.insert(
            "frontmatter".to_owned(),
            json!({
                "aliases": ["Roadmap"],
                "tags": ["work/q3"],
                "properties": [
                    {"key": "due", "type": "date", "value": "2026-12-08"},
                    {"key": "done", "type": "checkbox", "value": false},
                    {"key": "score", "type": "number", "value": 2.5},
                    {"key": "my key!", "type": "text", "value": "a \"b\""},
                    {"key": "site", "type": "url", "value": "https://example.test/a"},
                    {"key": "end", "type": "url", "value": "https://example.test/a:"},
                ],
            }),
        );
        let written = vault_front_matter(&block, "Plan");
        assert!(
            written.contains("aliases:\n  - \"Roadmap\"\ntags:\n  - \"work/q3\"\n"),
            "{written}"
        );
        assert!(
            written.contains("due: 2026-12-08\ndone: false\nscore: 2.5\n"),
            "{written}"
        );
        assert!(
            written.contains("\"my key!\": \"a \\\"b\\\"\"\n"),
            "{written}"
        );
        // An address plain, which a vault reads back as one; one that ends in `:` quoted.
        assert!(
            written.contains("site: https://example.test/a\nend: \"https://example.test/a:\"\n"),
            "{written}"
        );
        assert!(written.starts_with("---\ntitle: \"Plan\"\n") && written.ends_with("---\n"));
    }
}
