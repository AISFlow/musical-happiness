//! An ADF document's tree written as Markdown into one buffer, held to its budget as
//! it is written: each letter is counted as it is put, and writing stops as soon as
//! the budget is passed, so no copy of a part of the document is made and no Markdown
//! is held past it. Quotes and list items prefix the lines written in them; a table's
//! cells are written on one line, each `|` in them escaped once, and only its header
//! row is filled out to its width.

use fvoci_model::TABLE_MAX_COLUMNS;

use super::tree::{Kind, Marks, Node};
use crate::app::import::trackers::text::{longest_run, parse_day};

/// How deep blocks nest before the rest is left out (the JSON is held to less already).
const MOST_DEPTH: usize = 48;

/// What each line in a quote opens with.
const QUOTE: &str = "> ";

/// What each line of a list item but its first opens with.
const INDENT: &str = "    ";

/// The most bytes one step of writing puts: a letter, its escapes, and the prefixes of
/// the line it begins (one per block it is in).
const MOST_STEP: usize = 8 + MOST_DEPTH * INDENT.len();

/// What strong, emphasis and strike are written as, outermost first.
const WRAPS: [(Marks, &str); 3] = [
    (Marks::STRONG, "**"),
    (Marks::EM, "*"),
    (Marks::STRIKE, "~~"),
];

/// What of a text put is escaped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Escape {
    Nothing,
    Punctuation,
}

/// The Markdown passed its budget: what is written is given up.
#[derive(Debug)]
struct Over;

type Written = Result<(), Over>;

/// `document` as Markdown of at most `most` bytes: `None` as soon as it passes them.
pub(super) fn markdown(document: &Node, most: usize) -> Option<String> {
    let mut writer = Writer {
        out: String::new(),
        most,
        prefixes: Vec::new(),
        fresh: true,
        cells: 0,
        backslashes: 0,
        shown: false,
    };
    writer.blocks(document, 0).ok()?;
    Some(writer.out)
}

struct Writer {
    out: String,
    most: usize,
    /// What each line opens with, outermost first: [`QUOTE`] and [`INDENT`].
    prefixes: Vec<&'static str>,
    /// Whether nothing is written on the line yet, not even its prefixes.
    fresh: bool,
    /// How many table cells are open: in one, a line ends as a space and `|` is escaped.
    cells: usize,
    /// How many backslashes were just written: an odd count escapes what follows.
    backslashes: usize,
    /// Whether anything but white space was written since this was last cleared.
    shown: bool,
}

/// Where a writer was: what follows is taken back where it shows nothing.
#[derive(Clone, Copy)]
struct Mark {
    len: usize,
    fresh: bool,
    backslashes: usize,
}

impl Writer {
    fn mark(&self) -> Mark {
        Mark {
            len: self.out.len(),
            fresh: self.fresh,
            backslashes: self.backslashes,
        }
    }

    fn reset(&mut self, mark: Mark) {
        self.out.truncate(mark.len);
        self.fresh = mark.fresh;
        self.backslashes = mark.backslashes;
    }

    /// Puts markup as it is.
    fn markup(&mut self, markup: &str) -> Written {
        self.put(markup, Escape::Nothing)
    }

    /// Puts text, each ASCII punctuation mark of it escaped.
    fn text(&mut self, text: &str) -> Written {
        self.put(text, Escape::Punctuation)
    }

    /// Puts `text`, `escape` escaped. A line feed ends the line, or is a space in a cell;
    /// in a cell, each `|` not escaped yet is.
    fn put(&mut self, text: &str, escape: Escape) -> Written {
        for letter in text.chars() {
            if letter == '\n' {
                self.newline()?;
                continue;
            }
            self.room();
            if self.fresh {
                self.open_line();
            }
            if escape == Escape::Punctuation && letter.is_ascii_punctuation() {
                self.letter('\\');
            }
            if letter == '|' && self.cells > 0 && self.backslashes.is_multiple_of(2) {
                self.letter('\\');
            }
            self.letter(letter);
            if self.out.len() > self.most {
                return Err(Over);
            }
        }
        Ok(())
    }

    fn letter(&mut self, letter: char) {
        self.out.push(letter);
        self.backslashes = if letter == '\\' {
            self.backslashes + 1
        } else {
            0
        };
        self.shown |= !letter.is_whitespace();
    }

    /// Writes the prefixes of the line begun.
    fn open_line(&mut self) {
        for prefix in &self.prefixes {
            self.out.push_str(prefix);
        }
        self.fresh = false;
        self.backslashes = 0;
    }

    /// Makes room for one step of writing ([`MOST_STEP`]), the buffer growing as a
    /// `String` does but never to more than its budget and one step hold.
    fn room(&mut self) {
        let needed = self.out.len() + MOST_STEP;
        if needed > self.out.capacity() {
            let grown =
                (self.out.capacity() * 2).clamp(needed, (self.most + MOST_STEP).max(needed));
            self.out.reserve_exact(grown - self.out.len());
        }
    }

    /// Ends the line: a blank one keeps its quotes' `>`. A space in a cell.
    fn newline(&mut self) -> Written {
        if self.cells > 0 {
            return self.markup(" ");
        }
        self.room();
        if self.fresh
            && let Some(last) = self.prefixes.iter().rposition(|prefix| *prefix == QUOTE)
        {
            for prefix in &self.prefixes[..last] {
                self.out.push_str(prefix);
            }
            self.out.push('>');
        }
        self.out.push('\n');
        self.fresh = true;
        self.backslashes = 0;
        if self.out.len() > self.most {
            return Err(Over);
        }
        Ok(())
    }

    /// What keeps two blocks apart: a blank line, or a space in a cell.
    fn between_blocks(&mut self) -> Written {
        if self.cells > 0 {
            return self.markup(" ");
        }
        self.newline()?;
        self.newline()
    }

    /// The blocks of `node`, those that show nothing left out; whether any shows.
    fn blocks(&mut self, node: &Node, depth: usize) -> Result<bool, Over> {
        if depth >= MOST_DEPTH {
            return Ok(false);
        }
        let before = self.shown;
        let mut any = false;
        for child in &node.content {
            let mark = self.mark();
            if any {
                self.between_blocks()?;
            }
            self.shown = false;
            self.block(child, depth + 1)?;
            if self.shown {
                any = true;
            } else {
                self.reset(mark);
            }
        }
        self.shown = before || any;
        Ok(any)
    }

    fn block(&mut self, node: &Node, depth: usize) -> Written {
        match node.kind {
            Kind::Paragraph => self.inlines(node),
            Kind::Heading => {
                self.markup(&"#".repeat(usize::from(node.level)))?;
                self.markup(" ")?;
                self.inlines(node)
            }
            Kind::BulletList | Kind::OrderedList | Kind::TaskList | Kind::DecisionList => {
                self.list(node, depth)
            }
            Kind::CodeBlock => self.code_block(node),
            Kind::Blockquote => self.quote(node, depth, None),
            Kind::Panel => {
                let alert = match &*node.attr {
                    "warning" => "WARNING",
                    "error" => "CAUTION",
                    "success" => "TIP",
                    _ => "NOTE",
                };
                self.quote(node, depth, Some(alert))
            }
            Kind::Expand => self.expand(node, depth),
            Kind::Rule => self.markup("---"),
            Kind::Table => self.table(node, depth),
            Kind::Card => self.card(node),
            Kind::Hidden => Ok(()),
            _ => self.blocks(node, depth).map(drop),
        }
    }

    /// A quote, or a callout of `alert`: each of its lines opens with [`QUOTE`].
    fn quote(&mut self, node: &Node, depth: usize, alert: Option<&str>) -> Written {
        if !self.fresh {
            // The first line is begun already (after a list item's marker).
            self.room();
            self.out.push_str(QUOTE);
        }
        self.prefixes.push(QUOTE);
        if let Some(alert) = alert {
            self.markup(&format!("[!{alert}]"))?;
            let mark = self.mark();
            self.newline()?;
            if !self.blocks(node, depth)? {
                self.reset(mark);
            }
        } else {
            self.blocks(node, depth)?;
        }
        self.prefixes.pop();
        Ok(())
    }

    fn list(&mut self, node: &Node, depth: usize) -> Written {
        for (at, item) in node.content.iter().enumerate() {
            if at > 0 {
                self.newline()?;
            }
            let marker = match (node.kind, item.kind) {
                (Kind::OrderedList, _) => "1. ",
                (_, Kind::TaskItem) if &*item.attr == "DONE" => "- [x] ",
                (_, Kind::TaskItem) => "- [ ] ",
                _ => "- ",
            };
            self.markup(marker)?;
            self.prefixes.push(INDENT);
            // Task and decision items hold text; list items hold blocks.
            if matches!(item.kind, Kind::TaskItem | Kind::DecisionItem) {
                self.inlines(item)?;
            } else {
                self.blocks(item, depth)?;
            }
            self.prefixes.pop();
        }
        Ok(())
    }

    fn code_block(&mut self, node: &Node) -> Written {
        let code: String = node.content.iter().map(|text| &*text.text).collect();
        let code = code.trim_end_matches('\n');
        let language = &*node.attr;
        let fit = language.len() <= 32
            && language.chars().all(|letter| {
                letter.is_ascii_alphanumeric() || matches!(letter, '-' | '+' | '#' | '_')
            });
        let fence = "`".repeat(longest_run(code, '`').max(2) + 1);
        self.markup(&fence)?;
        if fit {
            self.markup(language)?;
        }
        self.newline()?;
        self.markup(code)?;
        self.newline()?;
        self.markup(&fence)
    }

    fn expand(&mut self, node: &Node, depth: usize) -> Written {
        self.markup("<details>\n<summary>")?;
        if node.attr.is_empty() {
            self.markup("…")?;
        } else {
            self.text(&node.attr)?;
        }
        self.markup("</summary>\n\n")?;
        self.blocks(node, depth)?;
        self.markup("\n\n</details>")
    }

    fn card(&mut self, node: &Node) -> Written {
        let url = &*node.attr;
        if !(url.starts_with("https://") || url.starts_with("http://")) {
            return Ok(());
        }
        self.markup("<")?;
        self.markup(&url.replace(['<', '>', ' '], ""))?;
        self.markup(">")
    }

    /// A table: its rows without cells left out, its header row filled out to the widest
    /// row (Markdown fills out the others). One wider than a body holds, or in a cell, is
    /// written as text instead ([`Self::table_as_text`]).
    fn table(&mut self, node: &Node, depth: usize) -> Written {
        let rows = || node.content.iter().filter(|row| !row.content.is_empty());
        let width = rows().map(|row| row.content.len()).max().unwrap_or(0);
        if width == 0 {
            return Ok(());
        }
        if self.cells > 0 || width > usize::from(TABLE_MAX_COLUMNS) {
            return self.table_as_text(node, depth);
        }
        for (at, row) in rows().enumerate() {
            if at > 0 {
                self.newline()?;
            }
            self.markup("|")?;
            for cell in &row.content {
                self.markup(" ")?;
                self.cell(cell, depth)?;
                self.markup(" |")?;
            }
            if at == 0 {
                for _ in row.content.len()..width {
                    self.markup("  |")?;
                }
                self.newline()?;
                self.markup("|")?;
                for _ in 0..width {
                    self.markup(" --- |")?;
                }
            }
        }
        Ok(())
    }

    /// A table as text: each row's cells apart by an escaped `|`, rows apart as blocks
    /// are, and the rows whose cells show nothing left out.
    fn table_as_text(&mut self, node: &Node, depth: usize) -> Written {
        let before = self.shown;
        let mut any = false;
        for row in &node.content {
            let mark = self.mark();
            if any {
                self.between_blocks()?;
            }
            let mut shown = false;
            for (at, cell) in row.content.iter().enumerate() {
                if at > 0 {
                    self.markup(" \\| ")?;
                }
                self.shown = false;
                self.cell(cell, depth)?;
                shown |= self.shown;
            }
            if shown {
                any = true;
            } else {
                self.reset(mark);
            }
        }
        self.shown = before || any;
        Ok(())
    }

    /// The blocks of a cell, on one line.
    fn cell(&mut self, cell: &Node, depth: usize) -> Written {
        self.cells += 1;
        self.blocks(cell, depth + 1)?;
        self.cells -= 1;
        Ok(())
    }

    /// The inline content of `node` (hard breaks within).
    fn inlines(&mut self, node: &Node) -> Written {
        for child in &node.content {
            match child.kind {
                Kind::Text => self.marked_text(child)?,
                Kind::HardBreak if self.cells > 0 => self.markup(" ")?,
                Kind::HardBreak => {
                    self.markup("\\")?;
                    self.newline()?;
                }
                Kind::Mention => {
                    self.text("@")?;
                    self.text(child.attr.trim_start_matches('@'))?;
                }
                Kind::Emoji | Kind::Status => self.text(&child.attr)?,
                Kind::Date => {
                    let day = child
                        .attr
                        .parse::<i64>()
                        .ok()
                        .and_then(|millis| jiff::Timestamp::from_millisecond(millis).ok())
                        .and_then(|at| parse_day(&at.to_string()));
                    if let Some(day) = day {
                        self.markup(&day)?;
                    }
                }
                Kind::InlineCard => self.card(child)?,
                _ => self.inlines(child)?,
            }
        }
        Ok(())
    }

    /// A text node with its marks: code alone, else strong, emphasis and strike around
    /// it, in a link where it has one to an address a body keeps.
    fn marked_text(&mut self, node: &Node) -> Written {
        let text = &*node.text;
        if text.is_empty() {
            return Ok(());
        }
        if node.marks.has(Marks::CODE) {
            let ticks = "`".repeat(text.matches('`').count().min(8) + 1);
            self.markup(&ticks)?;
            self.markup(" ")?;
            self.markup(text)?;
            self.markup(" ")?;
            return self.markup(&ticks);
        }
        let href = &*node.attr;
        let linked = ["https://", "http://", "mailto:"]
            .iter()
            .any(|scheme| href.starts_with(scheme));
        let wraps = WRAPS.iter().filter(|(mark, _)| node.marks.has(*mark));
        if linked {
            self.markup("[")?;
        }
        for (_, wrap) in wraps.clone() {
            self.markup(wrap)?;
        }
        self.text(text)?;
        for (_, wrap) in wraps.rev() {
            self.markup(wrap)?;
        }
        if linked {
            self.markup("](<")?;
            self.markup(&href.replace(['<', '>', ' '], ""))?;
            self.markup(">)")?;
        }
        Ok(())
    }
}
