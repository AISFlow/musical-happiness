//! A body for Overleaf: its Markdown, as fvoci writes it, read again and written as LaTeX
//! in which every run of the text is escaped ([`latex`]), so that nothing a member wrote
//! reaches TeX as TeX: not a `%` that would comment a citation out, not an `&` or a `#`
//! that would stop the build, not an `\input` or a `\write18` that would run on the
//! compile of whoever downloads it. What is TeX in the page is what this module writes:
//! the sectioning, lists, quotes, code, tables and emphasis of the Markdown, and the
//! `\cite` of each citation group, whose placeholder only the server writes.
//!
//! Formulas, references and mentions are written as the text they are; a link is its
//! text with its address after it; an image is its description and its address.
//!
//! What TeX would stop at is written otherwise: a list or a quote nested deeper than
//! LaTeX nests them is written as paragraphs, and a line longer than TeX reads is broken.

use fvoci_model::paper::export::latex;
use pulldown_cmark::{Event, HeadingLevel, Options, Parser, Tag, TagEnd};

/// What a placeholder's mark is written as: the `\cite` of its group, or `None` for a mark
/// that names no group, whose text is then written as text.
pub(super) type CiteOf<'a> = &'a dyn Fn(&str) -> Option<String>;

/// `markdown` in LaTeX: its blocks as LaTeX's, its text escaped, and each placeholder of a
/// citation group (`\u{E000}mark\u{E001}`) as `cite_of` writes its mark.
pub(super) fn markdown_to_latex(markdown: &str, cite_of: CiteOf<'_>) -> String {
    let options =
        Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
    let mut writer = Writer {
        out: String::with_capacity(markdown.len() + markdown.len() / 4),
        text: String::new(),
        inside: Inside::Text,
        links: Vec::new(),
        cells: 0,
        nested: Vec::new(),
        cite_of,
    };
    let mut events: Vec<Event<'_>> = Parser::new_ext(markdown, options).collect();
    read_tags(&mut events);
    for event in events {
        writer.event(event);
    }
    writer.flush();
    wrapped(&writer.out)
}

/// Reads as a mark each pair of the tags the Markdown of a body has one between where its
/// signs would not be read (`body_markdown/write/marks.rs`).
///
/// Only a pair in one block is read: what a member wrote as a formula is in the Markdown as
/// it is, and a tag in it without its other would leave a brace open to the end of the page.
fn read_tags(events: &mut [Event<'_>]) {
    let mut open: Vec<(usize, TagEnd)> = Vec::new();
    for at in 0..events.len() {
        let (opens, mark) = match &events[at] {
            Event::InlineHtml(html) => match html.as_ref() {
                "<strong>" => (true, TagEnd::Strong),
                "</strong>" => (false, TagEnd::Strong),
                "<em>" => (true, TagEnd::Emphasis),
                "</em>" => (false, TagEnd::Emphasis),
                "<del>" => (true, TagEnd::Strikethrough),
                "</del>" => (false, TagEnd::Strikethrough),
                _ => continue,
            },
            Event::End(
                TagEnd::Paragraph | TagEnd::Heading(_) | TagEnd::TableCell | TagEnd::Item,
            )
            | Event::Start(Tag::List(_) | Tag::BlockQuote(_) | Tag::CodeBlock(_)) => {
                open.clear();
                continue;
            }
            _ => continue,
        };
        if opens {
            open.push((at, mark));
        } else if let Some((opened, _)) = open.pop_if(|(_, opened)| *opened == mark) {
            events[opened] = Event::Start(match mark {
                TagEnd::Strong => Tag::Strong,
                TagEnd::Emphasis => Tag::Emphasis,
                _ => Tag::Strikethrough,
            });
            events[at] = Event::End(mark);
        }
    }
}

/// How long a line of the page grows before it is broken. TeX reads a line whole, into a
/// buffer of 200,000 bytes in TeX Live, and a paragraph's text may be one line.
const LINE_BREAK_AFTER: usize = 1_000;

/// `tex` with each line longer than [`LINE_BREAK_AFTER`] bytes broken by a `%` and a new
/// line, which TeX reads as nothing: after a space where one comes, and past twice the
/// length between any two characters of no command, never before a space (TeX skips the
/// spaces that begin a line).
fn wrapped(tex: &str) -> String {
    let mut out = String::with_capacity(tex.len() + tex.len() / LINE_BREAK_AFTER * 2);
    let mut line = 0_usize;
    let mut previous = '\n';
    // Whether `previous` is a letter of the name of a command.
    let mut in_name = false;
    for ch in tex.chars() {
        if ch == '\n' {
            line = 0;
        } else {
            let breakable = previous != '\\' && !in_name && ch != ' ';
            let due = (line >= LINE_BREAK_AFTER && previous == ' ') || line >= 2 * LINE_BREAK_AFTER;
            if breakable && due {
                out.push_str("%\n");
                line = 0;
            }
            line += ch.len_utf8();
        }
        in_name = (previous == '\\' || in_name) && ch.is_ascii_alphabetic();
        out.push(ch);
        previous = ch;
    }
    out
}

/// A list or a quote open, as it is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Nested {
    Itemize,
    Enumerate,
    Quote,
    /// One nested past what LaTeX takes, written as paragraphs.
    Paragraphs,
}

/// How many lists and quotes LaTeX nests, and how many lists of one kind.
const NESTED_MAX: usize = 6;
const LISTS_OF_A_KIND_MAX: usize = 4;

/// Where the writer is: where a line may be broken, and how the text is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Inside {
    /// Running text, a list or a quote.
    Text,
    /// A heading or a cell of a table, where no line is broken.
    Line,
    /// A block of code, written line by line in a typewriter face.
    Code,
}

struct Writer<'c> {
    out: String,
    /// Text read and not yet written: one run, however the parser cut it.
    text: String,
    inside: Inside,
    /// The addresses of the links and images open, written after their text.
    links: Vec<String>,
    /// The cells of the row being written.
    cells: usize,
    /// The lists and quotes open, the innermost last.
    nested: Vec<Nested>,
    cite_of: CiteOf<'c>,
}

impl Writer<'_> {
    fn event(&mut self, event: Event<'_>) {
        match event {
            Event::Text(text)
            | Event::Html(text)
            | Event::InlineHtml(text)
            | Event::InlineMath(text)
            | Event::DisplayMath(text)
            | Event::FootnoteReference(text) => self.text.push_str(&text),
            Event::Code(code) => {
                self.flush();
                self.out.push_str("\\texttt{");
                self.out.push_str(&escaped(&code));
                self.out.push('}');
            }
            // A new line where the text has one, so that a paragraph is not one line.
            Event::SoftBreak => self.text.push(if self.inside == Inside::Line {
                ' '
            } else {
                '\n'
            }),
            Event::HardBreak => {
                self.flush();
                let line = if self.inside == Inside::Text {
                    "\\newline\n"
                } else {
                    " "
                };
                self.out.push_str(line);
            }
            Event::Rule => {
                self.flush();
                self.out
                    .push_str("\\par\\noindent\\rule{\\linewidth}{0.4pt}\\par\n\n");
            }
            Event::TaskListMarker(done) => self.text.push_str(if done { "[x] " } else { "[ ] " }),
            Event::Start(tag) => {
                self.flush();
                self.start(tag);
            }
            Event::End(tag) => {
                self.flush();
                self.end(tag);
            }
        }
    }

    fn start(&mut self, tag: Tag<'_>) {
        let opening = match tag {
            Tag::Heading { level, .. } => {
                self.inside = Inside::Line;
                match level {
                    HeadingLevel::H1 => "\\section*{",
                    HeadingLevel::H2 => "\\subsection*{",
                    HeadingLevel::H3 => "\\subsubsection*{",
                    _ => "\\paragraph*{",
                }
            }
            Tag::BlockQuote(_) => self.open(Nested::Quote),
            Tag::CodeBlock(_) => {
                self.inside = Inside::Code;
                "\\begin{flushleft}\\ttfamily\n"
            }
            Tag::List(None) => self.open(Nested::Itemize),
            Tag::List(Some(_)) => self.open(Nested::Enumerate),
            Tag::Item if self.nested.last() == Some(&Nested::Paragraphs) => "\\par\\noindent -- ",
            // `\relax` ends the command: an item that begins with `[` is no argument of it.
            Tag::Item => "\\item\\relax ",
            Tag::Emphasis => "\\emph{",
            Tag::Strong => "\\textbf{",
            Tag::Strikethrough => "\\sout{",
            Tag::Link { dest_url, .. } | Tag::Image { dest_url, .. } => {
                self.links.push(dest_url.into_string());
                ""
            }
            Tag::Table(aligns) => {
                self.out.push_str("\\begin{tabular}{");
                self.out.push_str(&"|l".repeat(aligns.len().max(1)));
                "|}\n\\hline\n"
            }
            Tag::TableHead | Tag::TableRow => {
                self.cells = 0;
                ""
            }
            Tag::TableCell => {
                self.inside = Inside::Line;
                self.cells += 1;
                if self.cells > 1 { " & " } else { "" }
            }
            _ => "",
        };
        self.out.push_str(opening);
    }

    fn end(&mut self, tag: TagEnd) {
        let closing = match tag {
            TagEnd::Paragraph | TagEnd::HtmlBlock => "\n\n",
            TagEnd::Heading(_) => {
                self.inside = Inside::Text;
                "}\n\n"
            }
            TagEnd::BlockQuote(_) | TagEnd::List(_) => self.close(),
            TagEnd::CodeBlock => {
                self.inside = Inside::Text;
                "\\end{flushleft}\n\n"
            }
            TagEnd::Item => "\n",
            TagEnd::Emphasis | TagEnd::Strong | TagEnd::Strikethrough => "}",
            TagEnd::Link | TagEnd::Image => {
                if let Some(url) = self.links.pop().filter(|url| !url.is_empty()) {
                    self.out.push_str(" (\\texttt{");
                    self.out.push_str(&escaped(&url));
                    self.out.push_str("})");
                }
                ""
            }
            // A row ends before the rule under it, never before a `[`.
            TagEnd::TableHead | TagEnd::TableRow => "\\\\\n\\hline\n",
            TagEnd::TableCell => {
                self.inside = Inside::Text;
                ""
            }
            TagEnd::Table => "\\end{tabular}\n\n",
            _ => "",
        };
        self.out.push_str(closing);
    }

    /// Opens a list or a quote of `kind`: as LaTeX's environment where LaTeX nests one so
    /// deep, as paragraphs past that.
    fn open(&mut self, kind: Nested) -> &'static str {
        let written = |of: Nested| self.nested.iter().filter(|each| **each == of).count();
        let deep = self.nested.len() - written(Nested::Paragraphs);
        let fits =
            deep < NESTED_MAX && (kind == Nested::Quote || written(kind) < LISTS_OF_A_KIND_MAX);
        let kind = if fits { kind } else { Nested::Paragraphs };
        self.nested.push(kind);
        match kind {
            Nested::Itemize => "\\begin{itemize}\n",
            Nested::Enumerate => "\\begin{enumerate}\n",
            Nested::Quote => "\\begin{quote}\n",
            Nested::Paragraphs => "\\par\n",
        }
    }

    /// Closes the innermost list or quote as it was opened.
    fn close(&mut self) -> &'static str {
        match self.nested.pop() {
            Some(Nested::Itemize) => "\\end{itemize}\n\n",
            Some(Nested::Enumerate) => "\\end{enumerate}\n\n",
            Some(Nested::Quote) => "\\end{quote}\n\n",
            Some(Nested::Paragraphs) | None => "\n\n",
        }
    }

    /// Writes the text read: escaped, its citations as their `\cite`, a block of code line
    /// by line.
    fn flush(&mut self) {
        if self.text.is_empty() {
            return;
        }
        let text = std::mem::take(&mut self.text);
        let written = self.cited(&text);
        if self.inside != Inside::Code {
            self.out.push_str(&written);
            return;
        }
        let lines = written.strip_suffix('\n').unwrap_or(&written);
        for line in lines.split('\n') {
            // `\mbox{}` leaves no line to end before the first, nor between two in a row.
            self.out.push_str("\\mbox{}");
            self.out.push_str(&line.replace(' ', "~"));
            self.out.push_str("\\newline\n");
        }
    }

    /// `text` escaped, each placeholder in it as `cite_of` writes its mark.
    fn cited(&self, text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        let mut pieces = text.split('\u{E000}');
        out.push_str(&escaped(pieces.next().unwrap_or_default()));
        for piece in pieces {
            let cite = piece
                .split_once('\u{E001}')
                .and_then(|(mark, rest)| Some(((self.cite_of)(mark)?, rest)));
            if let Some((cite, rest)) = cite {
                out.push_str(&cite);
                out.push_str(&escaped(rest));
            } else {
                // Not the server's: the marks are written as the spaces they are drawn as.
                out.push(' ');
                out.push_str(&escaped(piece));
            }
        }
        out
    }
}

/// `text` escaped for LaTeX, its control characters (a line break of a block of code
/// aside) and the marks of a placeholder as spaces: TeX takes no control character in a
/// line, and nothing but the server writes a citation.
pub(super) fn escaped(text: &str) -> String {
    let plain: String = text
        .chars()
        .map(|ch| {
            let control = ch.is_control() && ch != '\n';
            if control || matches!(ch, '\u{E000}' | '\u{E001}') {
                ' '
            } else {
                ch
            }
        })
        .collect();
    latex(&plain)
}

#[cfg(test)]
mod tests;
