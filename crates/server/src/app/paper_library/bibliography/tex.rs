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
        cite_of,
    };
    for event in Parser::new_ext(markdown, options) {
        writer.event(event);
    }
    writer.flush();
    writer.out
}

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
            Event::SoftBreak => self.text.push(if self.inside == Inside::Code {
                '\n'
            } else {
                ' '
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
            Tag::BlockQuote(_) => "\\begin{quote}\n",
            Tag::CodeBlock(_) => {
                self.inside = Inside::Code;
                "\\begin{flushleft}\\ttfamily\n"
            }
            Tag::List(None) => "\\begin{itemize}\n",
            Tag::List(Some(_)) => "\\begin{enumerate}\n",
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
            TagEnd::BlockQuote(_) => "\\end{quote}\n\n",
            TagEnd::CodeBlock => {
                self.inside = Inside::Text;
                "\\end{flushleft}\n\n"
            }
            TagEnd::List(true) => "\\end{enumerate}\n\n",
            TagEnd::List(false) => "\\end{itemize}\n\n",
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
fn escaped(text: &str) -> String {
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
