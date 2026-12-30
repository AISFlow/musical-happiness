//! Converts structured `.hwp`, `.hwpx`, and `.docx` documents into validated
//! `ProseMirror` [`Body`] values and imports them as editable wiki pages.

use fvoci_model::{
    BLOCK_TITLE_MAX_CHARS, Body, NewPage, Page, TABLE_MAX_COLUMNS, TABLE_MAX_ROWS, TableGrid,
};
use serde_json::{Map, Value, json};
use unicode_normalization::UnicodeNormalization as _;

use crate::app::blocks::ChangeAction;
use crate::app::{App, CREATE_PAGE_DENIED, Reached};
use crate::error::{AppError, Reason};
use crate::file_text::{
    DocBlock, DocTableData, ExtractDocumentError, ExtractedDocument, extract_document,
};
use crate::permissions::ContainerPermission;

/// Converts an [`ExtractedDocument`] into a validated `ProseMirror` [`Body`], or `None`
/// if the document contains no non-empty blocks.
///
/// Tables exceeding [`TABLE_MAX_ROWS`] (200) or [`TABLE_MAX_COLUMNS`] (20) are degraded
/// cleanly into `" | "`-delimited paragraphs so valid large tables still import without
/// violating the editor schema.
///
/// # Errors
///
/// Returns `422` (`document_unreadable`) if the resulting document exceeds `BODY_MAX_BYTES`
/// or `BODY_MAX_NODES` or fails allowlist validation.
pub(crate) fn document_to_body(doc: &ExtractedDocument) -> Result<Option<Body>, AppError> {
    let mut nodes: Vec<Value> = Vec::with_capacity(doc.blocks.len());
    for block in &doc.blocks {
        match block {
            DocBlock::Heading { level, text } => {
                if let Some(node) = heading_node(*level, text) {
                    nodes.push(node);
                }
            }
            DocBlock::Paragraph(text) => {
                if let Some(node) = paragraph_node(text) {
                    nodes.push(node);
                }
            }
            DocBlock::Table(table) => {
                if let Some(node) = build_normalized_table(table) {
                    nodes.push(node);
                } else {
                    nodes.extend(table_fallback_paragraphs(table));
                }
            }
        }
    }
    if nodes.is_empty() {
        return Ok(None);
    }
    let mut root = Map::with_capacity(2);
    root.insert("type".to_owned(), Value::String("doc".to_owned()));
    root.insert("content".to_owned(), Value::Array(nodes));
    Body::parse(Value::Object(root)).map_err(|error| {
        AppError::unprocessable_entity(error).with_reason(Reason::DocumentUnreadable)
    })
}

/// Derives the imported page title from an optional explicit title or the uploaded
/// filename stem (stripping `.hwp`, `.hwpx`, or `.docx`).
#[must_use]
pub(crate) fn derive_import_title(explicit_title: Option<&str>, filename: &str) -> String {
    if let Some(explicit) = explicit_title {
        let trimmed = explicit.trim();
        if !trimmed.is_empty() {
            return trimmed.nfc().collect();
        }
    }
    let normalized_filename: String = filename.nfc().collect();
    let base = normalized_filename.rsplit(['/', '\\']).next().unwrap_or("");
    let stem = strip_document_extension(base);
    let cleaned: String = stem
        .chars()
        .filter(|ch| *ch != '\0' && !ch.is_control())
        .collect();
    cleaned.trim().nfc().take(BLOCK_TITLE_MAX_CHARS).collect()
}

fn strip_document_extension(name: &str) -> &str {
    for suffix in [".docx", ".hwpx", ".hwp"] {
        if name.len() > suffix.len() {
            let split = name.len() - suffix.len();
            if name.is_char_boundary(split) && name[split..].eq_ignore_ascii_case(suffix) {
                return &name[..split];
            }
        }
    }
    name
}

/// Maps a low-level [`ExtractDocumentError`] into a `422` Problem Details [`AppError`].
#[must_use]
pub(crate) fn map_extract_error(error: ExtractDocumentError) -> AppError {
    let reason = match error {
        ExtractDocumentError::Encrypted => Reason::DocumentEncrypted,
        ExtractDocumentError::UnsupportedFormat => Reason::DocumentUnsupported,
        ExtractDocumentError::Corrupt | ExtractDocumentError::LimitsExceeded => {
            Reason::DocumentUnreadable
        }
    };
    AppError::unprocessable_entity(error).with_reason(reason)
}

impl App {
    /// Parses a `.hwp`, `.hwpx`, or `.docx` payload on a blocking thread, converts its
    /// headings, paragraphs, and tables into a validated `ProseMirror` body, and creates
    /// a new wiki page atomically under `parent_id` (or at the top of the wiki).
    ///
    /// # Errors
    ///
    /// Returns:
    /// - `403` (`CREATE_PAGE_DENIED`) if the caller may not edit the wiki,
    /// - `400` if `title` or `parent_id` is invalid or the wiki tree limits are exceeded,
    /// - `422` (`document_encrypted`, `document_unsupported`, `document_unreadable`) if the
    ///   uploaded file cannot be safely parsed and converted,
    /// - `500` on unexpected worker or store failures.
    pub async fn import_document_page(
        &self,
        on: &Reached,
        bytes: Vec<u8>,
        filename: &str,
        title: Option<String>,
        parent_id: String,
    ) -> Result<Page, AppError> {
        let wiki = on.require(ContainerPermission::ManageCards, CREATE_PAGE_DENIED)?;
        let new_page = NewPage {
            title: derive_import_title(title.as_deref(), filename),
            icon: String::new(),
            parent_id,
            after: None,
        };
        new_page.check_request()?;

        let body = tokio::task::spawn_blocking(move || {
            let extracted = extract_document(&bytes).map_err(map_extract_error)?;
            document_to_body(&extracted)
        })
        .await
        .map_err(|error| {
            AppError::internal(format_args!("document import worker failed: {error}"))
        })??;

        let (wiki_id, user_id) = (on.container_id(), on.user_id());
        let limits = self.limits().pages;
        let page = self
            .write_tree(wiki, ChangeAction::Add, async move || {
                self.store()
                    .create_page_with_body(wiki_id, &new_page, body, limits, user_id)
                    .await
            })
            .await?;
        Ok(Page::from(page))
    }
}

fn inline_nodes(text: &str) -> Vec<Value> {
    let mut nodes = Vec::new();
    for (idx, line) in text.split('\n').enumerate() {
        if idx > 0 {
            nodes.push(json!({"type": "hardBreak"}));
        }
        if !line.is_empty() {
            nodes.push(json!({"type": "text", "text": line}));
        }
    }
    nodes
}

fn heading_node(level: u8, text: &str) -> Option<Value> {
    let content = inline_nodes(text);
    if content.is_empty() {
        return None;
    }
    Some(json!({
        "type": "heading",
        "attrs": {"level": level.clamp(1, 3)},
        "content": content,
    }))
}

fn paragraph_node(text: &str) -> Option<Value> {
    let content = inline_nodes(text);
    if content.is_empty() {
        return None;
    }
    Some(json!({
        "type": "paragraph",
        "content": content,
    }))
}

#[derive(Debug)]
struct PlacedCell<'a> {
    header: bool,
    colspan: u16,
    rowspan: u16,
    paragraphs: &'a [String],
}

/// Normalizes an extracted table into a `ProseMirror` `table` node guaranteed to satisfy
/// [`TableGrid::is_filled`], or returns `None` when the table exceeds editor limits or
/// contains no cells.
fn build_normalized_table(table: &DocTableData) -> Option<Value> {
    let row_count = table.rows.len();
    if row_count == 0 || row_count > usize::from(TABLE_MAX_ROWS) {
        return None;
    }
    let max_cols = usize::from(TABLE_MAX_COLUMNS);
    let mut covered: Vec<Vec<bool>> = vec![Vec::new(); row_count];
    let mut placed_rows: Vec<Vec<PlacedCell<'_>>> = Vec::with_capacity(row_count);

    for (row_idx, row) in table.rows.iter().enumerate() {
        let mut col = 0_usize;
        let mut placed = Vec::with_capacity(row.cells.len());
        for cell in &row.cells {
            while is_covered(&covered, row_idx, col) {
                col += 1;
            }
            let wanted_cols = usize::from(cell.colspan.max(1));
            if col >= max_cols || wanted_cols > max_cols - col {
                return None;
            }
            let colspan = (col..col + wanted_cols)
                .take_while(|&c| !is_covered(&covered, row_idx, c))
                .count();
            if colspan == 0 {
                return None;
            }
            let rowspan = usize::from(cell.rowspan.max(1)).min(row_count - row_idx);
            for target_row in row_idx..row_idx + rowspan {
                mark_covered(&mut covered, target_row, col..col + colspan);
            }
            placed.push(PlacedCell {
                header: cell.header,
                colspan: u16::try_from(colspan).ok()?,
                rowspan: u16::try_from(rowspan).ok()?,
                paragraphs: &cell.paragraphs,
            });
            col += colspan;
        }
        placed_rows.push(placed);
    }

    let width = covered.iter().map(Vec::len).max().unwrap_or(0);
    if width == 0 || width > max_cols {
        return None;
    }

    let mut row_values = Vec::with_capacity(row_count);
    for (row_idx, cells) in placed_rows.into_iter().enumerate() {
        let mut cell_values: Vec<Value> = cells.iter().map(cell_to_json).collect();
        let covered_count = covered[row_idx].iter().filter(|&&used| used).count();
        for _ in 0..width.saturating_sub(covered_count) {
            cell_values.push(empty_cell_json());
        }
        let row_json = if cell_values.is_empty() {
            json!({"type": "tableRow"})
        } else {
            json!({"type": "tableRow", "content": cell_values})
        };
        row_values.push(row_json);
    }

    let table_value = json!({"type": "table", "content": row_values});
    TableGrid::of(&table_value)
        .ok()
        .filter(TableGrid::is_filled)
        .map(|_| table_value)
}

fn is_covered(covered: &[Vec<bool>], row: usize, col: usize) -> bool {
    covered
        .get(row)
        .and_then(|line| line.get(col))
        .copied()
        .unwrap_or(false)
}

fn mark_covered(covered: &mut [Vec<bool>], row: usize, cols: std::ops::Range<usize>) {
    if let Some(line) = covered.get_mut(row) {
        if line.len() < cols.end {
            line.resize(cols.end, false);
        }
        line[cols].fill(true);
    }
}

fn cell_to_json(cell: &PlacedCell<'_>) -> Value {
    let mut blocks: Vec<Value> = cell
        .paragraphs
        .iter()
        .filter_map(|text| paragraph_node(text))
        .collect();
    if blocks.is_empty() {
        blocks.push(json!({"type": "paragraph"}));
    }
    let kind = if cell.header {
        "tableHeader"
    } else {
        "tableCell"
    };
    let mut obj = Map::with_capacity(3);
    obj.insert("type".to_owned(), Value::String(kind.to_owned()));
    if cell.colspan > 1 || cell.rowspan > 1 {
        let mut attrs = Map::new();
        if cell.colspan > 1 {
            attrs.insert("colspan".to_owned(), Value::from(cell.colspan));
        }
        if cell.rowspan > 1 {
            attrs.insert("rowspan".to_owned(), Value::from(cell.rowspan));
        }
        obj.insert("attrs".to_owned(), Value::Object(attrs));
    }
    obj.insert("content".to_owned(), Value::Array(blocks));
    Value::Object(obj)
}

fn empty_cell_json() -> Value {
    json!({
        "type": "tableCell",
        "content": [{"type": "paragraph"}],
    })
}

fn table_fallback_paragraphs(table: &DocTableData) -> Vec<Value> {
    let mut out = Vec::new();
    for row in &table.rows {
        let cells: Vec<String> = row
            .cells
            .iter()
            .map(|cell| cell.paragraphs.join(" ").trim().to_owned())
            .collect();
        if cells.iter().all(String::is_empty) {
            continue;
        }
        let line = cells.join(" | ");
        if let Some(node) = paragraph_node(&line) {
            out.push(node);
        }
    }
    out
}

#[cfg(test)]
mod tests;
