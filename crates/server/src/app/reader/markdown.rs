//! The Markdown of a part of a [`Page`]: what the reader keeps of a page and shows.
//!
//! It is written from the tree, never copied from the page: every letter of the page's
//! text is escaped where Markdown would read it as markup (so `<script>` in a page's
//! text is text, and `[x](javascript:…)` too), a code block's fence is longer than any
//! run of backticks in it, and a link or an image is written only to an `http` or
//! `https` address, the one [`url::Url`] wrote of what the page named, its parentheses
//! and spaces percent-encoded. No HTML is written at all.

use reqwest::Url;

use super::dom::{Kind, Page};
use fvoci_model::reader::URL_MAX_CHARS;

/// The elements whose text runs on in a line, as a browser lays them out.
const INLINE: [&str; 31] = [
    "a", "abbr", "acronym", "b", "bdi", "bdo", "big", "br", "cite", "code", "data", "del", "dfn",
    "em", "font", "i", "img", "ins", "kbd", "label", "mark", "picture", "q", "s", "samp", "small",
    "span", "strong", "sub", "sup", "time",
];
/// More of them, kept apart for the length of a line.
const INLINE_TOO: [&str; 6] = ["strike", "tt", "u", "var", "wbr", "source"];
/// The elements that show nothing of a page's text.
const UNSHOWN: [&str; 7] = ["head", "title", "meta", "link", "base", "nav", "area"];
/// The most columns of a table written as one.
const MOST_COLUMNS: usize = 20;

/// The Markdown of the nodes `roots` of `page`, whose links are read against `base`, of
/// at most `most_chars` characters: the blocks that fit, whole, or the first one cut.
pub(super) fn render(page: &Page, roots: &[usize], base: &Url, most_chars: usize) -> String {
    let writer = Writer { page, base };
    let mut blocks = Vec::new();
    for &root in roots {
        writer.block(root, &mut blocks);
    }
    let mut markdown = String::new();
    let mut length = 0;
    for block in blocks {
        let chars = block.chars().count();
        let gap = if markdown.is_empty() { 0 } else { 2 };
        if length + gap + chars > most_chars {
            if markdown.is_empty() {
                markdown = block.chars().take(most_chars).collect();
            }
            break;
        }
        if gap > 0 {
            markdown.push_str("\n\n");
        }
        markdown.push_str(&block);
        length += gap + chars;
    }
    markdown
}

/// The address a page names in a link or an image, read against `base`, as it may be
/// written in Markdown: `http` or `https`, with a host, without credentials, at most
/// [`URL_MAX_CHARS`] long; `(`, `)`, `<`, `>`, `\` and spaces percent-encoded.
pub(super) fn destination(base: &Url, raw: &str) -> Option<String> {
    let url = base.join(raw.trim()).ok()?;
    let fit = matches!(url.scheme(), "http" | "https")
        && url.host_str().is_some_and(|host| !host.is_empty())
        && url.username().is_empty()
        && url.password().is_none();
    if !fit {
        return None;
    }
    let mut written = String::with_capacity(url.as_str().len());
    for c in url.as_str().chars() {
        match c {
            '(' => written.push_str("%28"),
            ')' => written.push_str("%29"),
            '<' => written.push_str("%3C"),
            '>' => written.push_str("%3E"),
            '\\' => written.push_str("%5C"),
            c if c.is_whitespace() || c.is_control() => {
                let mut bytes = [0_u8; 4];
                for byte in c.encode_utf8(&mut bytes).bytes() {
                    written.extend(['%', hex(byte >> 4), hex(byte & 0x0F)]);
                }
            }
            c => written.push(c),
        }
    }
    (written.len() <= URL_MAX_CHARS).then_some(written)
}

/// The hexadecimal digit of `nibble` (below 16), in capitals.
fn hex(nibble: u8) -> char {
    char::from(b"0123456789ABCDEF"[usize::from(nibble & 0x0F)])
}

/// Whether `tag` is an element whose text runs on in a line.
pub(super) fn is_inline(tag: &str) -> bool {
    INLINE.contains(&tag) || INLINE_TOO.contains(&tag)
}

/// Whether the element at `index` is hidden from who reads the page.
pub(super) fn is_hidden(page: &Page, index: usize) -> bool {
    page.attr(index, "hidden").is_some()
        || page.attr(index, "aria-hidden") == Some("true")
        || page.attr(index, "style").is_some_and(|style| {
            let style: String = style.chars().filter(|c| !c.is_whitespace()).collect();
            let style = style.to_ascii_lowercase();
            style.contains("display:none") || style.contains("visibility:hidden")
        })
}

struct Writer<'a> {
    page: &'a Page,
    base: &'a Url,
}

impl Writer<'_> {
    /// Writes the node at `index` as blocks.
    fn block(&self, index: usize, out: &mut Vec<String>) {
        let tag = self.page.tag(index);
        if UNSHOWN.contains(&tag) || is_hidden(self.page, index) {
            return;
        }
        match tag {
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                let level = usize::from(tag.as_bytes()[1] - b'0');
                let text = self.line(index, Context::default());
                if !text.is_empty() {
                    out.push(format!("{} {text}", "#".repeat(level)));
                }
            }
            "ul" | "ol" => self.list(index, out),
            "blockquote" => {
                let mut inner = Vec::new();
                self.children(index, &mut inner);
                if !inner.is_empty() {
                    out.push(prefixed(&inner.join("\n\n"), "> ", "> "));
                }
            }
            "pre" => code_block(&self.page.text(index), out),
            "hr" => out.push("---".to_owned()),
            "table" => self.table(index, out),
            "" if matches!(self.page.item(index).kind, Kind::Text(_)) => {
                let mut line = Line::default();
                self.inline(index, &mut line, Context::default());
                line.end(out);
            }
            _ if is_inline(tag) => {
                let mut line = Line::default();
                self.inline(index, &mut line, Context::default());
                line.end(out);
            }
            _ => self.children(index, out),
        }
    }

    /// Writes the children of the node at `index` as blocks: runs of text and inline
    /// elements as paragraphs, the rest as blocks of their own.
    fn children(&self, index: usize, out: &mut Vec<String>) {
        let mut line = Line::default();
        for &child in &self.page.item(index).children {
            let tag = self.page.tag(child);
            let text = matches!(self.page.item(child).kind, Kind::Text(_));
            if text || is_inline(tag) {
                self.inline(child, &mut line, Context::default());
            } else {
                line.end(out);
                self.block(child, out);
            }
        }
        line.end(out);
    }

    /// The text of the node at `index` on one line, hard breaks as spaces, written where
    /// `within` says.
    fn line(&self, index: usize, within: Context) -> String {
        let mut line = Line::default();
        let context = Context {
            breaks: false,
            ..within
        };
        for &child in &self.page.item(index).children {
            self.inline(child, &mut line, context);
        }
        line.text
    }

    /// Writes the node at `index` into `line`, as text runs on.
    fn inline(&self, index: usize, line: &mut Line, context: Context) {
        if let Kind::Text(text) = &self.page.item(index).kind {
            line.text(text);
            return;
        }
        let tag = self.page.tag(index);
        if UNSHOWN.contains(&tag) || is_hidden(self.page, index) {
            return;
        }
        match tag {
            "br" if context.breaks => line.markup("\\\n"),
            "br" | "wbr" => line.space(),
            "strong" | "b" => self.wrapped(index, line, context, "**"),
            "em" | "i" | "cite" => self.wrapped(index, line, context, "*"),
            "code" | "kbd" | "samp" | "tt" => {
                let text = collapse(&self.page.text(index));
                if !text.is_empty() {
                    line.markup(&code_span(&text));
                }
            }
            "a" => self.link(index, line, context),
            "img" => self.image(index, line),
            _ => {
                for &child in &self.page.item(index).children {
                    self.inline(child, line, context);
                }
            }
        }
    }

    fn wrapped(&self, index: usize, line: &mut Line, context: Context, mark: &str) {
        let text = self.line(index, context);
        if !text.is_empty() {
            line.markup(&format!("{mark}{text}{mark}"));
        }
    }

    fn link(&self, index: usize, line: &mut Line, context: Context) {
        let text = self.line(
            index,
            Context {
                in_link: true,
                ..context
            },
        );
        let href = self.page.attr(index, "href");
        let target = href
            .filter(|_| !context.in_link)
            .and_then(|href| destination(self.base, href));
        match target {
            Some(target) if !text.is_empty() => line.markup(&format!("[{text}]({target})")),
            _ => line.markup(&text),
        }
    }

    fn image(&self, index: usize, line: &mut Line) {
        let source = self
            .page
            .attr(index, "src")
            .or_else(|| self.page.attr(index, "data-src"));
        let Some(target) = source.and_then(|source| destination(self.base, source)) else {
            return;
        };
        let mut alt = Line::default();
        alt.text(self.page.attr(index, "alt").unwrap_or_default());
        line.markup(&format!("![{}]({target})", alt.text));
    }

    fn list(&self, index: usize, out: &mut Vec<String>) {
        let ordered = self.page.tag(index) == "ol";
        let mut number = self
            .page
            .attr(index, "start")
            .and_then(|start| start.trim().parse::<u32>().ok())
            .unwrap_or(1)
            .min(99_999_999);
        let mut items = Vec::new();
        for &child in &self.page.item(index).children {
            let mut inner = Vec::new();
            self.block(child, &mut inner);
            if self.page.tag(child) != "li" {
                inner.retain(|block| !block.trim().is_empty());
            }
            if inner.is_empty() {
                continue;
            }
            let marker = if ordered {
                format!("{number}. ")
            } else {
                "- ".to_owned()
            };
            let indent = " ".repeat(marker.len());
            items.push(prefixed(&inner.join("\n\n"), &marker, &indent));
            number = number.saturating_add(1);
        }
        if !items.is_empty() {
            out.push(items.join("\n"));
        }
    }

    fn table(&self, index: usize, out: &mut Vec<String>) {
        let rows: Vec<usize> = self
            .page
            .descendants(index)
            .into_iter()
            .filter(|&row| self.page.tag(row) == "tr")
            .collect();
        let cells = |row: usize| -> Vec<usize> {
            self.page
                .item(row)
                .children
                .iter()
                .copied()
                .filter(|&cell| matches!(self.page.tag(cell), "td" | "th"))
                .collect()
        };
        let columns = rows.iter().map(|&row| cells(row).len()).max().unwrap_or(0);
        let laid_out = self.page.descendants(index).into_iter().skip(1).any(|at| {
            matches!(
                self.page.tag(at),
                "table" | "p" | "div" | "ul" | "ol" | "pre" | "blockquote"
            )
        });
        if laid_out || !(2..=MOST_COLUMNS).contains(&columns) {
            // A table that lays out a page, not one of data: its blocks, in order.
            self.children(index, out);
            return;
        }
        let mut lines = Vec::new();
        for (at, &row) in rows.iter().enumerate() {
            let mut texts: Vec<String> = cells(row)
                .into_iter()
                .map(|cell| self.line(cell, Context::default()))
                .collect();
            texts.resize(columns, String::new());
            lines.push(format!("| {} |", texts.join(" | ")));
            if at == 0 {
                lines.push(format!("|{}", " --- |".repeat(columns)));
            }
        }
        out.push(lines.join("\n"));
    }
}

/// How text is written where it is.
#[derive(Debug, Clone, Copy)]
struct Context {
    /// Whether a line break is written as one (not in a heading or a cell of a table).
    breaks: bool,
    /// Whether it is in a link, where no other link is written.
    in_link: bool,
}

impl Default for Context {
    fn default() -> Self {
        Self {
            breaks: true,
            in_link: false,
        }
    }
}

/// A paragraph being written: its spaces collapsed, its letters escaped.
#[derive(Debug, Default)]
struct Line {
    text: String,
    space: bool,
}

impl Line {
    fn text(&mut self, text: &str) {
        for c in text.chars() {
            if c.is_whitespace() || c.is_control() {
                self.space();
                continue;
            }
            self.start();
            if is_markup(c) {
                self.text.push('\\');
            }
            self.text.push(c);
        }
    }

    /// Markdown written by the writer, not by the page.
    fn markup(&mut self, markup: &str) {
        self.start();
        self.text.push_str(markup);
    }

    fn space(&mut self) {
        self.space = !self.text.is_empty() && !self.text.ends_with('\n');
    }

    fn start(&mut self) {
        if std::mem::take(&mut self.space) {
            self.text.push(' ');
        }
    }

    /// Ends the paragraph into `out`, if it has any text.
    fn end(&mut self, out: &mut Vec<String>) {
        let text = std::mem::take(&mut self.text);
        self.space = false;
        let text = text.trim_end_matches(['\\', '\n', ' ']);
        if !text.is_empty() {
            out.push(
                text.lines()
                    .map(guard_line_start)
                    .collect::<Vec<_>>()
                    .join("\n"),
            );
        }
    }
}

/// Whether Markdown may read `c` in text as markup: it is escaped wherever it is.
fn is_markup(c: char) -> bool {
    matches!(
        c,
        '\\' | '`'
            | '*'
            | '_'
            | '['
            | ']'
            | '<'
            | '>'
            | '#'
            | '|'
            | '~'
            | '&'
            | '!'
            | '('
            | ')'
            | '{'
            | '}'
            | '$'
    )
}

/// A line of a paragraph that would begin a list, a heading or a break otherwise.
fn guard_line_start(line: &str) -> String {
    let digits = line.chars().take_while(char::is_ascii_digit).count();
    let mut guarded = String::with_capacity(line.len() + 1);
    if line.starts_with(['-', '+', '=']) {
        guarded.push('\\');
    } else if digits > 0 && line[digits..].starts_with(['.', ')']) {
        guarded.push_str(&line[..digits]);
        guarded.push('\\');
        guarded.push_str(&line[digits..]);
        return guarded;
    }
    guarded.push_str(line);
    guarded
}

/// `text` with every run of spaces one space, trimmed.
fn collapse(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The longest run of backticks in `text`.
fn longest_backticks(text: &str) -> usize {
    text.split(|c| c != '`').map(str::len).max().unwrap_or(0)
}

/// `text` as a code span: in more backticks than any run of them in it.
fn code_span(text: &str) -> String {
    let fence = "`".repeat(longest_backticks(text) + 1);
    let pad = if text.starts_with('`') || text.ends_with('`') {
        " "
    } else {
        ""
    };
    format!("{fence}{pad}{text}{pad}{fence}")
}

/// `text` as a fenced code block, its fence longer than any run of backticks in it.
fn code_block(text: &str, out: &mut Vec<String>) {
    let text = text.trim_matches('\n');
    if text.trim().is_empty() {
        return;
    }
    let text: String = text
        .chars()
        .filter(|c| *c == '\n' || *c == '\t' || !c.is_control())
        .collect();
    let fence = "`".repeat(longest_backticks(&text).max(2) + 1);
    out.push(format!("{fence}\n{text}\n{fence}"));
}

/// `text` with `first` before its first line and `rest` before the others that have
/// any text.
fn prefixed(text: &str, first: &str, rest: &str) -> String {
    let mut lines = Vec::new();
    for (at, line) in text.split('\n').enumerate() {
        let prefix = if at == 0 { first } else { rest };
        if line.is_empty() && at > 0 {
            lines.push(prefix.trim_end().to_owned());
        } else {
            lines.push(format!("{prefix}{line}"));
        }
    }
    lines.join("\n")
}
