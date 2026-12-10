//! Blocks as Markdown files in the member's own download: the wikis' pages, the diary's
//! entries, the journals' entries, the courses' units and the trips' notes. A file is a
//! front matter (the block's title, its times and what else it carries), a heading and
//! the body as the member reads it.

use std::sync::Arc;

use fvoci_model::{
    Block, BlockType, Container, ENTRY_DATE_FIELD, ENTRY_MOOD_FIELD, ENTRY_PLACE_FIELD,
    ENTRY_WEATHER_FIELD,
};
use serde_json::Value;
use unicode_normalization::UnicodeNormalization as _;

use super::pages::BlockPages;
use super::support::UniqueNames;
use crate::app::App;
use crate::app::body_markdown::{ExportPlaces, Exported, MarkdownReader};
use crate::app::export::{ArchiveWriter, utc};
use crate::error::AppError;

/// What a front matter says past a block's title and times, a line each in this order:
/// a key and its value as YAML reads it (a JSON string, number or list, or a moment as
/// [`utc`] writes it).
pub(super) type FrontMatter = Vec<(&'static str, String)>;

/// A block's Markdown file before it is written: what it is called in its folder before
/// the name is made portable and unique, and its front matter past the title and times.
#[derive(Debug)]
pub(super) struct MarkdownFile {
    pub(super) stem: String,
    pub(super) front: FrontMatter,
}

/// `text` in NFC as a JSON string: how a front matter quotes what a person wrote.
pub(super) fn quoted(text: &str) -> String {
    Value::from(text.nfc().collect::<String>()).to_string()
}

/// The front matter of the fields `fields` names of `block` that hold a string (quoted)
/// or a number, under their keys; a field the block does not have is left out.
pub(super) fn field_lines(block: &Block, fields: &[(&'static str, &str)]) -> FrontMatter {
    fields
        .iter()
        .filter_map(|(key, field)| match block.fields.get(*field)? {
            Value::String(text) => Some((*key, quoted(text))),
            Value::Number(number) => Some((*key, number.to_string())),
            _ => None,
        })
        .collect()
}

fn push_line(text: &mut String, key: &str, value: &str) {
    text.push_str(key);
    text.push_str(": ");
    text.push_str(value);
    text.push('\n');
}

impl App {
    /// Writes each live block of `kind` of `container` that `file_of` names a file for
    /// into the folder `prefix`, a page at a time, and returns how many it wrote. What
    /// its writers typed is stored first.
    pub(super) async fn export_markdown_blocks(
        &self,
        writer: &mut ArchiveWriter,
        reader: MarkdownReader<'_>,
        container: &Container,
        prefix: &str,
        kind: BlockType,
        file_of: impl Fn(&Block) -> Option<MarkdownFile>,
    ) -> Result<u64, AppError> {
        self.write_container_bodies(&container.id).await?;
        let places = Arc::new(ExportPlaces::default());
        let mut names = UniqueNames::default();
        let mut count = 0_u64;
        let mut pages = BlockPages::new(&container.id, kind);
        while let Some(page) = pages.next(self).await? {
            for block in &page {
                let Some(file) = file_of(block) else {
                    continue;
                };
                let name = names.claim(&file.stem, "untitled");
                let text = self
                    .render_block_markdown(reader, &container.id, block, &places, &file.front)
                    .await?;
                writer.start_entry(&format!("{prefix}/{name}.md")).await?;
                writer.write(text.as_bytes()).await?;
                count += 1;
            }
        }
        Ok(count)
    }

    /// `block` of the container `container_id` as one Markdown file: its front matter
    /// (title, times, a diary entry's day, mood, weather and place, then `front`), its
    /// title as a heading, and its body as `reader` reads it.
    pub(super) async fn render_block_markdown(
        &self,
        reader: MarkdownReader<'_>,
        container_id: &str,
        block: &Block,
        places: &Arc<ExportPlaces>,
        front: &[(&'static str, String)],
    ) -> Result<String, AppError> {
        let mut text = String::from("---\n");
        let title_nfc: String = block.title.nfc().collect();
        push_line(
            &mut text,
            "title",
            &Value::from(title_nfc.as_str()).to_string(),
        );
        push_line(&mut text, "created", &utc(block.created_at));
        push_line(&mut text, "updated", &utc(block.updated_at));
        for (key, field) in [
            ("date", ENTRY_DATE_FIELD),
            ("mood", ENTRY_MOOD_FIELD),
            ("weather", ENTRY_WEATHER_FIELD),
            ("place", ENTRY_PLACE_FIELD),
        ] {
            if let Some(val) = block.fields.get(field).and_then(|v| v.as_str())
                && !val.is_empty()
            {
                push_line(&mut text, key, &quoted(val));
            }
        }
        for (key, value) in front {
            push_line(&mut text, key, value);
        }
        text.push_str("---\n\n");
        let heading = title_nfc.replace(['\n', '\r', '\u{2028}', '\u{2029}'], " ");
        if !heading.trim().is_empty() {
            text.push_str("# ");
            text.push_str(heading.trim());
            text.push_str("\n\n");
        }
        let body = self
            .body_in_exported_markdown(
                reader,
                container_id,
                block.body.as_ref(),
                Exported {
                    from: Vec::new(),
                    places: Arc::clone(places),
                },
            )
            .await?;
        text.push_str(&body);
        if !text.ends_with('\n') {
            text.push('\n');
        }
        Ok(text)
    }
}
