//! The Markdown of a part of a [`Page`]: what the reader keeps of a page and shows.
//!
//! It is written from the tree, never copied from the page: every letter of the page's
//! text is escaped where Markdown would read it as markup (so `<script>` in a page's
//! text is text, and `[x](javascript:…)` too), a code block's fence is longer than any
//! run of backticks in it, and a link or an image is written only to an `http` or
//! `https` address, the one [`url::Url`] wrote of what the page named, its parentheses
//! and spaces percent-encoded. No HTML is written at all.

mod format;

use reqwest::Url;

use self::format::{Line, code_block, code_span, collapse, prefixed};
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
/// The deepest list or blockquote nesting that adds a line prefix; deeper ones write flat.
const MAX_NESTING: usize = 12;

/// `text` as one paragraph that reads as it, every markup character escaped, at most
/// `limit` characters.
pub(super) fn plain(text: &str, limit: usize) -> String {
    let mut line = Line::limited(limit);
    line.text(text);
    line.end().unwrap_or_default()
}

/// The Markdown of the nodes `roots` of `page`, whose links are read against `base`, of
/// at most `most_chars` characters: the blocks that fit, whole, or the first one cut.
pub(super) fn render(page: &Page, roots: &[usize], base: &Url, most_chars: usize) -> String {
    render_with(page, roots, base, most_chars, None)
}

/// What a writer asks of a link or an image's address before it reads it against its
/// base: the destination to write for an address it knows (a file of an imported
/// bundle), or `None`.
pub(crate) type LocalTarget<'a> = &'a dyn Fn(&str) -> Option<String>;

/// [`render`], asking `local` first of each link's and image's address.
pub(super) fn render_with(
    page: &Page,
    roots: &[usize],
    base: &Url,
    most_chars: usize,
    local: Option<LocalTarget<'_>>,
) -> String {
    if most_chars == 0 {
        return String::new();
    }
    let mut writer = Writer {
        page,
        base,
        local,
        budget: most_chars.saturating_add(1),
        nesting: 0,
    };
    let mut blocks = Vec::new();
    for &root in roots {
        if writer.budget == 0 {
            break;
        }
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
    /// Asked first of a link's or an image's address ([`render_with`]).
    local: Option<LocalTarget<'a>>,
    /// Remaining character budget across emitted blocks; once 0, rendering stops.
    budget: usize,
    /// Current nesting depth of lists and blockquotes.
    nesting: usize,
}

impl Writer<'_> {
    /// Appends `block` to `out`, deducting its characters (and separator) from `budget`.
    fn push(&mut self, out: &mut Vec<String>, block: String) {
        if block.is_empty() || self.budget == 0 {
            return;
        }
        let gap = if out.is_empty() { 0 } else { 2 };
        self.budget = self.budget.saturating_sub(gap + block.chars().count());
        out.push(block);
    }

    /// Writes the node at `index` as blocks.
    fn block(&mut self, index: usize, out: &mut Vec<String>) {
        if self.budget == 0 {
            return;
        }
        let tag = self.page.tag(index);
        if UNSHOWN.contains(&tag) || is_hidden(self.page, index) {
            return;
        }
        match tag {
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                let level = usize::from(tag.as_bytes()[1] - b'0');
                let text = self.line(index, Context::default(), self.budget);
                if !text.is_empty() {
                    self.push(out, format!("{} {text}", "#".repeat(level)));
                }
            }
            "ul" | "ol" => self.list(index, out),
            "blockquote" => self.blockquote(index, out),
            "pre" => {
                let text = self.page.text_bounded(index, self.budget);
                if let Some(fenced) = code_block(&text) {
                    self.push(out, fenced);
                }
            }
            "hr" => self.push(out, "---".to_owned()),
            "table" => self.table(index, out),
            "" if matches!(self.page.item(index).kind, Kind::Text(_)) => {
                let mut line = Line::limited(self.budget);
                self.inline(index, &mut line, Context::default());
                if let Some(text) = line.end() {
                    self.push(out, text);
                }
            }
            _ if is_inline(tag) => {
                let mut line = Line::limited(self.budget);
                self.inline(index, &mut line, Context::default());
                if let Some(text) = line.end() {
                    self.push(out, text);
                }
            }
            _ => self.children(index, out),
        }
    }

    fn blockquote(&mut self, index: usize, out: &mut Vec<String>) {
        if self.nesting >= MAX_NESTING {
            self.children(index, out);
            return;
        }
        let before = self.budget;
        let mut inner = Vec::new();
        self.nesting += 1;
        self.children(index, &mut inner);
        self.nesting -= 1;
        if inner.is_empty() {
            self.budget = before;
            return;
        }
        let (quoted, chars) = prefixed(&inner, "> ", "> ", before);
        let gap = if out.is_empty() { 0 } else { 2 };
        self.budget = before.saturating_sub(gap + chars);
        out.push(quoted);
    }

    /// Writes the children of the node at `index` as blocks: runs of text and inline
    /// elements as paragraphs, the rest as blocks of their own.
    fn children(&mut self, index: usize, out: &mut Vec<String>) {
        let mut line = Line::limited(self.budget);
        for &child in &self.page.item(index).children {
            if self.budget == 0 {
                break;
            }
            let tag = self.page.tag(child);
            let text = matches!(self.page.item(child).kind, Kind::Text(_));
            if text || is_inline(tag) {
                self.inline(child, &mut line, Context::default());
            } else {
                if let Some(done) = line.end() {
                    self.push(out, done);
                }
                self.block(child, out);
                line = Line::limited(self.budget);
            }
        }
        if let Some(done) = line.end() {
            self.push(out, done);
        }
    }

    /// The text of the node at `index` on one line, hard breaks as spaces, written where
    /// `within` says.
    fn line(&self, index: usize, within: Context, limit: usize) -> String {
        let mut line = Line::limited(limit);
        let context = Context {
            breaks: false,
            ..within
        };
        for &child in &self.page.item(index).children {
            if line.full() {
                break;
            }
            self.inline(child, &mut line, context);
        }
        line.into_text()
    }

    /// Writes the node at `index` into `line`, as text runs on.
    fn inline(&self, index: usize, line: &mut Line, context: Context) {
        if line.full() {
            return;
        }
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
                let text = collapse(&self.page.text_bounded(index, line.remaining()));
                if !text.is_empty() {
                    line.markup(&code_span(&text));
                }
            }
            "a" => self.link(index, line, context),
            "img" => self.image(index, line),
            _ => {
                for &child in &self.page.item(index).children {
                    if line.full() {
                        break;
                    }
                    self.inline(child, line, context);
                }
            }
        }
    }

    fn wrapped(&self, index: usize, line: &mut Line, context: Context, mark: &str) {
        let text = self.line(index, context, line.remaining());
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
            line.remaining(),
        );
        let href = self.page.attr(index, "href");
        let target = href
            .filter(|_| !context.in_link)
            .and_then(|href| self.target(href));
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
        let Some(target) = source.and_then(|source| self.target(source)) else {
            return;
        };
        let mut alt = Line::limited(line.remaining());
        alt.text(self.page.attr(index, "alt").unwrap_or_default());
        line.markup(&format!("![{}]({target})", alt.into_text()));
    }

    /// The destination written for an address: what [`Writer::local`] says of it, or
    /// the address read against the base.
    fn target(&self, raw: &str) -> Option<String> {
        self.local
            .and_then(|local| local(raw))
            .or_else(|| destination(self.base, raw))
    }

    fn list(&mut self, index: usize, out: &mut Vec<String>) {
        if self.nesting >= MAX_NESTING {
            self.children(index, out);
            return;
        }
        let ordered = self.page.tag(index) == "ol";
        let mut number = self
            .page
            .attr(index, "start")
            .and_then(|start| start.trim().parse::<u32>().ok())
            .unwrap_or(1)
            .min(99_999_999);
        let before = self.budget;
        let mut items = Vec::new();
        self.nesting += 1;
        for &child in &self.page.item(index).children {
            if self.budget == 0 {
                break;
            }
            let item_before = self.budget;
            let mut inner = Vec::new();
            self.block(child, &mut inner);
            if self.page.tag(child) != "li" {
                inner.retain(|block| !block.trim().is_empty());
            }
            if inner.is_empty() {
                self.budget = item_before;
                continue;
            }
            let marker = if ordered {
                format!("{number}. ")
            } else {
                "- ".to_owned()
            };
            let indent = " ".repeat(marker.len());
            let (item, chars) = prefixed(&inner, &marker, &indent, item_before);
            let sep = usize::from(!items.is_empty());
            self.budget = item_before.saturating_sub(sep + chars);
            items.push(item);
            number = number.saturating_add(1);
        }
        self.nesting -= 1;
        if !items.is_empty() {
            let joined = items.join("\n");
            let gap = if out.is_empty() { 0 } else { 2 };
            self.budget = before.saturating_sub(gap + joined.chars().count());
            out.push(joined);
        }
    }

    fn table(&mut self, index: usize, out: &mut Vec<String>) {
        let Some((rows, columns)) = data_table(self.page, index) else {
            // A table that lays out a page, not one of data: its blocks, in order.
            self.children(index, out);
            return;
        };
        let mut lines = Vec::new();
        let mut used = 0;
        for (at, row) in rows.into_iter().enumerate() {
            if used >= self.budget {
                break;
            }
            let mut texts: Vec<String> = self
                .page
                .item(row)
                .children
                .iter()
                .copied()
                .filter(|&cell| matches!(self.page.tag(cell), "td" | "th"))
                .map(|cell| self.line(cell, Context::default(), self.budget.saturating_sub(used)))
                .collect();
            texts.resize(columns, String::new());
            let line = format!("| {} |", texts.join(" | "));
            used += line.chars().count() + 1;
            lines.push(line);
            if at == 0 {
                let rule = format!("|{}", " --- |".repeat(columns));
                used += rule.chars().count() + 1;
                lines.push(rule);
            }
        }
        if !lines.is_empty() {
            self.push(out, lines.join("\n"));
        }
    }
}

/// The rows and column count of a flat data table, or `None` if it lays out blocks/tables.
fn data_table(page: &Page, index: usize) -> Option<(Vec<usize>, usize)> {
    let mut rows = Vec::new();
    let mut columns = 0;
    let mut stack: Vec<usize> = page.item(index).children.iter().rev().copied().collect();
    while let Some(at) = stack.pop() {
        let tag = page.tag(at);
        if matches!(
            tag,
            "table" | "p" | "div" | "ul" | "ol" | "pre" | "blockquote"
        ) {
            return None;
        }
        if tag == "tr" {
            let count = page
                .item(at)
                .children
                .iter()
                .filter(|&&cell| matches!(page.tag(cell), "td" | "th"))
                .count();
            columns = columns.max(count);
            rows.push(at);
        }
        stack.extend(page.item(at).children.iter().rev().copied());
    }
    (2..=MOST_COLUMNS)
        .contains(&columns)
        .then_some((rows, columns))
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
