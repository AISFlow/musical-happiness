//! Line, code-block and prefixed-block formatting for [`super::render`].

/// A paragraph being written: its spaces collapsed, its letters escaped, bounded to `limit`.
#[derive(Debug)]
pub(super) struct Line {
    text: String,
    chars: usize,
    limit: usize,
    space: bool,
}

impl Line {
    pub(super) fn limited(limit: usize) -> Self {
        Self {
            text: String::new(),
            chars: 0,
            limit,
            space: false,
        }
    }

    pub(super) fn full(&self) -> bool {
        self.chars >= self.limit
    }

    pub(super) fn remaining(&self) -> usize {
        self.limit.saturating_sub(self.chars)
    }

    pub(super) fn into_text(self) -> String {
        self.text
    }

    pub(super) fn text(&mut self, text: &str) {
        for c in text.chars() {
            if self.full() {
                break;
            }
            if c.is_whitespace() || c.is_control() {
                self.space();
                continue;
            }
            self.start();
            if is_markup(c) {
                self.text.push('\\');
                self.chars += 1;
            }
            self.text.push(c);
            self.chars += 1;
        }
    }

    /// Markdown written by the writer, not by the page.
    pub(super) fn markup(&mut self, markup: &str) {
        if self.full() {
            return;
        }
        self.start();
        self.text.push_str(markup);
        self.chars = self.chars.saturating_add(markup.chars().count());
    }

    pub(super) fn space(&mut self) {
        self.space = !self.text.is_empty() && !self.text.ends_with('\n');
    }

    fn start(&mut self) {
        if std::mem::take(&mut self.space) && !self.full() {
            self.text.push(' ');
            self.chars += 1;
        }
    }

    /// Ends the paragraph, returning its text if non-empty.
    pub(super) fn end(&mut self) -> Option<String> {
        let owned = std::mem::take(&mut self.text);
        self.chars = 0;
        self.space = false;
        // Strip trailing spaces and hard breaks (`\\\n`) without stripping literal `\\`.
        let mut text = owned.as_str();
        loop {
            let trimmed = text.trim_end_matches(' ');
            if let Some(before) = trimmed.strip_suffix("\\\n") {
                text = before;
            } else {
                text = trimmed;
                break;
            }
        }
        (!text.is_empty()).then(|| {
            text.lines()
                .map(guard_line_start)
                .collect::<Vec<_>>()
                .join("\n")
        })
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
pub(super) fn collapse(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The longest run of backticks in `text`.
fn longest_backticks(text: &str) -> usize {
    text.split(|c| c != '`').map(str::len).max().unwrap_or(0)
}

/// `text` as a code span: in more backticks than any run of them in it.
pub(super) fn code_span(text: &str) -> String {
    let fence = "`".repeat(longest_backticks(text) + 1);
    let pad = if text.starts_with('`') || text.ends_with('`') {
        " "
    } else {
        ""
    };
    format!("{fence}{pad}{text}{pad}{fence}")
}

/// `text` as a fenced code block, its fence longer than any run of backticks in it.
pub(super) fn code_block(text: &str) -> Option<String> {
    let text = text.trim_matches('\n');
    if text.trim().is_empty() {
        return None;
    }
    let text: String = text
        .chars()
        .filter(|c| *c == '\n' || *c == '\t' || !c.is_control())
        .collect();
    let fence = "`".repeat(longest_backticks(&text).max(2) + 1);
    Some(format!("{fence}\n{text}\n{fence}"))
}

/// `blocks` joined with blank lines, with `first` before the first line and `rest` before
/// every following non-empty line, stopping once `limit` characters are written.
pub(super) fn prefixed(
    blocks: &[String],
    first: &str,
    rest: &str,
    limit: usize,
) -> (String, usize) {
    let mut out = String::new();
    let mut chars = 0;
    let mut first_line = true;
    let rest_empty = rest.trim_end();
    let push = |text: &str, out: &mut String, chars: &mut usize| -> bool {
        for c in text.chars() {
            if *chars >= limit {
                return false;
            }
            out.push(c);
            *chars += 1;
        }
        true
    };
    for (index, block) in blocks.iter().enumerate() {
        if index > 0
            && (!push("\n", &mut out, &mut chars)
                || !push(rest_empty, &mut out, &mut chars)
                || !push("\n", &mut out, &mut chars))
        {
            break;
        }
        for (line_idx, line) in block.split('\n').enumerate() {
            if line_idx > 0 && !push("\n", &mut out, &mut chars) {
                return (out, chars);
            }
            let prefix = if first_line {
                first_line = false;
                first
            } else if line.is_empty() {
                rest_empty
            } else {
                rest
            };
            if !push(prefix, &mut out, &mut chars) || !push(line, &mut out, &mut chars) {
                return (out, chars);
            }
        }
    }
    (out, chars)
}
