//! RFC 5545 content lines of an `.ics` file: unfolded one at a time as the parser asks for
//! them (Section 3.1), split into name, parameters and value, and `TEXT` unescaped.

use std::borrow::Cow;
use std::iter::Peekable;
use std::str::Split;

use crate::error::AppError;

/// Hard ceiling on a single unfolded RFC 5545 logical content line (`1 MiB`).
const MAX_UNFOLDED_LINE_BYTES: usize = 1024 * 1024;

/// The logical lines of `text`, `CRLF` or `LF` ended, each continuation line (one that
/// begins with a space or a tab) joined to the line before it. A line that is not folded
/// is borrowed from `text`: only a folded one is copied, so reading a file holds one
/// logical line at a time, whatever its count of lines.
pub(super) struct UnfoldedLines<'src> {
    physical: Peekable<Split<'src, char>>,
}

impl<'src> UnfoldedLines<'src> {
    pub(super) fn new(text: &'src str) -> Self {
        Self {
            physical: text.split('\n').peekable(),
        }
    }
}

impl<'src> Iterator for UnfoldedLines<'src> {
    type Item = Result<Cow<'src, str>, AppError>;

    fn next(&mut self) -> Option<Self::Item> {
        let first = without_cr(self.physical.next()?);
        if first.len() > MAX_UNFOLDED_LINE_BYTES {
            return Some(Err(AppError::bad_request(
                "iCalendar content line exceeds 1 MiB limit",
            )));
        }
        let mut line = Cow::Borrowed(first);
        while let Some(rest) = self
            .physical
            .peek()
            .and_then(|next| without_cr(next).strip_prefix([' ', '\t']))
        {
            if line.len().saturating_add(rest.len()) > MAX_UNFOLDED_LINE_BYTES {
                return Some(Err(AppError::bad_request(
                    "unfolded iCalendar line exceeds 1 MiB limit",
                )));
            }
            line.to_mut().push_str(rest);
            self.physical.next();
        }
        Some(Ok(line))
    }
}

fn without_cr(line: &str) -> &str {
    line.strip_suffix('\r').unwrap_or(line)
}

type IcsParams = Vec<(String, String)>;
type SplitContentLine<'a> = (&'a str, IcsParams, &'a str);

/// Splits a content line at its first colon outside quotes: its name, its parameters and
/// its value.
pub(super) fn split_content_line(line: &str) -> Option<SplitContentLine<'_>> {
    let mut in_quotes = false;
    let colon = line.bytes().position(|b| {
        if b == b'"' {
            in_quotes = !in_quotes;
        }
        b == b':' && !in_quotes
    })?;
    let (head, rest) = line.split_at(colon);
    let segments = split_outside_quotes(head, b';');
    let name = segments.first().copied()?.trim();
    if name.is_empty() {
        return None;
    }
    let params = segments[1..]
        .iter()
        .filter_map(|seg| seg.split_once('='))
        .map(|(k, v)| (k.trim().to_owned(), v.trim().trim_matches('"').to_owned()))
        .collect();
    Some((name, params, &rest[1..]))
}

fn split_outside_quotes(input: &str, sep: u8) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut start = 0_usize;
    let mut in_quotes = false;
    for (idx, byte) in input.bytes().enumerate() {
        if byte == b'"' {
            in_quotes = !in_quotes;
        } else if byte == sep && !in_quotes {
            parts.push(&input[start..idx]);
            start = idx + 1;
        }
    }
    parts.push(&input[start..]);
    parts
}

pub(super) fn split_unescaped_commas(input: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut start = 0_usize;
    let mut escaped = false;
    for (idx, ch) in input.char_indices() {
        if escaped {
            escaped = false;
        } else if ch == '\\' {
            escaped = true;
        } else if ch == ',' {
            parts.push(&input[start..idx]);
            start = idx + 1;
        }
    }
    parts.push(&input[start..]);
    parts
}

/// Unescapes RFC 5545 `TEXT` escape sequences (`\\`, `\n`, `\N`, `\;`, `\,`).
pub(crate) fn unescape_ics_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.next() {
                Some('n' | 'N') => out.push('\n'),
                Some('\\') | None => out.push('\\'),
                Some(';') => out.push(';'),
                Some(',') => out.push(','),
                Some(other) => out.push(other),
            }
        } else {
            out.push(ch);
        }
    }
    out
}
