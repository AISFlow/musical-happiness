//! The outlines of Logseq and Roam: a page of nested blocks (`- ` bullets), each with
//! its task marker (`TODO`, `DONE`, `{{[[TODO]]}}`), its properties (`id:: …`) and
//! references to other blocks (`((uid))`), written as the nested lists of a page, a
//! block at the top that is a heading written as one.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::mem::size_of;
use std::rc::Rc;

use super::super::held::Held;
use crate::error::AppError;

mod syntax;

use syntax::Fence;
pub(super) use syntax::inline;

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

/// What a block holds beside its text.
const BLOCK_BYTES: usize = size_of::<OutlineBlock>();

/// The outline of a page written in Markdown (Logseq's pages, Roam's Markdown export).
/// Each block, and each line it holds, is taken from `held` as it is read.
///
/// # Errors
///
/// 413 once `held` is spent.
pub(super) fn parse_outline(text: &str, held: &mut Held) -> Result<Outline, AppError> {
    let mut outline = Outline::default();
    let mut preamble = String::new();
    let mut widths: Vec<usize> = Vec::new();
    let mut last_width = 0;
    let mut fence = Fence::default();
    for (index, line) in text.lines().enumerate() {
        let line = line.trim_end_matches('\r');
        let rest = line.trim_start_matches([' ', '\t']);
        let width = columns(&line[..line.len() - rest.len()]);
        let bullet = !fence.is_open()
            && (rest == "-" || rest.starts_with("- ") || rest == "*" || rest.starts_with("* "));
        if bullet {
            while widths.last().is_some_and(|&open| open >= width) {
                widths.pop();
            }
            let depth = widths.len();
            widths.push(width);
            last_width = width;
            let content = rest[1..].trim_start();
            fence.code(content);
            held.take(BLOCK_BYTES + content.len())?;
            outline.blocks.push(OutlineBlock {
                depth,
                text: content.to_owned(),
                ..OutlineBlock::default()
            });
        } else if let Some(block) = outline.blocks.last_mut() {
            let continued = strip_columns(line, last_width + 2);
            fence.code(continued);
            held.take(continued.len() + 1)?;
            block.text.push('\n');
            block.text.push_str(continued);
        } else {
            fence.code(line);
            held.take(line.len() + 1)?;
            if index > 0 {
                preamble.push('\n');
            }
            preamble.push_str(line);
        }
    }
    outline.blocks.shrink_to_fit();
    let (properties, rest) = split_properties(&preamble, &PAGE_PROPERTIES);
    outline.properties = properties;
    rest.trim().clone_into(&mut outline.preamble);
    // The page properties of a page without a preamble are those of its first block.
    let page_first = outline.properties.is_empty();
    let mut page = Vec::new();
    for (index, block) in outline.blocks.iter_mut().enumerate() {
        let read: &[&str] = if index == 0 && page_first {
            &PAGE_PROPERTIES
        } else {
            &BLOCK_PROPERTIES
        };
        let (properties, rest) = split_properties(&block.text, read);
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
    Ok(outline)
}

/// What `outline` holds, as [`parse_outline`] took it.
pub(super) fn outline_bytes(outline: &Outline) -> usize {
    let blocks = outline.blocks.iter();
    let blocks: usize = blocks.map(|block| BLOCK_BYTES + block.text.len()).sum();
    blocks.saturating_add(outline.preamble.len())
}

/// The properties of a block the import reads.
const BLOCK_PROPERTIES: [&str; 3] = ["id", "collapsed", "heading"];
/// Those, and the page's own, where the page's properties are written (its preamble, or
/// else its first block).
const PAGE_PROPERTIES: [&str; 6] = ["id", "collapsed", "heading", "title", "alias", "tags"];

/// The lines of `text` that are properties of `read`, and the rest of it: any other
/// property, and any line of fenced code, stays as text.
fn split_properties(text: &str, read: &[&str]) -> (Vec<(String, String)>, String) {
    let mut properties = Vec::new();
    let mut rest = String::with_capacity(text.len());
    let mut kept = 0_usize;
    let mut fence = Fence::default();
    for line in text.lines() {
        let code = fence.code(line);
        match property(line) {
            Some((key, value)) if !code && read.contains(&key.as_str()) => {
                properties.push((key, value));
            }
            _ => {
                if kept > 0 {
                    rest.push('\n');
                }
                kept += 1;
                rest.push_str(line);
            }
        }
    }
    (properties, rest)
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
    /// The page's identifier, shared by every block of the page.
    pub(super) page_id: Rc<str>,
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

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}
