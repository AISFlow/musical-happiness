//! A body written in Markdown as [`super::markdown_nodes`] reads it back: toggles as
//! `<details>`/`<summary>`, callouts as GitHub alerts (`> [!NOTE]`), multi-column rows as
//! `:::columns` / `:::column` / `:::`, and bookmark cards as `[title](<url>)`.

use fvoci_model::{ComplexBlock, ComplexBlockReason};
use serde_json::Value;

use super::{USER_SCHEME, VIEW_SCHEME, longest_run};

mod format;
mod names;
mod vault_links;

use format::{
    Line, MARKUP, Mark, What, as_references, attr, attr_text, block_formula_is_written, children,
    code_block, code_span, destination, escape, escaped, inline_formula_is_written, kind,
    pieces_of, prefixed,
};
pub(crate) use names::{
    ExportMode, ExportPlaces, Exported, ExportedRef, Names, NamesRef, relative,
};

/// A body in Markdown.
#[derive(Debug)]
pub(crate) struct Written {
    pub(crate) markdown: String,
    /// The blocks the Markdown does not hold as they are, in the order of the body.
    pub(crate) complex: Vec<ComplexBlock>,
}

/// Writes the document `body` in Markdown.
pub(crate) fn body_to_markdown(body: &Value, names: &Names) -> Written {
    body_to_markdown_ref(body, names.as_ref())
}

/// Writes the document `body` in Markdown using borrowed lookup maps (zero per-note cloning).
pub(crate) fn body_to_markdown_ref(body: &Value, names: NamesRef<'_>) -> Written {
    let mut writer = Writer {
        names,
        complex: Vec::new(),
    };
    let markdown = writer.blocks(children(body), "");
    Written {
        markdown,
        complex: writer.complex,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Within {
    Paragraph,
    Heading,
    Cell,
    Summary,
}

struct Writer<'n> {
    names: NamesRef<'n>,
    complex: Vec<ComplexBlock>,
}

impl Writer<'_> {
    fn complex(&mut self, path: &str, reason: ComplexBlockReason) {
        self.complex.push(ComplexBlock {
            path: path.to_owned(),
            reason,
        });
    }

    /// Blocks after one another, a blank line between. Two lists one after the other
    /// are told apart by their markers, which Markdown would read as one otherwise.
    fn blocks(&mut self, nodes: &[Value], path: &str) -> String {
        let mut out = String::new();
        let mut last_marker = None;
        for (index, node) in nodes.iter().enumerate() {
            let at = format!("{path}/content/{index}");
            let marker = match kind(node) {
                "bulletList" | "taskList" => Some(if last_marker == Some('-') { '*' } else { '-' }),
                "orderedList" => Some(if last_marker == Some('.') { ')' } else { '.' }),
                _ => None,
            };
            let written = self.block(node, &at, marker.unwrap_or('-'));
            if written.is_empty() {
                continue;
            }
            last_marker = marker;
            if !out.is_empty() {
                out.push_str("\n\n");
            }
            out.push_str(&written);
        }
        out
    }

    fn block(&mut self, node: &Value, path: &str, marker: char) -> String {
        match kind(node) {
            "paragraph" => self.inlines(children(node), path, Within::Paragraph),
            "heading" => self.heading(node, path),
            "blockquote" => {
                let inner = self.blocks(children(node), path);
                prefixed(&inner, "> ", "> ")
            }
            "bulletList" | "taskList" | "orderedList" => self.list(node, path, marker),
            "codeBlock" => code_block(node),
            "horizontalRule" => "---".to_owned(),
            "image" => {
                let id = attr_text(node, "fileId");
                format!(
                    "![{}]({})",
                    escape(attr_text(node, "alt"), Line::Inside, Within::Paragraph),
                    self.file_link(id)
                )
            }
            "file" => {
                let id = attr_text(node, "fileId");
                let name = self.names.file_label(id);
                format!(
                    "[{}]({})",
                    escape(name, Line::Inside, Within::Paragraph),
                    self.file_link(id)
                )
            }
            "blockMath" => {
                let latex = attr_text(node, "latex");
                if !block_formula_is_written(latex) {
                    self.complex(path, ComplexBlockReason::UnwrittenFormula);
                }
                format!("$${latex}$$")
            }
            "table" => self.table(node, path),
            "details" => self.details(node, path),
            "transclusion" => self.transclusion(node, path),
            "syncedBlock" | "actionButton" => {
                let is_synced = kind(node) == "syncedBlock";
                self.complex(
                    path,
                    if is_synced {
                        ComplexBlockReason::SyncedBlock
                    } else {
                        ComplexBlockReason::ActionButton
                    },
                );
                let val = attr_text(node, if is_synced { "id" } else { "label" });
                names::synced_or_button_markdown(self.names, kind(node), val, |s| {
                    escape(s, Line::Inside, Within::Paragraph)
                })
            }
            "boardView" => {
                self.complex(path, ComplexBlockReason::BoardView);
                let esc = |s: &str, w| {
                    escape(
                        s,
                        if w { Line::Whole } else { Line::Inside },
                        Within::Paragraph,
                    )
                };
                names::board_view_markdown(self.names, attr_text(node, "viewId"), VIEW_SCHEME, esc)
            }
            "callout" => {
                let inner = self.blocks(children(node), path);
                names::callout_markdown(attr_text(node, "tone"), &inner, |s| {
                    prefixed(s, "> ", "> ")
                })
            }
            "columnList" => self.columns(node, path),
            "bookmarkCard" => self.bookmark_card(node, path),
            _ => String::new(),
        }
    }

    fn heading(&mut self, node: &Value, path: &str) -> String {
        let level = attr(node, "level")
            .and_then(Value::as_u64)
            .unwrap_or(1)
            .clamp(1, 3);
        let hashes = "#".repeat(usize::try_from(level).unwrap_or(1));
        let inlines = children(node);
        let text = if inlines.iter().any(|inline| kind(inline) == "hardBreak") {
            self.complex(path, ComplexBlockReason::HeadingWithBreak);
            let one_line: Vec<Value> = inlines
                .iter()
                .map(|inline| match kind(inline) {
                    "hardBreak" => serde_json::json!({"type": "text", "text": " "}),
                    _ => inline.clone(),
                })
                .collect();
            self.inlines(&one_line, path, Within::Heading)
        } else {
            self.inlines(inlines, path, Within::Heading)
        };
        if text.is_empty() {
            hashes
        } else {
            format!("{hashes} {text}")
        }
    }

    fn columns(&mut self, node: &Value, path: &str) -> String {
        self.complex(path, ComplexBlockReason::ColumnLayout);
        let cols: Vec<String> = children(node)
            .iter()
            .enumerate()
            .map(|(idx, item)| self.blocks(children(item), &format!("{path}/content/{idx}")))
            .collect();
        format!(":::columns\n\n{}\n\n:::", cols.join("\n\n:::column\n\n"))
    }

    fn bookmark_card(&mut self, node: &Value, path: &str) -> String {
        self.complex(path, ComplexBlockReason::BookmarkCard);
        let title = escape(attr_text(node, "title"), Line::Inside, Within::Paragraph);
        format!("[{title}]({})", destination(attr_text(node, "url")))
    }

    /// A toggle: its summary in a block of HTML of its own, and what it hides between
    /// blank lines, so that Markdown reads it as Markdown.
    fn details(&mut self, node: &Value, path: &str) -> String {
        let parts = children(node);
        let part = |index: usize| parts.get(index).map_or(&[][..], children);
        let line = self.inlines(part(0), &format!("{path}/content/0"), Within::Summary);
        let inner = self.blocks(part(1), &format!("{path}/content/1"));
        if inner.is_empty() {
            format!("<details>\n<summary>{line}</summary>\n\n</details>")
        } else {
            format!("<details>\n<summary>{line}</summary>\n\n{inner}\n\n</details>")
        }
    }

    fn list(&mut self, node: &Value, path: &str, marker: char) -> String {
        let start = attr(node, "start").and_then(Value::as_u64).unwrap_or(1);
        let mut items = Vec::new();
        for (index, item) in children(node).iter().enumerate() {
            let at = format!("{path}/content/{index}");
            let inner = self.blocks(children(item), &at);
            let (first, rest) = match kind(node) {
                "orderedList" => {
                    let number = start.saturating_add(u64::try_from(index).unwrap_or(0));
                    let first = format!("{number}{marker} ");
                    let rest = " ".repeat(first.len());
                    (first, rest)
                }
                "taskList" => {
                    let checked = attr(item, "checked").and_then(Value::as_bool) == Some(true);
                    let check = if checked { 'x' } else { ' ' };
                    (format!("{marker} [{check}] "), "  ".to_owned())
                }
                _ => (format!("{marker} "), "  ".to_owned()),
            };
            items.push(prefixed(&inner, &first, &rest));
        }
        items.join("\n")
    }

    fn table(&mut self, node: &Value, path: &str) -> String {
        let rows = children(node);
        let width = rows.first().map_or(0, |row| children(row).len());
        let mut lines = Vec::with_capacity(rows.len() + 1);
        for (row_index, row) in rows.iter().enumerate() {
            let row_path = format!("{path}/content/{row_index}");
            let cells = children(row);
            let header = row_index == 0;
            if cells.len() != width
                || cells
                    .iter()
                    .any(|cell| (kind(cell) == "tableHeader") != header)
            {
                self.complex(&row_path, ComplexBlockReason::UnevenTable);
            }
            let written: Vec<String> = cells
                .iter()
                .enumerate()
                .map(|(index, cell)| self.cell(cell, &format!("{row_path}/content/{index}")))
                .collect();
            lines.push(format!("| {} |", written.join(" | ")));
            if header {
                lines.push(format!("|{}", " --- |".repeat(width.max(1))));
            }
        }
        lines.join("\n")
    }

    fn cell(&mut self, cell: &Value, path: &str) -> String {
        let spans = ["colspan", "rowspan"]
            .iter()
            .any(|name| attr(cell, name).and_then(Value::as_u64).unwrap_or(1) > 1);
        if spans {
            self.complex(path, ComplexBlockReason::MergedCell);
        }
        let blocks = children(cell);
        let one_line = match blocks {
            [] => true,
            [only] => {
                kind(only) == "paragraph"
                    && children(only)
                        .iter()
                        .all(|inline| kind(inline) != "hardBreak")
            }
            _ => false,
        };
        if !one_line {
            self.complex(path, ComplexBlockReason::CellWithBlocks);
        }
        let written: Vec<String> = blocks
            .iter()
            .enumerate()
            .filter(|(_, block)| kind(block) == "paragraph")
            .map(|(index, block)| {
                let inlines: Vec<Value> = children(block)
                    .iter()
                    .filter(|inline| kind(inline) != "hardBreak")
                    .cloned()
                    .collect();
                self.inlines(&inlines, &format!("{path}/content/{index}"), Within::Cell)
            })
            .collect();
        written.join(" ")
    }

    /// Inline nodes, their marks opened and closed as few times as they may be.
    fn inlines(&mut self, nodes: &[Value], path: &str, within: Within) -> String {
        let pieces = pieces_of(nodes);
        let mut out = String::new();
        let mut open: Vec<&Mark> = Vec::new();
        let mut line_empty = true;
        for (index, piece) in pieces.iter().enumerate() {
            let kept = open
                .iter()
                .zip(&piece.marks)
                .take_while(|(open, wanted)| **open == *wanted)
                .count();
            while open.len() > kept {
                if let Some(mark) = open.pop() {
                    out.push_str(&self.closing(mark, path, within));
                }
            }
            for mark in &piece.marks[kept..] {
                out.push_str(mark.opening());
                open.push(mark);
                line_empty = false;
            }
            let line_ends = pieces
                .get(index + 1)
                .is_none_or(|next| matches!(next.what, What::Break));
            let line = match (line_empty, line_ends) {
                (true, true) => Line::Whole,
                (true, false) => Line::Starts,
                (false, true) => Line::Ends,
                (false, false) => Line::Inside,
            };
            match &piece.what {
                What::Text(text) => out.push_str(&escape(text, line, within)),
                What::Code(code) => {
                    if within == Within::Summary && code.contains(MARKUP) {
                        self.complex(path, ComplexBlockReason::MarkupInSummary);
                    }
                    out.push_str(&code_span(code, within));
                }
                What::Node(node) => {
                    if within == Within::Summary && attr_text(node, "latex").contains(MARKUP) {
                        self.complex(path, ComplexBlockReason::MarkupInSummary);
                    }
                    let at = format!("{path}/content/{index}");
                    let written = self.inline_node(node, &at, within);
                    out.push_str(&written);
                }
                What::Break => {
                    out.push_str("\\\n");
                    line_empty = true;
                    continue;
                }
            }
            line_empty = false;
        }
        while let Some(mark) = open.pop() {
            out.push_str(&self.closing(mark, path, within));
        }
        out
    }

    /// Where a file is linked: where the export puts it, or in `attachments/`.
    fn file_link(&self, id: &str) -> String {
        self.names
            .export
            .as_ref()
            .and_then(|exported| exported.file(id))
            .unwrap_or_else(|| self.names.attachments.relative_link(id))
    }

    /// A reference: `[[id]]`, or in an export a link to what it names where the export
    /// holds it, and its title where the reader reads it elsewhere. In live vault mode,
    /// in-container Wiki pages render as `[[path|title]]` while non-Wiki and cross-container
    /// references stay `[[id]]` for lossless round-trips.
    fn reference(&self, id: &str, within: Within) -> String {
        let Some(exported) = &self.names.export else {
            return format!("[[{id}]]");
        };
        if exported.places.mode == ExportMode::LiveVault {
            return exported
                .places
                .blocks
                .get(id)
                .and_then(|(to, title)| exported.live_vault_link(to, title, within))
                .unwrap_or_else(|| format!("[[{id}]]"));
        }
        if let Some((to, title)) = exported.places.blocks.get(id) {
            return exported.block_link(to, title, within);
        }
        match exported.places.titles.get(id) {
            Some(title) => escape(title, Line::Inside, within),
            None => format!("[[{id}]]"),
        }
    }

    /// A transclusion as fvoci reads it back (`![[id]]` or `![[id#heading]]`); unrepresentable
    /// or edge-padded headings are left out and named. One-way archive exports write only
    /// the reference; live vaults preserve transclusion syntax losslessly.
    fn transclusion(&mut self, node: &Value, path: &str) -> String {
        let id = attr_text(node, "id");
        if self.names.is_archive_export() {
            return self.reference(id, Within::Paragraph);
        }
        if let Some(heading) = attr(node, "heading").and_then(Value::as_str) {
            if !heading.is_empty()
                && heading.trim() == heading
                && !heading.contains(['[', ']', '|', '\\', '\n', '\r'])
            {
                return format!("![[{id}#{heading}]]");
            }
            self.complex(path, ComplexBlockReason::TransclusionHeading);
        }
        format!("![[{id}]]")
    }

    /// The end of a mark; in a summary, a link whose target HTML would read as markup
    /// is named, and its target written without it.
    fn closing(&mut self, mark: &Mark, path: &str, within: Within) -> String {
        match mark {
            Mark::Link(href) if within == Within::Summary => {
                if href.contains(['<', '>', ' ']) {
                    self.complex(path, ComplexBlockReason::MarkupInSummary);
                }
                let target = escaped(href, |letter| match letter {
                    ' ' => Some("%20"),
                    '<' => Some("%3C"),
                    '>' => Some("%3E"),
                    _ => None,
                });
                format!("]({})", as_references(&destination(&target)))
            }
            _ => mark.closing(),
        }
    }

    fn inline_node(&mut self, node: &Value, path: &str, within: Within) -> String {
        match kind(node) {
            "mention" => {
                let id = attr_text(node, "userId");
                // Who is not seen is named by the identifier alone.
                let name = self.names.users.get(id).map_or("", String::as_str);
                let within = if within == Within::Summary {
                    Within::Summary
                } else {
                    Within::Paragraph
                };
                if self.names.is_archive_export() {
                    let shown = if name.is_empty() { id } else { name };
                    return format!("@{}", escape(shown, Line::Inside, within));
                }
                format!(
                    "@[{}]({USER_SCHEME}{id})",
                    escape(name, Line::Inside, within)
                )
            }
            "reference" => {
                let within = if within == Within::Summary {
                    Within::Summary
                } else {
                    Within::Paragraph
                };
                self.reference(attr_text(node, "id"), within)
            }
            "inlineMath" => {
                let latex = attr_text(node, "latex");
                if !inline_formula_is_written(latex) {
                    self.complex(path, ComplexBlockReason::UnwrittenFormula);
                }
                if within == Within::Summary {
                    return format!("${}$", as_references(latex));
                }
                format!("${latex}$")
            }
            _ => String::new(),
        }
    }
}
