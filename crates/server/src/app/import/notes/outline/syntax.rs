//! What the text of a block says in its outliner's syntax, written as Markdown's: block
//! references, embeds and tags, and Roam's aliases, italics and highlights. Code (a
//! fenced block, a span in backticks) is left as it is written.

use std::borrow::Cow;
use std::collections::HashMap;
use std::fmt::Write as _;
use std::ops::Range;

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
    // Code is copied and prose rewritten as they are found, nothing listed first: a
    // block may be one long run of backticks.
    let mut out = String::with_capacity(text.len());
    let mut fence = Fence::default();
    for line in text.split_inclusive('\n') {
        if fence.code(line) {
            out.push_str(line);
            continue;
        }
        let mut written = 0;
        for span in code_spans(line) {
            prose(
                &mut out,
                &line[written..span.start],
                dialect,
                references,
                room,
            );
            out.push_str(&line[span.clone()]);
            written = span.end;
        }
        prose(&mut out, &line[written..], dialect, references, room);
    }
    out
}

/// The spans of code in a line, as `CommonMark` reads them: a run of backticks opens one,
/// and the next run of as many closes it, so a span may hold a run of another length; a
/// run with none as long after it is text. Each run is looked at once, however many a
/// line has.
fn code_spans(line: &str) -> Vec<Range<usize>> {
    let mut runs: Vec<(usize, usize)> = Vec::new();
    let mut at = 0;
    while let Some(found) = line[at..].find('`') {
        let start = at + found;
        let length = line[start..]
            .bytes()
            .take_while(|&byte| byte == b'`')
            .count();
        runs.push((start, length));
        at = start + length;
    }
    // The next run as long as each, found from the last run back.
    let mut next = vec![None; runs.len()];
    let mut latest: HashMap<usize, usize> = HashMap::new();
    for (index, &(_, length)) in runs.iter().enumerate().rev() {
        next[index] = latest.insert(length, index);
    }
    let mut spans = Vec::new();
    let mut index = 0;
    while let Some(&(start, length)) = runs.get(index) {
        index = match next[index] {
            Some(close) => {
                spans.push(start..runs[close].0 + length);
                close + 1
            }
            None => index + 1,
        };
    }
    spans
}

/// [`inline`] for text that holds no code, written onto `out`. Each step copies the text
/// only where it has something to change, so no more than two copies are held at once.
fn prose(
    out: &mut String,
    text: &str,
    dialect: Dialect,
    references: &References,
    room: &mut usize,
) {
    const EMBEDS: [(&str, &str); 5] = [
        ("{{embed: ((", "(("),
        ("{{embed ((", "(("),
        ("{{[[embed]]: ((", "(("),
        ("))}}", "))"),
        ("#[[", "[["),
    ];
    let mut text = Cow::Borrowed(text);
    for (from, to) in EMBEDS {
        if text.contains(from) {
            text = Cow::Owned(text.replace(from, to));
        }
    }
    if text.contains("((") {
        text = Cow::Owned(replace_block_refs(&text, references, room));
    }
    if dialect == Dialect::Roam {
        if text.contains("]([[") {
            text = Cow::Owned(roam_aliases(&text));
        }
        for (mark, with) in [("__", "*"), ("^^", "")] {
            if text.contains(mark) {
                text = Cow::Owned(pairs(&text, mark, with));
            }
        }
    }
    out.push_str(&text);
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
/// where it is part of it. A line is read once from start to end, each pair written as
/// its closing mark is found.
fn pairs(text: &str, mark: &str, with: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        // Where the line is written up to, and the mark that opened a pair, if one did.
        let mut from = 0;
        let mut opened: Option<usize> = None;
        let mut address = false;
        let mut at = 0;
        while let Some(ch) = line[at..].chars().next() {
            let rest = &line[at..];
            if !address && rest.starts_with(mark) {
                if let Some(open) = opened.take() {
                    out.push_str(&line[from..open]);
                    out.push_str(with);
                    out.push_str(&line[open + mark.len()..at]);
                    out.push_str(with);
                    from = at + mark.len();
                } else {
                    opened = Some(at);
                }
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
        out.push_str(&line[from..]);
    }
    out
}

/// Where a fenced block of code opens and closes, a line at a time. A fence is a run of
/// three or more backticks or tildes at the start of a line; it is closed by a run of the
/// same letter at least as long, alone on its line or, for backticks, at the end of a
/// line of code, as Roam writes one (```` ```clojure … (code)``` ````).
#[derive(Debug, Default, Clone, Copy)]
pub(in super::super) struct Fence {
    /// The letter of the open fence and how many of it it is.
    open: Option<(char, usize)>,
}

impl Fence {
    /// Whether a fence is open: what follows is code until it closes.
    pub(in super::super) const fn is_open(&self) -> bool {
        self.open.is_some()
    }

    /// Whether `line`, the next of the text, is code: inside a fence, or one that opens or
    /// closes it.
    pub(in super::super) fn code(&mut self, line: &str) -> bool {
        let line = line.trim();
        if let Some((letter, length)) = self.open {
            let closes = run_at_end(line, letter) >= length
                && (letter == '`' || line.chars().all(|c| c == letter));
            if closes {
                self.open = None;
            }
            return true;
        }
        let Some(letter) = line.chars().next().filter(|c| matches!(c, '`' | '~')) else {
            return false;
        };
        let length = line.chars().take_while(|&c| c == letter).count();
        if length < 3 {
            return false;
        }
        let rest = &line[length..];
        if letter == '`' {
            // Opened and closed on one line, as Roam writes a line of code.
            if run_at_end(rest, letter) >= length {
                return true;
            }
            // A fence's info string holds no backtick: this run is code within the line.
            if rest.contains(letter) {
                return false;
            }
        }
        self.open = Some((letter, length));
        true
    }
}

/// How many of `letter` `text` ends with.
fn run_at_end(text: &str, letter: char) -> usize {
    text.chars().rev().take_while(|&c| c == letter).count()
}
