//! Jira's wiki markup (what Jira Server and the CSV export write a description and a
//! comment in) as Markdown: headings `h1.`–`h6.`, `{code}` and `{noformat}` as fenced
//! code, `{quote}` and `bq.` as quotes, `{panel}`, `{info}`, `{note}`, `{warning}`
//! and `{tip}` as callouts, lists of `*`, `#` and `-`, tables of `||` and `|`, `----`,
//! links `[label|url]`, mentions `[~name]`, `{{monospace}}`, and `*strong*`,
//! `_emphasis_`, `-deleted-` and `??citation??`. Every other letter is text.
//!
//! What it costs is held to the markup's length: tags that follow one another on a line
//! are read in a loop, a panel's tag closes the panel of its name however deep it is (as
//! Jira reads it, so at most one of each is open), each closer of a line is looked for
//! from one place on at most once, and Markdown is held to [`markdown_bound`] of the
//! markup as it is written, line by line and within a code block, past which it is given
//! up for the markup as plain text.

use super::Deadline;
use super::text::{longest_run, markdown_bound, plain_markdown};

mod marks;

use marks::inline;

/// How many lines are read between two looks at the deadline.
const LINES_PER_LOOK: usize = 1024;

/// The callout each of Jira's panels is, by the alert it is written as.
const PANELS: [(&str, &str); 6] = [
    ("info", "NOTE"),
    ("note", "WARNING"),
    ("warning", "CAUTION"),
    ("tip", "TIP"),
    ("panel", "NOTE"),
    ("quote", ""),
];

/// `markup` as Markdown. Once `deadline` passes, what is left is not read: the caller
/// refuses the import then.
pub(crate) fn jira_to_markdown(markup: &str, deadline: Deadline) -> String {
    let mut writer = Writer {
        most: markdown_bound(markup.len()),
        ..Writer::default()
    };
    for (at, line) in markup.lines().enumerate() {
        if at % LINES_PER_LOOK == 0 && deadline.passed() {
            break;
        }
        writer.line(line);
        if writer.over() {
            break;
        }
    }
    // The writer is gone before the plain text is written.
    writer.finish().unwrap_or_else(|| plain_markdown(markup))
}

#[derive(Default)]
struct Writer {
    /// The Markdown written, a line feed after each line.
    out: String,
    /// The most bytes of it: past them, nothing more is written.
    most: usize,
    /// The code block open: its text (a line feed after each line) and its language.
    code: Option<(String, String)>,
    /// The bytes the open code block will be written as, prefixes included, counted as its
    /// lines are read: one that would pass the bound is given up before it is written.
    code_cost: usize,
    /// The panels open, innermost last; no name twice.
    panels: Vec<&'static str>,
    in_table: bool,
}

impl Writer {
    /// Whether the Markdown passed its bound: what is written is given up.
    const fn over(&self) -> bool {
        self.out.len().saturating_add(self.code_cost) > self.most
    }

    fn push(&mut self, line: &str) {
        if self.over() {
            return;
        }
        // The buffer grows as a `String` does, but never to more than its bound and a line.
        let needed = self.out.len() + 2 * self.panels.len() + line.len() + 1;
        if needed > self.out.capacity() {
            let grown = (self.out.capacity() * 2).clamp(needed, self.most.max(needed));
            self.out.reserve_exact(grown - self.out.len());
        }
        for _ in &self.panels {
            self.out.push_str("> ");
        }
        self.out.push_str(line);
        self.out.push('\n');
    }

    /// One line of markup: the code it is part of (and what follows the tag that closes
    /// it), or its tags that open code or open or close panels one after another, and
    /// then its text.
    fn line(&mut self, line: &str) {
        let mut rest = line;
        loop {
            if let Some((text, _)) = &mut self.code {
                self.code_cost += 2 * self.panels.len() + rest.len() + 1;
                if self.out.len().saturating_add(self.code_cost) > self.most {
                    return;
                }
                let Some((end, tag)) = code_closer(rest) else {
                    text.push_str(rest);
                    text.push('\n');
                    return;
                };
                text.push_str(&rest[..end]);
                text.push('\n');
                self.close_code();
                rest = &rest[end + tag.len()..];
                if rest.trim().is_empty() {
                    return;
                }
                continue;
            }
            let trimmed = rest.trim();
            let after = if let Some(language) = code_opener(trimmed) {
                self.end_table();
                self.code = Some((String::new(), language));
                &trimmed[trimmed.find('}').map_or(trimmed.len(), |at| at + 1)..]
            } else if let Some((panel, after)) = panel_tag(trimmed) {
                self.end_table();
                self.panel(panel);
                after
            } else {
                self.text_line(trimmed);
                return;
            };
            if after.trim().is_empty() {
                return;
            }
            rest = after;
        }
    }

    /// Closes the panel `name` (with those open in it) where one is open, else opens it,
    /// as the callout `alert` if it is one.
    fn panel(&mut self, (name, alert): (&'static str, &'static str)) {
        if let Some(at) = self.panels.iter().rposition(|open| *open == name) {
            self.panels.truncate(at);
            self.out.push('\n');
            return;
        }
        self.push("");
        self.panels.push(name);
        if !alert.is_empty() {
            self.push(&format!("[!{alert}]"));
        }
    }

    fn text_line(&mut self, trimmed: &str) {
        if trimmed.starts_with('|') {
            self.table_row(trimmed);
            return;
        }
        self.end_table();
        if trimmed.is_empty() {
            self.push("");
        } else if trimmed.len() >= 4 && trimmed.bytes().all(|byte| byte == b'-') {
            self.push("");
            self.push("---");
            self.push("");
        } else if let Some((level, rest)) = heading(trimmed) {
            self.push(&format!("{} {}", "#".repeat(level), inline(rest.trim(), 0)));
        } else if let Some(rest) = trimmed.strip_prefix("bq. ") {
            self.push(&format!("> {}", inline(rest.trim(), 0)));
        } else if let Some((depth, ordered, rest)) = list_item(trimmed) {
            let indent = "    ".repeat(depth - 1);
            let marker = if ordered { "1." } else { "-" };
            self.push(&format!("{indent}{marker} {}", inline(rest.trim(), 0)));
        } else {
            // A line of Jira's is a line of its own: two spaces break it in Markdown.
            self.push(&format!("{}  ", inline(trimmed, 0)));
        }
    }

    fn table_row(&mut self, trimmed: &str) {
        let header = trimmed.starts_with("||");
        let separator = if header { "||" } else { "|" };
        let cells: Vec<String> = split_cells(trimmed, separator)
            .into_iter()
            .map(|cell| inline(cell.trim(), 0).replace('|', "\\|"))
            .collect();
        if !self.in_table {
            self.push("");
        }
        self.push(&format!("| {} |", cells.join(" | ")));
        if !self.in_table {
            self.push(&format!("|{}", " --- |".repeat(cells.len().max(1))));
            self.in_table = true;
        }
    }

    fn end_table(&mut self) {
        if self.in_table {
            self.in_table = false;
            self.push("");
        }
    }

    fn close_code(&mut self) {
        if self.over() {
            return;
        }
        let Some((text, language)) = self.code.take() else {
            return;
        };
        self.code_cost = 0;
        let body = text.strip_suffix('\n').unwrap_or(&text);
        let fence = "`".repeat(longest_run(body, '`').max(2) + 1);
        self.push("");
        self.push(&format!("{fence}{language}"));
        for line in body.lines() {
            if self.over() {
                return;
            }
            self.push(line);
        }
        self.push(&fence);
        self.push("");
    }

    /// The Markdown, trimmed where it is: `None` where it passed its bound.
    fn finish(mut self) -> Option<String> {
        self.close_code();
        if self.over() {
            return None;
        }
        let end = self.out.trim_end().len();
        self.out.truncate(end);
        let start = self.out.len() - self.out.trim_start().len();
        self.out.drain(..start);
        Some(self.out)
    }
}

/// Where the first tag that closes a code block (`{code}` or `{noformat}`) is in
/// `text`, and which it is.
fn code_closer(text: &str) -> Option<(usize, &'static str)> {
    ["{code}", "{noformat}"]
        .into_iter()
        .filter_map(|tag| Some((text.find(tag)?, tag)))
        .min_by_key(|(at, _)| *at)
}

/// The language of a line that opens `{code}`, `{code:java}`, `{code:language=java}` or
/// `{noformat}`: `""` for none.
fn code_opener(trimmed: &str) -> Option<String> {
    let rest = trimmed
        .strip_prefix("{code")
        .or_else(|| trimmed.strip_prefix("{noformat"))?;
    let (options, _) = rest.split_once('}')?;
    let options = options.strip_prefix(':').unwrap_or(options);
    let language = options
        .split('|')
        .find_map(|option| match option.split_once('=') {
            Some(("language", value)) => Some(value),
            Some(_) => None,
            None => Some(option),
        })
        .unwrap_or("");
    let language = language.trim();
    let fit = language.len() <= 32
        && language.chars().all(|letter| {
            letter.is_ascii_alphanumeric() || matches!(letter, '-' | '+' | '#' | '_')
        });
    Some(if fit { language } else { "" }.to_owned())
}

/// The panel a line opens or closes, with its alert, and what follows its tag.
fn panel_tag(trimmed: &str) -> Option<((&'static str, &'static str), &str)> {
    let rest = trimmed.strip_prefix('{')?;
    let panel = PANELS.iter().find(|(name, _)| {
        rest.strip_prefix(name)
            .is_some_and(|after| after.starts_with([':', '}']))
    })?;
    let end = trimmed.find('}')?;
    Some((*panel, &trimmed[end + 1..]))
}

/// The level of a heading `h1.` to `h6.`, and its text.
fn heading(trimmed: &str) -> Option<(usize, &str)> {
    let [b'h', level @ b'1'..=b'6', b'.', ..] = trimmed.as_bytes() else {
        return None;
    };
    Some((usize::from(level - b'0'), &trimmed[3..]))
}

/// A list item: how deep, whether numbered, and its text.
fn list_item(trimmed: &str) -> Option<(usize, bool, &str)> {
    let markers = trimmed
        .bytes()
        .take_while(|byte| matches!(byte, b'*' | b'#' | b'-'))
        .count();
    let rest = &trimmed[markers..];
    if markers == 0 || markers > 6 || !rest.starts_with(' ') {
        return None;
    }
    let ordered = trimmed.as_bytes()[markers - 1] == b'#';
    Some((markers, ordered, rest))
}

/// The cells of a table row, split at `separator` outside `[…]` and `{…}`.
fn split_cells<'a>(row: &'a str, separator: &str) -> Vec<&'a str> {
    let mut cells = Vec::new();
    let mut depth = 0_i32;
    let mut start = 0;
    let mut at = 0;
    while at < row.len() {
        let rest = &row[at..];
        if depth == 0 && rest.starts_with(separator) {
            cells.push(&row[start..at]);
            at += separator.len();
            start = at;
            continue;
        }
        let letter = rest.chars().next().unwrap_or(' ');
        match letter {
            '[' | '{' => depth += 1,
            ']' | '}' => depth = (depth - 1).max(0),
            _ => {}
        }
        at += letter.len_utf8();
    }
    cells.push(&row[start..]);
    // The row opens and closes with its separator: what is before and after is no cell.
    let first_blank = cells.first().is_some_and(|cell| cell.trim().is_empty());
    let last_blank = cells.len() > 1 && cells.last().is_some_and(|cell| cell.trim().is_empty());
    let end = cells.len() - usize::from(last_blank);
    cells[usize::from(first_blank)..end.max(usize::from(first_blank))].to_vec()
}
