//! The outlines of Logseq and Roam: a page of nested blocks (`- ` bullets), each with
//! its task marker (`TODO`, `DONE`, `{{[[TODO]]}}`), its properties (`id:: …`) and
//! references to other blocks (`((uid))`), written as the nested lists of a page, a
//! block at the top that is a heading written as one.

use std::collections::HashMap;
use std::fmt::Write as _;

use super::markdown_text::escaped;

/// The deepest blocks nest on a page: one deeper is written at this depth.
const MOST_DEPTH: usize = 12;
/// The most characters of a block shown where another block refers to it.
const REFERENCE_CHARS: usize = 80;
/// The most bytes a block's first line is written with beyond its text: the indent of
/// the deepest item, a task's mark, and the line breaks before it.
const BLOCK_MARK_BYTES: usize = 2 * MOST_DEPTH + "- [ ] ".len() + "\n\n".len();

/// Whose syntax an outline is written in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Dialect {
    Logseq,
    Roam,
}

/// One block of an outline.
#[derive(Debug, Default, Clone)]
pub(super) struct OutlineBlock {
    /// How deep it nests: 0 at the top of the page.
    pub(super) depth: usize,
    /// Its text, its lines as they were, without its properties.
    pub(super) text: String,
    /// The identifier other blocks refer to it by (`id::` of Logseq, `uid` of Roam).
    pub(super) uid: Option<String>,
    /// The level of the heading it is (Roam's `heading`), if it is one.
    pub(super) heading: Option<u8>,
}

/// A page of an outline: what stands before its first block, its page properties
/// (`title::`, `alias::`, `tags::`), and its blocks in order.
#[derive(Debug, Default)]
pub(super) struct Outline {
    pub(super) preamble: String,
    pub(super) properties: Vec<(String, String)>,
    pub(super) blocks: Vec<OutlineBlock>,
}

impl Outline {
    /// The value of the page property `key`, if the page has it.
    pub(super) fn property(&self, key: &str) -> Option<&str> {
        self.properties
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(key))
            .map(|(_, value)| value.as_str())
    }
}

/// The outline of a page written in Markdown (Logseq's pages, Roam's Markdown export).
pub(super) fn parse_outline(text: &str) -> Outline {
    let mut outline = Outline::default();
    let mut preamble: Vec<&str> = Vec::new();
    let mut widths: Vec<usize> = Vec::new();
    let mut last_width = 0;
    let mut fenced = false;
    for line in text.lines() {
        let line = line.trim_end_matches('\r');
        let rest = line.trim_start_matches([' ', '\t']);
        let width = columns(&line[..line.len() - rest.len()]);
        let bullet = !fenced
            && (rest == "-" || rest.starts_with("- ") || rest == "*" || rest.starts_with("* "));
        if bullet {
            while widths.last().is_some_and(|&open| open >= width) {
                widths.pop();
            }
            let depth = widths.len();
            widths.push(width);
            last_width = width;
            let content = rest[1..].trim_start();
            fenced ^= content.starts_with("```");
            outline.blocks.push(OutlineBlock {
                depth,
                text: content.to_owned(),
                ..OutlineBlock::default()
            });
        } else if let Some(block) = outline.blocks.last_mut() {
            let continued = strip_columns(line, last_width + 2);
            fenced ^= continued.trim_start().starts_with("```");
            block.text.push('\n');
            block.text.push_str(continued);
        } else {
            preamble.push(line);
        }
    }
    let (properties, rest) = split_properties(&preamble.join("\n"));
    outline.properties = properties;
    rest.trim().clone_into(&mut outline.preamble);
    // The page properties of a page without a preamble are those of its first block.
    let page_first = outline.properties.is_empty();
    let mut page = Vec::new();
    for (index, block) in outline.blocks.iter_mut().enumerate() {
        let (properties, rest) = split_properties(&block.text);
        block.text = rest;
        for (key, value) in properties {
            match key.as_str() {
                "id" => block.uid = Some(value),
                "heading" => block.heading = value.parse().ok().or(Some(2)),
                "title" | "alias" | "tags" if index == 0 && page_first => {
                    page.push((key, value));
                }
                _ => {}
            }
        }
    }
    outline.properties.extend(page);
    outline
}

/// The lines of `text` that are properties the import reads (`id`, `collapsed`,
/// `heading`, and the page's `title`, `alias` and `tags`), and the rest of it: any other
/// property stays as text.
fn split_properties(text: &str) -> (Vec<(String, String)>, String) {
    let mut properties = Vec::new();
    let mut rest: Vec<&str> = Vec::new();
    for line in text.lines() {
        match property(line) {
            Some((key, value))
                if matches!(
                    key.as_str(),
                    "id" | "collapsed" | "heading" | "title" | "alias" | "tags"
                ) =>
            {
                properties.push((key, value));
            }
            _ => rest.push(line),
        }
    }
    (properties, rest.join("\n"))
}

/// The key, in small letters, and value of a property line (`key:: value`).
fn property(line: &str) -> Option<(String, String)> {
    let (key, value) = line.trim().split_once("::")?;
    let valid = !key.is_empty()
        && key.len() <= 64
        && key
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.'));
    valid.then(|| (key.to_ascii_lowercase(), value.trim().to_owned()))
}

/// The width of indentation: a tab is four columns.
fn columns(indent: &str) -> usize {
    indent.chars().map(|c| if c == '\t' { 4 } else { 1 }).sum()
}

/// `line` without as much of its indentation as is `most` columns wide.
fn strip_columns(line: &str, most: usize) -> &str {
    let mut width = 0;
    for (at, c) in line.char_indices() {
        if !matches!(c, ' ' | '\t') || width >= most {
            return &line[at..];
        }
        width += if c == '\t' { 4 } else { 1 };
    }
    ""
}

/// What a block reference (`((uid))`) reaches: the page and the block's text.
#[derive(Debug, Clone)]
pub(super) struct Referred {
    pub(super) page_id: String,
    pub(super) text: String,
}

/// The blocks of all pages by their identifier.
pub(super) type References = HashMap<String, Referred>;

/// The first line of a block, as a reference to it shows it.
pub(super) fn reference_text(text: &str, dialect: Dialect) -> String {
    let (_, text) = task_marker(text.lines().next().unwrap_or_default(), dialect);
    let mut plain = text.to_owned();
    for mark in ["[[", "]]", "**", "__", "^^", "==", "~~"] {
        plain = plain.replace(mark, "");
    }
    plain.trim().chars().take(REFERENCE_CHARS).collect()
}

/// The Markdown of a page, and whether it was cut at the most it may be written to.
#[derive(Debug)]
pub(super) struct Rendered {
    pub(super) markdown: String,
    pub(super) cut: bool,
}

/// How many bytes `outline` is written to at most with nothing grown: its text, and each
/// block marked as an item of the deepest list. Its block references, and the indent of
/// the lines of a block after its first, are what it grows by.
pub(super) fn plain_bytes(outline: &Outline) -> usize {
    let blocks = outline.blocks.iter();
    let blocks: usize = blocks
        .map(|block| block.text.len() + BLOCK_MARK_BYTES)
        .sum();
    outline.preamble.len().saturating_add(blocks)
}

/// The Markdown of `outline`'s blocks: nested lists, a heading at the top as a heading.
/// It is cut where it holds `most` bytes, and a block reference that would take it past
/// them is left as written.
pub(super) fn render(
    outline: &Outline,
    dialect: Dialect,
    references: &References,
    most: usize,
) -> Rendered {
    let mut out = String::new();
    let mut cut = false;
    if !outline.preamble.is_empty() {
        let mut room = most.saturating_sub(outline.preamble.len());
        out.push_str(&inline(&outline.preamble, dialect, references, &mut room));
        cut = room == 0;
    }
    let mut shift = 0;
    let mut previous: Option<usize> = None;
    let mut in_list = false;
    for block in &outline.blocks {
        if cut || out.len() >= most {
            cut = true;
            break;
        }
        let (done, text) = task_marker(&block.text, dialect);
        // What references may add: the room left past the block's own text and marks.
        let mut room = (most - out.len()).saturating_sub(text.len() + BLOCK_MARK_BYTES);
        let text = inline(text, dialect, references, &mut room);
        cut = room == 0;
        let heading = block.heading.or_else(|| heading_level(&text));
        if block.depth == 0 {
            shift = 0;
        }
        if block.depth == 0 && heading.is_some() && done.is_none() {
            let level = usize::from(heading.unwrap_or(2).clamp(1, 6));
            let body = text.trim_start_matches('#').trim();
            separate(&mut out);
            let _ = write!(out, "{} {}", "#".repeat(level), one_line(body));
            shift = 1;
            previous = None;
            in_list = false;
            continue;
        }
        let wanted = block.depth.saturating_sub(shift).min(MOST_DEPTH);
        let depth = previous.map_or(0, |prev| wanted.min(prev + 1));
        previous = Some(depth);
        if text.trim().is_empty() && done.is_none() {
            continue;
        }
        if in_list {
            out.push('\n');
        } else {
            separate(&mut out);
            in_list = true;
        }
        let indent = "  ".repeat(depth);
        let mark = match done {
            Some(true) => "- [x] ",
            Some(false) => "- [ ] ",
            // A plain item is bulleted otherwise than a task, so that the tasks beside it
            // stay a list of tasks of their own.
            None => "* ",
        };
        for (index, line) in text.lines().enumerate() {
            if out.len() >= most {
                cut = true;
                break;
            }
            if index == 0 {
                let _ = write!(out, "{indent}{mark}{line}");
            } else if line.trim().is_empty() {
                out.push('\n');
            } else {
                let _ = write!(out, "\n{indent}  {line}");
            }
        }
    }
    Rendered { markdown: out, cut }
}

/// Ends what `out` holds with a blank line, unless it is empty.
fn separate(out: &mut String) {
    if !out.is_empty() {
        out.push_str("\n\n");
    }
}

/// The level of a Markdown heading the text begins with (`## …`).
fn heading_level(text: &str) -> Option<u8> {
    let first = text.lines().next()?;
    let hashes = first.len() - first.trim_start_matches('#').len();
    let level = u8::try_from(hashes)
        .ok()
        .filter(|level| (1..=6).contains(level))?;
    first[hashes..].starts_with(' ').then_some(level)
}

/// Whether a block is a task, and whether it is done, and its text without the marker.
pub(super) fn task_marker(text: &str, dialect: Dialect) -> (Option<bool>, &str) {
    const OPEN: [&str; 7] = [
        "TODO ",
        "DOING ",
        "NOW ",
        "LATER ",
        "WAITING ",
        "IN-PROGRESS ",
        "WAIT ",
    ];
    const CLOSED: [&str; 3] = ["DONE ", "CANCELED ", "CANCELLED "];
    let trimmed = text.trim_start();
    if dialect == Dialect::Roam {
        for (marker, done) in [
            ("{{[[TODO]]}}", false),
            ("{{TODO}}", false),
            ("{{[[DONE]]}}", true),
            ("{{DONE}}", true),
        ] {
            if let Some(rest) = trimmed.strip_prefix(marker) {
                return (Some(done), rest.trim_start());
            }
        }
        return (None, text);
    }
    if let Some(rest) = OPEN.iter().find_map(|marker| trimmed.strip_prefix(marker)) {
        return (Some(false), rest);
    }
    if let Some(rest) = CLOSED
        .iter()
        .find_map(|marker| trimmed.strip_prefix(marker))
    {
        return (Some(true), rest);
    }
    (None, text)
}

/// The text of a block with the syntax of its outliner written as Markdown: block
/// references and embeds as the block's text and a reference to its page, `#[[tags]]`
/// and Roam's aliases as `[[links]]`, and Roam's `__italic__` and `^^highlight^^`.
///
/// The references add at most `room` bytes, which they take from it: one that does not
/// fit is left as written, and `room` is 0 from then on.
pub(super) fn inline(
    text: &str,
    dialect: Dialect,
    references: &References,
    room: &mut usize,
) -> String {
    let mut out = text
        .replace("{{embed: ((", "((")
        .replace("{{embed ((", "((")
        .replace("{{[[embed]]: ((", "((")
        .replace("))}}", "))")
        .replace("#[[", "[[");
    out = replace_block_refs(&out, references, room);
    if dialect == Dialect::Roam {
        out = roam_aliases(&out);
        out = pairs(&out, "__", "*");
        out = pairs(&out, "^^", "");
    }
    out
}

/// `((uid))` as the text of the block it names and a reference to its page, while that
/// adds no more than `room` bytes (taken from it); left as it is where no block of the
/// export has that identifier, or past the room.
fn replace_block_refs(text: &str, references: &References, room: &mut usize) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find("((") {
        out.push_str(&rest[..open]);
        let after = &rest[open + 2..];
        let Some(close) = after.find("))") else {
            out.push_str(&rest[open..]);
            return out;
        };
        let written = &rest[open..open + 2 + close + 2];
        let uid = after[..close].trim();
        match references.get(uid) {
            Some(referred) if !uid.is_empty() && *room > 0 => {
                let shown = format!("“{}” [↗]({})", escaped(&referred.text), referred.page_id);
                // A reference that would fill the room is left as written, so that a room
                // of 0 always says one was.
                match room.checked_sub(shown.len().saturating_sub(written.len())) {
                    Some(left) if left > 0 => {
                        *room = left;
                        out.push_str(&shown);
                    }
                    _ => {
                        *room = 0;
                        out.push_str(written);
                    }
                }
            }
            _ => out.push_str(written),
        }
        rest = &after[close + 2..];
    }
    out.push_str(rest);
    out
}

/// Roam's `[label]([[Page]])` as `[[Page|label]]`.
fn roam_aliases(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("]([[") {
        let (head, tail) = rest.split_at(at);
        let Some(open) = head.rfind('[') else {
            out.push_str(&rest[..at + 4]);
            rest = &rest[at + 4..];
            continue;
        };
        let Some(close) = tail[4..].find("]])") else {
            out.push_str(rest);
            return out;
        };
        let label = &head[open + 1..];
        let page = &tail[4..4 + close];
        out.push_str(&head[..open]);
        let _ = write!(out, "[[{page}|{label}]]");
        rest = &tail[4 + close + 3..];
    }
    out.push_str(rest);
    out
}

/// Each pair of `mark` on a line as `with` on both sides; one left alone stays.
fn pairs(text: &str, mark: &str, with: &str) -> String {
    let lines: Vec<String> = text
        .lines()
        .map(|line| {
            let parts: Vec<&str> = line.split(mark).collect();
            if parts.len() < 3 || line.contains('`') {
                return line.to_owned();
            }
            let mut out = String::with_capacity(line.len());
            let paired = (parts.len() - 1) / 2 * 2;
            for (index, part) in parts.iter().enumerate() {
                if index > 0 {
                    out.push_str(if index <= paired { with } else { mark });
                }
                out.push_str(part);
            }
            out
        })
        .collect();
    lines.join("\n")
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}
