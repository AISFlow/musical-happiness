//! What the text of a block says in its outliner's syntax, written as Markdown's: block
//! references, embeds and tags, and Roam's aliases, italics and highlights. Code (a
//! fenced block, a span in backticks) is left as it is written.

use std::fmt::Write as _;

use super::super::markdown_text::escaped;
use super::{Dialect, References};

/// The text of a block with the syntax of its outliner written as Markdown: block
/// references and embeds as the block's text and a reference to its page, `#[[tags]]`
/// and Roam's aliases as `[[links]]`, and Roam's `__italic__` and `^^highlight^^`.
///
/// The references add at most `room` bytes, which they take from it: one that does not
/// fit is left as written, and `room` is 0 from then on.
pub(in super::super) fn inline(
    text: &str,
    dialect: Dialect,
    references: &References,
    room: &mut usize,
) -> String {
    let mut out = String::with_capacity(text.len());
    for (part, code) in code_parts(text) {
        if code {
            out.push_str(part);
        } else {
            out.push_str(&prose(part, dialect, references, room));
        }
    }
    out
}

/// [`inline`] for text that holds no code.
fn prose(text: &str, dialect: Dialect, references: &References, room: &mut usize) -> String {
    let mut out = text
        .replace("{{embed: ((", "((")
        .replace("{{embed ((", "((")
        .replace("{{[[embed]]: ((", "((")
        .replace("))}}", "))")
        .replace("#[[", "[[");
    out = replace_block_refs(&out, references, room);
    if dialect == Dialect::Roam {
        out = roam_aliases(&out);
        out = pairs(&out, "__", "*");
        out = pairs(&out, "^^", "");
    }
    out
}

/// The parts of `text`, in order, each with whether it is code: the lines of a fenced
/// block (```` ``` ````, which Roam may close at the end of a line), and a span between
/// backticks. A backtick with none after it on its line opens no span.
fn code_parts(text: &str) -> Vec<(&str, bool)> {
    let mut parts = Vec::new();
    let mut fenced = false;
    for line in text.split_inclusive('\n') {
        let ticks = line.matches("```").count();
        if fenced || ticks > 0 {
            parts.push((line, true));
            fenced ^= ticks % 2 == 1;
            continue;
        }
        let mut rest = line;
        while let Some(open) = rest.find('`') {
            let Some(close) = rest[open + 1..].find('`') else {
                break;
            };
            let end = open + 1 + close + 1;
            parts.push((&rest[..open], false));
            parts.push((&rest[open..end], true));
            rest = &rest[end..];
        }
        parts.push((rest, false));
    }
    parts.retain(|(part, _)| !part.is_empty());
    parts
}

/// `((uid))` as the text of the block it names and a reference to its page, while that
/// adds no more than `room` bytes (taken from it); left as it is where no block of the
/// export has that identifier, or past the room.
fn replace_block_refs(text: &str, references: &References, room: &mut usize) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find("((") {
        out.push_str(&rest[..open]);
        let after = &rest[open + 2..];
        let Some(close) = after.find("))") else {
            out.push_str(&rest[open..]);
            return out;
        };
        let written = &rest[open..open + 2 + close + 2];
        let uid = after[..close].trim();
        match references.get(uid) {
            Some(referred) if !uid.is_empty() && *room > 0 => {
                let shown = format!("“{}” [↗]({})", escaped(&referred.text), referred.page_id);
                // A reference that would fill the room is left as written, so that a room
                // of 0 always says one was.
                match room.checked_sub(shown.len().saturating_sub(written.len())) {
                    Some(left) if left > 0 => {
                        *room = left;
                        out.push_str(&shown);
                    }
                    _ => {
                        *room = 0;
                        out.push_str(written);
                    }
                }
            }
            _ => out.push_str(written),
        }
        rest = &after[close + 2..];
    }
    out.push_str(rest);
    out
}

/// Roam's `[label]([[Page]])` as `[[Page|label]]`.
fn roam_aliases(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("]([[") {
        let (head, tail) = rest.split_at(at);
        let Some(open) = head.rfind('[') else {
            out.push_str(&rest[..at + 4]);
            rest = &rest[at + 4..];
            continue;
        };
        let Some(close) = tail[4..].find("]])") else {
            out.push_str(rest);
            return out;
        };
        let label = &head[open + 1..];
        let page = &tail[4..4 + close];
        out.push_str(&head[..open]);
        let _ = write!(out, "[[{page}|{label}]]");
        rest = &tail[4 + close + 3..];
    }
    out.push_str(rest);
    out
}

/// Each pair of `mark` on a line as `with` on both sides; one left alone stays, and so
/// does one in an address (a word with `://` in it, or a link's destination after `](`),
/// where it is part of it.
fn pairs(text: &str, mark: &str, with: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        let marks = marks_outside_addresses(line, mark);
        let paired = marks.len() / 2 * 2;
        let mut from = 0;
        for &at in &marks[..paired] {
            out.push_str(&line[from..at]);
            out.push_str(with);
            from = at + mark.len();
        }
        out.push_str(&line[from..]);
    }
    out
}

/// Where `mark` begins in `line` outside an address, read once from start to end.
fn marks_outside_addresses(line: &str, mark: &str) -> Vec<usize> {
    let mut marks = Vec::new();
    let mut address = false;
    let mut at = 0;
    while let Some(ch) = line[at..].chars().next() {
        let rest = &line[at..];
        if !address && rest.starts_with(mark) {
            marks.push(at);
            at += mark.len();
            continue;
        }
        if ch.is_whitespace() {
            address = false;
        } else if rest.starts_with("://") || rest.starts_with("](") {
            address = true;
        }
        at += ch.len_utf8();
    }
    marks
}
