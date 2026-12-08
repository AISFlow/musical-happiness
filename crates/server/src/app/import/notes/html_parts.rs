//! The pieces the HTML of a note is written with: the blocks and lines of Markdown, and
//! the text, links and styles of HTML as Markdown holds them.

use super::super::bundle::has_url_scheme;
use super::super::markdown::is_allowed_href;
use super::markdown_text::{Destination, code_block, destination, escape_into};
use crate::app::reader::dom::Page;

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

/// The elements named `tag` under `index` of `page`, in the order of the document.
pub(super) fn elements_under(page: &Page, index: usize, tag: &str) -> Vec<usize> {
    let mut found = Vec::new();
    let mut stack = vec![index];
    while let Some(at) = stack.pop() {
        if at != index && page.tag(at) == tag {
            found.push(at);
        }
        stack.extend(page.item(at).children.iter().rev());
    }
    found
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
    let mut trimmed = joined.trim_matches('\n').to_owned();
    while let Some(rest) = trimmed.strip_suffix('\\') {
        trimmed = rest.trim_end().to_owned();
    }
    trimmed
}

/// `text` on one line: its line breaks and runs of spaces one space.
pub(super) fn one_line(text: &str) -> String {
    text.replace("\\\n", " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// `mark` before the first line of `text` and as many spaces before each line after.
pub(super) fn indent_after_first(mark: &str, text: &str) -> String {
    let pad = " ".repeat(mark.chars().count());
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
