//! The pieces the HTML of a note is written with: the blocks and lines of Markdown, and
//! the text, links and styles of HTML as Markdown holds them.

use super::super::bundle::has_url_scheme;
use super::super::markdown::is_allowed_href;
use super::markdown_text::{Destination, code_block, destination, escape_into};
use crate::app::reader::dom::{Kind, Page};

/// A block of Markdown, and whether it is a list (joined to a list beside it tightly).
#[derive(Debug)]
pub(super) struct Chunk {
    pub(super) text: String,
    pub(super) list: bool,
}

/// The text of a paragraph being written, and the checkbox it began with.
#[derive(Debug, Default)]
pub(super) struct Line {
    pub(super) text: String,
    pub(super) todo: Option<bool>,
}

/// Ends the paragraph of `line`, if it has text, as a block of `chunks`.
pub(super) fn flush(line: &mut Line, chunks: &mut Vec<Chunk>) {
    let line = std::mem::take(line);
    let text = trim_lines(&line.text);
    match line.todo {
        Some(done) => {
            let mark = if done { "- [x] " } else { "- [ ] " };
            chunks.push(Chunk {
                text: indent_after_first(mark, &text),
                list: true,
            });
        }
        None if !text.is_empty() => chunks.push(Chunk { text, list: false }),
        None => {}
    }
}

/// The rows of the table `table` of `page`, in the order of the document: not those of
/// a table inside one of its cells, which are that table's own.
pub(super) fn rows_of(page: &Page, table: usize) -> Vec<usize> {
    let mut found = Vec::new();
    let mut stack = vec![table];
    while let Some(at) = stack.pop() {
        let tag = page.tag(at);
        if at != table && tag == "tr" {
            found.push(at);
        }
        if at == table || tag != "table" {
            stack.extend(page.item(at).children.iter().rev());
        }
    }
    found
}

/// The rows of a table as Markdown's: a line for each, the first its head, every row as
/// wide as the widest.
pub(super) fn pipe_table(table: Vec<Vec<String>>) -> String {
    let columns = table.iter().map(Vec::len).max().unwrap_or(0);
    if columns == 0 {
        return String::new();
    }
    let mut lines = Vec::with_capacity(table.len() + 1);
    for (index, mut cells) in table.into_iter().enumerate() {
        cells.resize(columns, String::new());
        let cells: Vec<String> = cells.iter().map(|cell| piped(cell)).collect();
        lines.push(format!("| {} |", cells.join(" | ")));
        if index == 0 {
            lines.push(format!("|{}", " --- |".repeat(columns)));
        }
    }
    lines.join("\n")
}

/// `cell` with each `|` not written `\|` yet written so: a table is split into its cells
/// at each bare `|` before anything else in it is read, in code and addresses too.
fn piped(cell: &str) -> String {
    let mut out = String::with_capacity(cell.len());
    let mut backslashes = 0_usize;
    for c in cell.chars() {
        if c == '|' && backslashes.is_multiple_of(2) {
            out.push('\\');
        }
        backslashes = if c == '\\' { backslashes + 1 } else { 0 };
        out.push(c);
    }
    out
}

/// The text of `node` of `page` as it stands, a line for each block and `<br>` in it.
pub(super) fn preformatted(page: &Page, node: usize) -> String {
    let mut text = String::new();
    let mut stack = vec![(node, false)];
    while let Some((at, closing)) = stack.pop() {
        if closing {
            if !text.is_empty() && !text.ends_with('\n') {
                text.push('\n');
            }
            continue;
        }
        match &page.item(at).kind {
            Kind::Text(part) => text.push_str(part),
            Kind::Document => {}
            Kind::Element { tag, .. } => {
                if tag == "br" {
                    text.push('\n');
                    continue;
                }
                if at != node && (tag == "div" || tag == "p") {
                    if !text.is_empty() && !text.ends_with('\n') {
                        text.push('\n');
                    }
                    stack.push((at, true));
                }
                stack.extend(page.item(at).children.iter().rev().map(|&c| (c, false)));
            }
        }
    }
    text.trim_end_matches('\n').replace('\u{a0}', " ")
}

/// The destination of a link or an image of a note, as Markdown may hold it: an address
/// a body may link to, or a path of the export (an Apple Notes attachment).
pub(super) fn link_destination(raw: &str) -> Option<String> {
    if raw.is_empty() || raw.starts_with('#') {
        return None;
    }
    let has_scheme = has_url_scheme(raw);
    if has_scheme && !is_allowed_href(raw) {
        return None;
    }
    // An address of HTML is already percent-encoded: only what Markdown cannot hold is.
    Some(destination(raw, Destination::Address))
}

/// Whether a `style` attribute holds `rule` (written without spaces, as `name:value`).
pub(super) fn has_style(style: &str, rule: &str) -> bool {
    let compact: String = style
        .chars()
        .filter(|c| !c.is_whitespace())
        .flat_map(char::to_lowercase)
        .collect();
    compact.contains(rule)
        || (rule.starts_with("font-weight:bold") && compact.contains("font-weight:700"))
}

pub(super) fn push_code(chunks: &mut Vec<Chunk>, text: &str) {
    if !text.trim().is_empty() {
        chunks.push(Chunk {
            text: code_block(text),
            list: false,
        });
    }
}

/// Pushes the text of the page onto `out`, its runs of spaces one space, escaped.
pub(super) fn push_text(out: &mut String, text: &str) {
    for c in text.chars() {
        if c.is_ascii_whitespace() {
            if !out.is_empty() && !out.ends_with([' ', '\n']) {
                out.push(' ');
            }
        } else {
            escape_into(out, c.encode_utf8(&mut [0; 4]));
        }
    }
}

/// Pushes `markdown` onto `out`, a space before it where text ends without one.
pub(super) fn push_spaced(out: &mut String, markdown: &str) {
    if markdown.is_empty() {
        return;
    }
    if !out.is_empty() && !out.ends_with([' ', '\n']) {
        out.push(' ');
    }
    out.push_str(markdown);
}

/// The lines of `text`, each without spaces around it, and without the hard break
/// (`\`) a paragraph would end with.
pub(super) fn trim_lines(text: &str) -> String {
    let lines: Vec<&str> = text.lines().map(str::trim).collect();
    let joined = lines.join("\n");
    without_end_breaks(joined.trim_matches('\n')).to_owned()
}

/// `text` without the line breaks it ends with: a `\` at the end of a line is one, but a
/// backslash written out is two (`\\`) and stays.
pub(super) fn without_end_breaks(text: &str) -> &str {
    let mut text = text.trim_end();
    while (text.len() - text.trim_end_matches('\\').len()) % 2 == 1 {
        text = text[..text.len() - 1].trim_end();
    }
    text
}

/// `text` on one line: its line breaks and runs of spaces one space.
pub(super) fn one_line(text: &str) -> String {
    text.replace("\\\n", " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// `mark` before the first line of `text`, and each line after indented to where the
/// item's text stands ([`item_pad`]).
pub(super) fn indent_after_first(mark: &str, text: &str) -> String {
    let pad = " ".repeat(item_pad(mark));
    let mut out = String::with_capacity(text.len() + mark.len());
    out.push_str(mark);
    for (index, line) in text.lines().enumerate() {
        if index > 0 {
            out.push('\n');
            if !line.is_empty() {
                out.push_str(&pad);
            }
        }
        out.push_str(line);
    }
    out.trim_end().to_owned()
}

/// How many columns past an item's `mark` what it holds after its first line stands: the
/// width of the mark, but that of the bullet alone for a task (`- [ ] `), whose box is
/// part of its text. A list indented past that would be read as text of the item.
pub(super) fn item_pad(mark: &str) -> usize {
    let bullet = ["[ ] ", "[x] "]
        .iter()
        .find_map(|task| mark.strip_suffix(task))
        .unwrap_or(mark);
    bullet.chars().count()
}

/// The blocks joined: lists beside lists on the next line, everything else apart.
pub(super) fn join(chunks: &[Chunk]) -> String {
    let mut out = String::new();
    for (index, chunk) in chunks.iter().enumerate() {
        if index > 0 {
            let tight = chunk.list && chunks[index - 1].list;
            out.push_str(if tight { "\n" } else { "\n\n" });
        }
        out.push_str(&chunk.text);
    }
    out
}

/// The blocks of a list item: a list right below the text before it, the rest apart.
pub(super) fn join_item(chunks: &[Chunk]) -> String {
    let mut out = String::new();
    for (index, chunk) in chunks.iter().enumerate() {
        if index > 0 {
            out.push_str(if chunk.list { "\n" } else { "\n\n" });
        }
        out.push_str(&chunk.text);
    }
    out
}

/// The text of the first heading of the page, if it has one with text.
pub(super) fn first_heading(page: &Page) -> Option<String> {
    ["h1", "h2", "h3"].iter().find_map(|tag| {
        page.elements(tag)
            .first()
            .map(|&index| one_line(&page.text(index)))
            .filter(|text| !text.is_empty())
    })
}
