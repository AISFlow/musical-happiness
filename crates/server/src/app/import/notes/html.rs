//! The Markdown of a note written in HTML: Evernote's ENML (`<en-note>`, `<en-todo>`,
//! `<en-media>`, `<en-crypt>`, `--en-todo` checklists, `-en-codeblock`) and the HTML of
//! Apple Notes and Google Keep, read as a browser reads it (`reader::dom`, bounded, with
//! nothing that runs or embeds) and written block by block.
//!
//! Every letter of the note's text is escaped where Markdown would read it as markup, so
//! the text stays text. A link keeps its address only where a body may hold it
//! ([`is_allowed_href`]) or where it is a path of the export; an attachment of an `.enex`
//! is written as its placeholder, which the import resolves to the stored file.

use std::time::Duration;

use fvoci_model::BODY_MAX_BYTES;

use super::html_parts::{
    Chunk, Line, first_heading, flush, has_style, indent_after_first, join, join_item,
    link_destination, one_line, pipe_table, preformatted, push_code, push_spaced, push_text,
    rows_of,
};
use super::markdown_text::{code_span, escape_into};
use crate::app::reader::dom::{Kind, Page, parse_within};

/// The elements that stand as blocks of their own.
const BLOCKS: [&str; 30] = [
    "address",
    "article",
    "aside",
    "blockquote",
    "body",
    "center",
    "dd",
    "details",
    "div",
    "dl",
    "dt",
    "en-crypt",
    "en-note",
    "figcaption",
    "figure",
    "footer",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "header",
    "hr",
    "html",
    "li",
    "main",
    "ol",
    "p",
    "pre",
];
/// More of them, kept apart for the length of a line.
const BLOCKS_TOO: [&str; 4] = ["section", "summary", "table", "ul"];
/// The deepest lists nest: a list deeper is written as the paragraphs of its items.
const MOST_LISTS: usize = 10;
/// The deepest quotations nest: one deeper is written without its `>`.
const MOST_QUOTES: usize = 4;
/// The most columns of a table: the cells past them join the last.
const MOST_COLUMNS: usize = 20;
/// The most bytes written for one note, the copies made as blocks nest counted too: a
/// body holds at most [`BODY_MAX_BYTES`], so a note is cut where it writes twice that.
const MOST_WRITTEN_BYTES: usize = 2 * BODY_MAX_BYTES;

/// What an `<en-media>` names: the digest of its file.
#[derive(Debug, Clone, Copy)]
pub(super) struct MediaRef<'a> {
    /// The MD5 of the file, in hexadecimal (`hash`).
    pub(super) hash: &'a str,
}

/// What became of a note's HTML beside its Markdown.
#[derive(Debug, Default)]
pub(super) struct HtmlNote {
    /// The Markdown.
    pub(super) markdown: String,
    /// The title the HTML gives (`<title>`, else its first heading), if any.
    pub(super) title: Option<String>,
    /// How many encrypted parts (`<en-crypt>`) were left as a notice.
    pub(super) encrypted: usize,
    /// How many images were inline data (`data:`), which are not imported.
    pub(super) inline_images: usize,
    /// Whether the note wrote more than it may, and only its first part is kept.
    pub(super) cut: bool,
}

/// The Markdown of the note `html`, read for at most `time`; `media` gives the Markdown
/// of an `<en-media>` (an image or a link to its placeholder), or `None` for a file the
/// note does not have.
pub(super) fn note_markdown(
    html: &str,
    time: Duration,
    media: &mut dyn FnMut(MediaRef<'_>) -> Option<String>,
) -> HtmlNote {
    let page = parse_within(html, time);
    let title = page
        .elements("title")
        .first()
        .map(|&index| one_line(&page.text(index)))
        .filter(|title| !title.is_empty());
    let root = page.elements("body").first().copied().unwrap_or(0);
    let mut writer = Writer {
        page: &page,
        media,
        lists: 0,
        quotes: 0,
        tables: 0,
        room: MOST_WRITTEN_BYTES,
        note: HtmlNote::default(),
    };
    let chunks = writer.blocks(root);
    let mut note = writer.note;
    note.markdown = join(&chunks);
    note.title = title.or_else(|| first_heading(&page));
    note
}

struct Writer<'p, 'm> {
    page: &'p Page,
    media: &'m mut dyn FnMut(MediaRef<'_>) -> Option<String>,
    lists: usize,
    quotes: usize,
    /// How many tables the block being written is in.
    tables: usize,
    /// How many more bytes may be written ([`MOST_WRITTEN_BYTES`] at first).
    room: usize,
    note: HtmlNote,
}

impl Writer<'_, '_> {
    /// Takes `bytes` from what may still be written: false once that is spent, where the
    /// note is cut and nothing more is written.
    fn spend(&mut self, bytes: usize) -> bool {
        if let Some(left) = self.room.checked_sub(bytes) {
            self.room = left;
            return true;
        }
        self.room = 0;
        self.note.cut = true;
        false
    }

    /// The blocks of the children of `node`.
    fn blocks(&mut self, node: usize) -> Vec<Chunk> {
        let mut chunks = Vec::new();
        let mut line = Line::default();
        for &child in &self.page.item(node).children {
            if self.note.cut {
                break;
            }
            if self.is_block(child) {
                flush(&mut line, &mut chunks);
                self.block(child, &mut chunks);
            } else {
                self.inline(child, &mut line);
            }
        }
        flush(&mut line, &mut chunks);
        chunks
    }

    fn is_block(&self, node: usize) -> bool {
        let tag = self.page.tag(node);
        BLOCKS.contains(&tag) || BLOCKS_TOO.contains(&tag)
    }

    fn block(&mut self, node: usize, chunks: &mut Vec<Chunk>) {
        let tag = self.page.tag(node);
        let style = self.page.attr(node, "style").unwrap_or_default();
        match tag {
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                let mut line = Line::default();
                self.inline_children(node, &mut line);
                let text = one_line(&line.text);
                if !text.is_empty() && self.spend(text.len()) {
                    let level = usize::from(tag.as_bytes()[1] - b'0');
                    chunks.push(Chunk {
                        text: format!("{} {text}", "#".repeat(level)),
                        list: false,
                    });
                }
            }
            "ul" | "ol" => self.list(node, chunks),
            "blockquote" => self.quote(node, chunks),
            "pre" => self.code(node, chunks),
            "div" if has_style(style, "en-codeblock:true") => self.code(node, chunks),
            "hr" => chunks.push(Chunk {
                text: "---".to_owned(),
                list: false,
            }),
            "table" => self.table(node, chunks),
            "en-crypt" => {
                self.note.encrypted += 1;
                let text =
                    "> [!WARNING]\n> 🔒 암호화된 내용 · Encrypted content (Evernote `en-crypt`)";
                if self.spend(text.len()) {
                    chunks.push(Chunk {
                        text: text.to_owned(),
                        list: false,
                    });
                }
            }
            "li" => self.list_items(&[node], None, chunks),
            _ => chunks.extend(self.blocks(node)),
        }
    }

    fn inline_children(&mut self, node: usize, line: &mut Line) {
        for &child in &self.page.item(node).children {
            if self.note.cut {
                return;
            }
            self.inline(child, line);
        }
    }

    fn code(&mut self, node: usize, chunks: &mut Vec<Chunk>) {
        let text = preformatted(self.page, node);
        if self.spend(text.len()) {
            push_code(chunks, &text);
        }
    }

    fn inline(&mut self, node: usize, line: &mut Line) {
        let tag = match &self.page.item(node).kind {
            Kind::Text(text) => {
                if self.spend(text.len()) {
                    push_text(&mut line.text, text);
                }
                return;
            }
            Kind::Document => return,
            Kind::Element { tag, .. } => tag.as_str(),
        };
        let style = self.page.attr(node, "style").unwrap_or_default();
        match tag {
            "br" => line.text.push_str("\\\n"),
            "en-todo" => {
                let done = self.page.attr(node, "checked") == Some("true");
                if line.text.trim().is_empty() && line.todo.is_none() {
                    line.todo = Some(done);
                } else {
                    push_spaced(&mut line.text, if done { "☑" } else { "☐" });
                }
                self.inline_children(node, line);
            }
            "en-media" => {
                let hash = self.page.attr(node, "hash").unwrap_or_default();
                if let Some(markdown) = (self.media)(MediaRef { hash })
                    && self.spend(markdown.len())
                {
                    push_spaced(&mut line.text, &markdown);
                }
                // A media element is empty; what an HTML reader put inside it follows it.
                self.inline_children(node, line);
            }
            "img" => self.image(node, line),
            "a" => self.link(node, line),
            "code" | "kbd" | "samp" | "tt" => {
                let text = one_line(&self.page.text(node));
                if !text.is_empty() && self.spend(text.len()) {
                    push_spaced(&mut line.text, &code_span(&text));
                }
            }
            "b" | "strong" => self.wrapped(node, line, "**"),
            "i" | "em" | "cite" | "var" => self.wrapped(node, line, "*"),
            "s" | "strike" | "del" => self.wrapped(node, line, "~~"),
            "span" | "font" if has_style(style, "font-weight:bold") => {
                self.wrapped(node, line, "**");
            }
            "span" | "font" if has_style(style, "font-style:italic") => {
                self.wrapped(node, line, "*");
            }
            "span" | "font" if has_style(style, "text-decoration:line-through") => {
                self.wrapped(node, line, "~~");
            }
            _ if self.is_block(node) => {
                // A block where only text may stand: its text, on a line of its own.
                let chunks = self.blocks(node);
                let text = chunks
                    .into_iter()
                    .map(|chunk| chunk.text)
                    .collect::<Vec<_>>();
                let text = text.join(" ");
                if self.spend(text.len()) {
                    push_spaced(&mut line.text, &text);
                    line.text.push_str("\\\n");
                }
            }
            _ => self.inline_children(node, line),
        }
    }

    /// The children of `node` between `mark` on both sides, the spaces around them outside.
    fn wrapped(&mut self, node: usize, line: &mut Line, mark: &str) {
        let mut inner = Line::default();
        self.inline_children(node, &mut inner);
        if !self.spend(inner.text.len()) {
            return;
        }
        let core = inner.text.trim_matches(' ');
        if core.is_empty() || core.contains(mark) {
            line.text.push_str(&inner.text);
            return;
        }
        if inner.text.starts_with(' ') && !line.text.ends_with([' ', '\n']) {
            line.text.push(' ');
        }
        line.text.push_str(mark);
        line.text.push_str(core.trim_end_matches(['\\', '\n']));
        line.text.push_str(mark);
        if inner.text.ends_with(' ') {
            line.text.push(' ');
        }
    }

    fn link(&mut self, node: usize, line: &mut Line) {
        let mut inner = Line::default();
        self.inline_children(node, &mut inner);
        let label = one_line(&inner.text);
        let href = self.page.attr(node, "href").unwrap_or_default().trim();
        let Some(dest) = link_destination(href) else {
            push_spaced(&mut line.text, &label);
            return;
        };
        let label = if label.is_empty() {
            let mut shown = String::new();
            escape_into(&mut shown, href);
            shown
        } else {
            label
        };
        if self.spend(label.len() + dest.len()) {
            push_spaced(&mut line.text, &format!("[{label}]({dest})"));
        }
    }

    fn image(&mut self, node: usize, line: &mut Line) {
        let src = self.page.attr(node, "src").unwrap_or_default().trim();
        if src.starts_with("data:") {
            self.note.inline_images += 1;
            return;
        }
        let Some(dest) = link_destination(src) else {
            return;
        };
        let mut alt = String::new();
        escape_into(
            &mut alt,
            &one_line(self.page.attr(node, "alt").unwrap_or_default()),
        );
        if self.spend(alt.len() + dest.len()) {
            push_spaced(&mut line.text, &format!("![{alt}]({dest})"));
        }
    }

    fn list(&mut self, node: usize, chunks: &mut Vec<Chunk>) {
        let ordered = self.page.tag(node) == "ol";
        let todo = has_style(
            self.page.attr(node, "style").unwrap_or_default(),
            "en-todo:true",
        );
        let start = self
            .page
            .attr(node, "start")
            .and_then(|start| start.trim().parse::<u32>().ok())
            .unwrap_or(1);
        let items: Vec<usize> = self.page.item(node).children.clone();
        let marker = match (ordered, todo) {
            (_, true) => None,
            (true, false) => Some(start),
            (false, false) => Some(0),
        };
        self.list_items(&items, marker, chunks);
    }

    /// The items of a list: numbered from `marker` when it is above 0, bulleted at 0, and
    /// checkboxes as each item's `--en-checked` says when it is `None`.
    fn list_items(&mut self, items: &[usize], marker: Option<u32>, chunks: &mut Vec<Chunk>) {
        let flat = self.lists >= MOST_LISTS;
        self.lists += 1;
        let mut written = Vec::new();
        let mut number = marker.unwrap_or(0);
        for &item in items {
            if matches!(self.page.item(item).kind, Kind::Text(ref text) if text.trim().is_empty()) {
                continue;
            }
            let inner = if self.page.tag(item) == "li" {
                self.blocks(item)
            } else {
                let mut text = Line::default();
                self.inline(item, &mut text);
                let mut lone = Vec::new();
                flush(&mut text, &mut lone);
                lone
            };
            if flat {
                chunks.extend(inner);
                continue;
            }
            let style = self.page.attr(item, "style").unwrap_or_default();
            let mark = match marker {
                None if has_style(style, "en-checked:true") => "- [x] ".to_owned(),
                None => "- [ ] ".to_owned(),
                // Bulleted otherwise than tasks, so that a list of tasks beside stays one.
                Some(0) => "* ".to_owned(),
                Some(_) => {
                    let mark = format!("{number}. ");
                    number = number.saturating_add(1);
                    mark
                }
            };
            let item = indent_after_first(&mark, &join_item(&inner));
            if !self.spend(item.len()) {
                break;
            }
            written.push(item);
        }
        self.lists -= 1;
        if !written.is_empty() {
            chunks.push(Chunk {
                text: written.join("\n"),
                list: true,
            });
        }
    }

    fn quote(&mut self, node: usize, chunks: &mut Vec<Chunk>) {
        if self.quotes >= MOST_QUOTES {
            chunks.extend(self.blocks(node));
            return;
        }
        self.quotes += 1;
        let inner = join(&self.blocks(node));
        self.quotes -= 1;
        if inner.is_empty() {
            return;
        }
        let quoted: Vec<String> = inner
            .lines()
            .map(|line| {
                if line.is_empty() {
                    ">".to_owned()
                } else {
                    format!("> {line}")
                }
            })
            .collect();
        let text = quoted.join("\n");
        if self.spend(text.len()) {
            chunks.push(Chunk { text, list: false });
        }
    }

    /// A table as Markdown's; one inside the cell of another as its text, as Markdown's
    /// tables do not nest.
    fn table(&mut self, node: usize, chunks: &mut Vec<Chunk>) {
        let page = self.page;
        self.tables += 1;
        let mut table: Vec<Vec<String>> = Vec::new();
        for row in rows_of(page, node) {
            let mut cells = Vec::new();
            for &cell in &page.item(row).children {
                if !matches!(page.tag(cell), "td" | "th") {
                    continue;
                }
                let text: Vec<String> = self
                    .blocks(cell)
                    .into_iter()
                    .map(|chunk| chunk.text)
                    .collect();
                let text = one_line(&text.join(" "));
                if cells.len() < MOST_COLUMNS {
                    cells.push(text);
                } else if let Some(last) = cells.last_mut() {
                    last.push(' ');
                    last.push_str(&text);
                }
            }
            if !cells.is_empty() {
                table.push(cells);
            }
        }
        self.tables -= 1;
        let text = if self.tables > 0 {
            one_line(&table.concat().join(" "))
        } else {
            pipe_table(table)
        };
        if !text.is_empty() && self.spend(text.len()) {
            chunks.push(Chunk { text, list: false });
        }
    }
}
