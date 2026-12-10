//! Writing Markdown that reads back as what was meant: text escaped, code fenced longer
//! than any run of backticks in it, and destinations that hold no space or parenthesis.

use std::borrow::Cow;

/// The ASCII letters Markdown (`CommonMark` with GitHub's tables, strikethrough and task
/// lists, and `[[wikilinks]]`) may read as markup, each written after a `\`.
const MARKUP: &[char] = &[
    '\\', '`', '*', '_', '[', ']', '<', '>', '#', '+', '-', '!', '|', '~', '&', '(', ')', '{', '}',
    '=', '$', '.',
];

/// Pushes `text` onto `out`, a `\` before every letter that Markdown may read as markup.
pub(super) fn escape_into(out: &mut String, text: &str) {
    out.reserve(text.len());
    for c in text.chars() {
        if MARKUP.contains(&c) {
            out.push('\\');
        }
        out.push(c);
    }
}

/// `text`, escaped as [`escape_into`] escapes it.
pub(super) fn escaped(text: &str) -> String {
    let mut out = String::new();
    escape_into(&mut out, text);
    out
}

/// The plain text of a note (a Keep note, a `.txt`) as Markdown: its lines as they were,
/// a blank line between paragraphs, every letter escaped. Each line is written as it is
/// read, so a text of many short lines costs no more than one of few.
pub(super) fn plain_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + text.len() / 8);
    let text = if text.contains('\r') {
        Cow::Owned(text.replace("\r\n", "\n"))
    } else {
        Cow::Borrowed(text)
    };
    for paragraph in text.split("\n\n") {
        let lines = paragraph.lines().map(str::trim_end);
        for (index, line) in lines.filter(|line| !line.is_empty()).enumerate() {
            if index > 0 {
                // A line break of the note is a line break of the paragraph.
                out.push_str("\\\n");
            } else if !out.is_empty() {
                out.push_str("\n\n");
            }
            escape_into(&mut out, line);
        }
    }
    out
}

/// `text` as a code span, its backticks fenced by more of them.
pub(super) fn code_span(text: &str) -> String {
    let fence = "`".repeat(longest_run(text, '`') + 1);
    let pad = if text.starts_with('`') || text.ends_with('`') {
        " "
    } else {
        ""
    };
    format!("{fence}{pad}{text}{pad}{fence}")
}

/// `text` as a fenced code block, its fence longer than any run of backticks in it.
pub(super) fn code_block(text: &str) -> String {
    let fence = "`".repeat(longest_run(text, '`').max(2) + 1);
    format!("{fence}\n{}\n{fence}", text.trim_end_matches('\n'))
}

/// What a destination is: a path of the export, written as its file is named, or an
/// address (a URL, or a path already percent-encoded as HTML writes it).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Destination {
    Path,
    Address,
}

/// `raw` as the destination of a Markdown link or image: no space, parenthesis, angle
/// bracket or line break left in it. A [`Destination::Path`] has its `%`, `#` and `?`
/// encoded as well, so that the import reads back the name as it was.
pub(super) fn destination(raw: &str, kind: Destination) -> String {
    let local = kind == Destination::Path;
    let mut out = String::with_capacity(raw.len());
    for c in raw.chars() {
        match c {
            ' ' => out.push_str("%20"),
            '(' => out.push_str("%28"),
            ')' => out.push_str("%29"),
            '<' => out.push_str("%3C"),
            '>' => out.push_str("%3E"),
            '%' if local => out.push_str("%25"),
            '#' if local => out.push_str("%23"),
            '?' if local => out.push_str("%3F"),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

fn longest_run(text: &str, of: char) -> usize {
    let mut longest = 0;
    let mut run = 0;
    for c in text.chars() {
        if c == of {
            run += 1;
            longest = longest.max(run);
        } else {
            run = 0;
        }
    }
    longest
}
