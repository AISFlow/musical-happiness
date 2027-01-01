//! The text that runs on in a line: its emphasis, its code, its links and its images,
//! written into a [`Line`] as its [`Context`] says.

use super::super::dom::Kind;
use super::format::{Line, code_span, collapse};
use super::{UNSHOWN, Writer, destination, is_hidden};

impl Writer<'_> {
    /// The text of the node at `index` on one line, hard breaks as spaces, written where
    /// `within` says.
    pub(super) fn line(&self, index: usize, within: Context, limit: usize) -> String {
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
    pub(super) fn inline(&self, index: usize, line: &mut Line, context: Context) {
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
}

/// How text is written where it is.
#[derive(Debug, Clone, Copy)]
pub(super) struct Context {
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
