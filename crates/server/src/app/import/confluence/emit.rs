//! The Markdown of a Confluence page, written from its tree (HTML, or storage format
//! made ready by [`super::storage`]), never copied from it: every letter of its text is
//! escaped, a code block's fence is longer than any run of backticks in it, and no
//! HTML is written but a toggle's `<details>`. Links to pages of the export become
//! references (`[[cfp-N]]`), its attachments `cfa-N` targets, both named by the
//! page's [`Targets`]; a link elsewhere is kept only to `http`, `https` or `mailto`.
//! Macros are [`super::macros`]'.

use std::fmt::Write as _;

use crate::app::import::summary::ImportWarningCode;
use crate::app::import::trackers::text::escape_markdown;
use crate::app::reader::{Kind, Page};

/// How deep lists, quotes, callouts and toggles nest before what is deeper is written
/// flat: well within the depth the Markdown converter takes.
pub(crate) const MAX_NESTING: usize = 12;

/// The elements whose text runs on in a line.
const INLINE: [&str; 34] = [
    "a", "abbr", "b", "bdi", "bdo", "big", "br", "cite", "code", "data", "del", "dfn", "em",
    "font", "i", "img", "ins", "kbd", "label", "mark", "q", "s", "samp", "small", "span", "strike",
    "strong", "sub", "sup", "time", "tt", "u", "var", "wbr",
];

/// The storage format's elements whose text runs on in a line.
const INLINE_STORAGE: [&str; 5] = [
    "ac:link",
    "ac:image",
    "ac:emoticon",
    "ac:inline-comment-marker",
    "ac:placeholder",
];

/// The elements that show nothing of a page.
const UNSHOWN: [&str; 7] = [
    "head",
    "title",
    "meta",
    "link",
    "base",
    "ac:parameter",
    "ac:placeholder",
];

/// What a page's links and images lead to: the pages and attachments of the export,
/// each by the target it is written as in Markdown.
pub(crate) trait Targets {
    /// The page titled `title`.
    fn page_by_title(&self, title: &str) -> Option<String>;
    /// The page an address of the export (`Page_123.html`, `…/pages/123/…`) names.
    fn page_by_href(&self, href: &str) -> Option<String>;
    /// This page's attachment named `name`.
    fn attachment_by_name(&mut self, name: &str) -> Option<String>;
    /// The attachment at an address of the export (`attachments/123/456.png`).
    fn attachment_by_href(&mut self, href: &str) -> Option<String>;
}

/// A notice of something a page lost on the way.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Note {
    pub(crate) code: ImportWarningCode,
    pub(crate) reason: String,
}

/// The Markdown of the node `root` of `page` and what it lost.
pub(crate) fn page_markdown(
    page: &Page,
    root: usize,
    targets: &mut dyn Targets,
) -> (String, Vec<Note>) {
    let mut writer = Writer {
        page,
        targets,
        notes: Vec::new(),
        nesting: 0,
    };
    let blocks = writer.blocks(root);
    (blocks.join("\n\n"), writer.notes)
}

pub(crate) struct Writer<'a> {
    pub(crate) page: &'a Page,
    pub(crate) targets: &'a mut dyn Targets,
    pub(crate) notes: Vec<Note>,
    pub(crate) nesting: usize,
}

impl Writer<'_> {
    pub(crate) fn note(&mut self, code: ImportWarningCode, reason: impl Into<String>) {
        let reason = reason.into();
        if self.notes.len() < 50 && !self.notes.iter().any(|note| note.reason == reason) {
            self.notes.push(Note { code, reason });
        }
    }

    pub(crate) fn tag(&self, index: usize) -> &str {
        self.page.tag(index)
    }

    pub(crate) fn children(&self, index: usize) -> Vec<usize> {
        self.page.item(index).children.clone()
    }

    /// Whether the node at `index` runs on in a line.
    pub(crate) fn is_inline(&self, index: usize) -> bool {
        let tag = self.tag(index);
        match &self.page.item(index).kind {
            Kind::Text(_) => true,
            Kind::Document => false,
            Kind::Element { .. } => {
                INLINE.contains(&tag)
                    || INLINE_STORAGE.contains(&tag)
                    || tag.starts_with("ri:")
                    || (tag == "ac:structured-macro" && super::macros::is_inline_macro(self, index))
            }
        }
    }

    /// The blocks of the children of `index`: runs of inline children as paragraphs.
    pub(crate) fn blocks(&mut self, index: usize) -> Vec<String> {
        let mut out = Vec::new();
        let mut line = String::new();
        for child in self.children(index) {
            if self.is_inline(child) {
                self.inline(child, &mut line);
                continue;
            }
            flush(&mut line, &mut out);
            self.block(child, &mut out);
        }
        flush(&mut line, &mut out);
        out
    }

    fn block(&mut self, index: usize, out: &mut Vec<String>) {
        let tag = self.tag(index).to_owned();
        if UNSHOWN.contains(&tag.as_str()) {
            return;
        }
        match tag.as_str() {
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                let level = usize::from(tag.as_bytes()[1] - b'0');
                let text = self.inline_of(index);
                if !text.is_empty() {
                    out.push(format!(
                        "{} {}",
                        "#".repeat(level),
                        text.replace("\\\n", " ")
                    ));
                }
            }
            "ul" | "ac:task-list" => out.extend(self.list(index, "-")),
            "ol" => out.extend(self.list(index, "1.")),
            "table" => out.extend(self.table(index)),
            "blockquote" => {
                let inner = self.nested(index);
                if self.nesting >= MAX_NESTING {
                    out.extend(inner);
                } else {
                    out.extend(quote(&inner, None));
                }
            }
            "pre" => {
                let language = super::macros::pre_language(self, index);
                out.extend(code_block(&self.page.text(index), &language));
            }
            "hr" => out.push("---".to_owned()),
            "ac:structured-macro" | "ac:macro" => {
                out.extend(super::macros::storage_macro(self, index));
            }
            _ => match super::macros::html_macro(self, index) {
                Some(blocks) => out.extend(blocks),
                None => out.extend(self.blocks(index)),
            },
        }
    }

    /// The blocks of the children of `index`, one level deeper; flat past
    /// [`MAX_NESTING`].
    pub(crate) fn nested(&mut self, index: usize) -> Vec<String> {
        self.nesting += 1;
        let blocks = self.blocks(index);
        self.nesting -= 1;
        blocks
    }

    /// The text of the children of `index` as one Markdown line.
    pub(crate) fn inline_of(&mut self, index: usize) -> String {
        let mut line = String::new();
        for child in self.children(index) {
            self.inline(child, &mut line);
        }
        line.trim().to_owned()
    }

    fn inline(&mut self, index: usize, line: &mut String) {
        if let Kind::Text(text) = &self.page.item(index).kind {
            push_text(line, text);
            return;
        }
        let tag = self.tag(index).to_owned();
        match tag.as_str() {
            "br" => line.push_str("\\\n"),
            "strong" | "b" => self.wrapped(index, "**", line),
            "em" | "i" | "cite" => self.wrapped(index, "*", line),
            "s" | "del" | "strike" => self.wrapped(index, "~~", line),
            "code" | "tt" | "kbd" | "samp" => {
                let text = self.page.text(index);
                if !text.trim().is_empty() {
                    line.push_str(&code_span(&text));
                }
            }
            "a" => self.anchor(index, line),
            "img" => self.image(index, line),
            "time" => {
                let text = self.inline_of(index);
                let shown = if text.is_empty() {
                    escape_markdown(self.page.attr(index, "datetime").unwrap_or(""))
                } else {
                    text
                };
                line.push_str(&shown);
            }
            "ac:link" => super::macros::storage_link(self, index, line),
            "ac:image" => super::macros::storage_image(self, index, line),
            "ac:emoticon" => {
                let shown = self.page.attr(index, "ac:emoji-fallback").unwrap_or("");
                push_text(line, shown);
            }
            "ac:structured-macro" => super::macros::inline_macro(self, index, line),
            _ if UNSHOWN.contains(&tag.as_str()) => {}
            _ => {
                for child in self.children(index) {
                    self.inline(child, line);
                }
            }
        }
    }

    fn wrapped(&mut self, index: usize, mark: &str, line: &mut String) {
        let inner = self.inline_of(index);
        if inner.is_empty() || inner.contains('\n') {
            line.push_str(&inner);
        } else {
            let _ = write!(line, "{mark}{inner}{mark}");
        }
    }

    fn anchor(&mut self, index: usize, line: &mut String) {
        let href = self
            .page
            .attr(index, "href")
            .unwrap_or("")
            .trim()
            .to_owned();
        let label = self.inline_of(index);
        let label = if label.is_empty() {
            escape_markdown(&href)
        } else {
            label
        };
        if is_attachment_href(&href) {
            if let Some(target) = self.targets.attachment_by_href(&href) {
                let _ = write!(line, "[{label}]({target})");
            } else {
                self.note(
                    ImportWarningCode::MissingLocalAsset,
                    format!("an attachment it links to is not in the export: {href}"),
                );
                line.push_str(&label);
            }
        } else if let Some(target) = self.targets.page_by_href(&href) {
            let _ = write!(line, "[[{target}]]");
        } else if let Some(address) = external(&href) {
            let _ = write!(line, "[{label}](<{address}>)");
        } else {
            line.push_str(&label);
        }
    }

    fn image(&mut self, index: usize, line: &mut String) {
        let src = self
            .page
            .attr(index, "data-image-src")
            .or_else(|| self.page.attr(index, "src"))
            .unwrap_or("")
            .trim()
            .to_owned();
        let alt = escape_markdown(self.page.attr(index, "alt").unwrap_or(""));
        if is_attachment_href(&src) {
            match self.targets.attachment_by_href(&src) {
                Some(target) => {
                    let _ = write!(line, "![{alt}]({target})");
                }
                None => self.note(
                    ImportWarningCode::MissingLocalAsset,
                    format!("an image it shows is not in the export: {src}"),
                ),
            }
        } else if let Some(address) = external(&src) {
            let _ = write!(line, "![{alt}](<{address}>)");
        } else if src.contains("emoticons") {
            line.push_str(&alt);
        }
    }

    /// The list at `index`, its items marked `marker` (`-` or `1.`) but tasks.
    fn list(&mut self, index: usize, marker: &'static str) -> Vec<String> {
        if self.nesting >= MAX_NESTING {
            return self.blocks(index);
        }
        let tasks = super::macros::has_class(self.page, index, "inline-task-list");
        let mut items = Vec::new();
        for item in self.children(index) {
            let tag = self.tag(item).to_owned();
            let (marker, body) = match tag.as_str() {
                "li" if tasks => {
                    let done = super::macros::has_class(self.page, item, "checked");
                    (if done { "- [x]" } else { "- [ ]" }, self.nested(item))
                }
                "li" => (marker, self.nested(item)),
                "ac:task" => super::macros::storage_task(self, item),
                _ => continue,
            };
            let body = body.join("\n\n");
            if body.trim().is_empty() {
                continue;
            }
            items.push(indent_item(marker, &body));
        }
        if items.is_empty() {
            Vec::new()
        } else {
            vec![items.join("\n")]
        }
    }

    fn table(&mut self, index: usize) -> Vec<String> {
        let mut rows: Vec<Vec<String>> = Vec::new();
        let mut groups = vec![index];
        groups.extend(
            self.children(index)
                .into_iter()
                .filter(|&child| matches!(self.tag(child), "thead" | "tbody" | "tfoot")),
        );
        for group in groups {
            for row in self.children(group) {
                if self.tag(row) != "tr" {
                    continue;
                }
                let mut cells = Vec::new();
                for cell in self.children(row) {
                    if matches!(self.tag(cell), "td" | "th") {
                        cells.push(table_cell(&self.nested(cell).join(" ")));
                    }
                }
                if !cells.is_empty() {
                    rows.push(cells);
                }
            }
        }
        let width = rows.iter().map(Vec::len).max().unwrap_or(0);
        if width == 0 {
            return Vec::new();
        }
        let mut lines = Vec::with_capacity(rows.len() + 1);
        for (at, mut row) in rows.into_iter().enumerate() {
            row.resize(width, String::new());
            lines.push(format!("| {} |", row.join(" | ")));
            if at == 0 {
                lines.push(format!("|{}", " --- |".repeat(width)));
            }
        }
        vec![lines.join("\n")]
    }
}

/// Ends the paragraph `line` holds, if any, into `out`.
fn flush(line: &mut String, out: &mut Vec<String>) {
    let text = line.trim().trim_end_matches("\\\n").trim();
    if !text.is_empty() {
        out.push(text.to_owned());
    }
    line.clear();
}

/// Text of a page with its runs of white space as one space, escaped.
fn push_text(line: &mut String, text: &str) {
    for letter in text.chars() {
        if letter.is_whitespace() {
            if !line.is_empty() && !line.ends_with([' ', '\n']) {
                line.push(' ');
            }
        } else {
            line.push_str(&escape_markdown(letter.encode_utf8(&mut [0; 4])));
        }
    }
}

/// An item of a list: its marker, then its blocks, the lines after the first indented.
pub(crate) fn indent_item(marker: &str, body: &str) -> String {
    let mut lines = body.lines();
    let mut item = format!("{marker} {}", lines.next().unwrap_or(""));
    for line in lines {
        item.push('\n');
        if !line.is_empty() {
            item.push_str("    ");
            item.push_str(line);
        }
    }
    item
}

/// `blocks` in a quote, opening with the alert of a callout where `alert` names one.
pub(crate) fn quote(blocks: &[String], alert: Option<&str>) -> Option<String> {
    let body = blocks.join("\n\n");
    if body.trim().is_empty() && alert.is_none() {
        return None;
    }
    let mut lines: Vec<String> = alert
        .map(|alert| format!("> [!{alert}]"))
        .into_iter()
        .collect();
    lines.extend(
        body.lines()
            .map(|line| format!("> {line}").trim_end().to_owned()),
    );
    Some(lines.join("\n"))
}

/// A fenced code block of `text` in `language`.
pub(crate) fn code_block(text: &str, language: &str) -> Option<String> {
    let text = text.trim_matches('\n');
    if text.trim().is_empty() {
        return None;
    }
    let fence = "`".repeat(longest_run(text, '`').max(2) + 1);
    let language: String = language
        .chars()
        .filter(|letter| letter.is_ascii_alphanumeric() || matches!(letter, '-' | '+' | '#' | '_'))
        .take(32)
        .collect();
    Some(format!("{fence}{language}\n{text}\n{fence}"))
}

/// A code span of `text`, its ticks more than any run of them in it.
fn code_span(text: &str) -> String {
    let text = text.replace('\n', " ");
    let ticks = "`".repeat(longest_run(&text, '`') + 1);
    format!("{ticks} {text} {ticks}")
}

fn longest_run(text: &str, letter: char) -> usize {
    let mut longest = 0;
    let mut run = 0;
    for found in text.chars() {
        run = if found == letter { run + 1 } else { 0 };
        longest = longest.max(run);
    }
    longest
}

/// A cell of a table: one line, each `|` not escaped yet escaped.
fn table_cell(text: &str) -> String {
    let flat = text.replace("\\\n", " ").replace('\n', " ");
    let mut out = String::with_capacity(flat.len());
    let mut backslashes = 0;
    for letter in flat.chars() {
        if letter == '|' && backslashes % 2 == 0 {
            out.push('\\');
        }
        backslashes = if letter == '\\' { backslashes + 1 } else { 0 };
        out.push(letter);
    }
    out.trim().to_owned()
}

/// Whether `href` is an attachment of the export: under its `attachments/`.
fn is_attachment_href(href: &str) -> bool {
    let href = href.trim_start_matches("./");
    href.starts_with("attachments/") || href.contains("/attachments/") && !href.contains("://")
}

/// `href` as an address a link keeps: `http`, `https` or `mailto`, without spaces or
/// angle brackets.
pub(crate) fn external(href: &str) -> Option<String> {
    let lower = href.to_ascii_lowercase();
    let fit = ["http://", "https://", "mailto:"]
        .iter()
        .any(|scheme| lower.starts_with(scheme))
        && !href.contains(['<', '>', ' ', '\n']);
    fit.then(|| href.to_owned())
}
