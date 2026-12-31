//! The marks of a line of Jira's wiki markup as Markdown: `{{monospace}}`, links and
//! mentions in `[…]`, `{color}`, `??citation??`, and the marks of one letter (`*strong*`,
//! `_emphasis_`, `-deleted-`). Each closer of a line is looked for from one place on at
//! most once.

use super::super::text::{escape_markdown, longest_run};

/// How deep marks nest before the rest is text.
const MOST_MARKS: usize = 8;

/// What closes a mark of a line: `]`, `}}`, `}`, `??`, and each of the [`MARKERS`].
const CLOSERS: usize = 4 + MARKERS.len();
const BRACKET: usize = 0;
const BRACES: usize = 1;
const BRACE: usize = 2;
const CITATION: usize = 3;

/// The letters that open and close a mark, and what each is written as.
const MARKERS: [(char, &str); 6] = [
    ('*', "**"),
    ('_', "*"),
    ('-', "~~"),
    ('+', ""),
    ('^', ""),
    ('~', ""),
];

/// Of one text, where each closer was looked for and not found: a look from there on
/// finds none either, so none is made again, and every closer of a line is looked for
/// past each place at most once.
struct Misses([usize; CLOSERS]);

impl Misses {
    /// What `find` finds in `text` from `from` on, unless a look for `closer` from as far
    /// found nothing.
    fn find(
        &mut self,
        closer: usize,
        text: &str,
        from: usize,
        find: impl FnOnce(&str) -> Option<usize>,
    ) -> Option<usize> {
        if from >= self.0[closer] {
            return None;
        }
        let found = text.get(from..).and_then(find);
        if found.is_none() {
            self.0[closer] = from;
        }
        found
    }
}

/// A line of text with its marks as Markdown.
pub(super) fn inline(text: &str, depth: usize) -> String {
    let mut out = String::with_capacity(text.len() + 8);
    let mut misses = Misses([usize::MAX; CLOSERS]);
    let mut at = 0;
    while at < text.len() {
        if let Some((written, used)) = special(text, at, depth, &mut misses) {
            out.push_str(&written);
            at += used;
            continue;
        }
        let letter = text[at..].chars().next().unwrap_or(' ');
        if letter.is_ascii_punctuation() {
            out.push('\\');
        }
        out.push(letter);
        at += letter.len_utf8();
    }
    out
}

/// The Markdown of the markup that starts at `at` of `text`, and how many bytes it took.
fn special(text: &str, at: usize, depth: usize, misses: &mut Misses) -> Option<(String, usize)> {
    let rest = &text[at..];
    if rest.starts_with("{{") {
        let end = misses.find(BRACES, text, at + 2, |inner| inner.find("}}"))?;
        let code = &rest[2..2 + end];
        let ticks = "`".repeat(longest_run(code, '`') + 1);
        return Some((format!("{ticks} {code} {ticks}"), end + 4));
    }
    if rest.starts_with('[') {
        let end = misses.find(BRACKET, text, at, |rest| rest.find(']'))?;
        return Some((link(&rest[1..end], depth), end + 1));
    }
    if rest.starts_with("{color") {
        let end = misses.find(BRACE, text, at, |rest| rest.find('}'))?;
        return Some((String::new(), end + 1));
    }
    if depth >= MOST_MARKS {
        return None;
    }
    if rest.starts_with("??") {
        let end = misses
            .find(CITATION, text, at + 2, |inner| inner.find("??"))
            .filter(|&end| end > 0)?;
        let written = inline(&rest[2..2 + end], depth + 1);
        return Some((format!("*{written}*"), end + 4));
    }
    let marker = rest.chars().next()?;
    let (place, (_, wrap)) = MARKERS
        .iter()
        .enumerate()
        .find(|(_, (letter, _))| *letter == marker)?;
    let before = text[..at].chars().next_back();
    if before.is_some_and(char::is_alphanumeric) {
        return None;
    }
    let inner = &rest[1..];
    if inner.starts_with(char::is_whitespace) {
        return None;
    }
    let end = misses.find(4 + place, text, at + 1, |inner| closing(inner, marker))?;
    let written = inline(&inner[..end], depth + 1);
    Some((format!("{wrap}{written}{wrap}"), end + 2))
}

/// Where the mark `marker` that opened before `inner` closes in it. A place that closes
/// it closes every mark of `marker` opened before it, so where none is found from one
/// place on, none is from any later place.
fn closing(inner: &str, marker: char) -> Option<usize> {
    inner
        .match_indices(marker)
        .map(|(end, _)| end)
        .find(|&end| {
            end > 0
                && !inner[..end].ends_with(char::is_whitespace)
                && !inner[end + 1..].starts_with(char::is_alphanumeric)
        })
}

/// A link `[label|url]`, `[url]` or mention `[~name]` as Markdown: a link only to an
/// address with a scheme a body keeps, else its label as text.
fn link(inside: &str, depth: usize) -> String {
    if let Some(name) = inside.strip_prefix('~') {
        let name = name.strip_prefix("accountid:").unwrap_or(name);
        return escape_markdown(&format!("@{name}"));
    }
    let (label, target) = inside.split_once('|').unwrap_or(("", inside));
    let target = target.trim();
    let shown = if label.trim().is_empty() {
        target
    } else {
        label.trim()
    };
    let linkable = ["http://", "https://", "mailto:"]
        .iter()
        .any(|scheme| target.to_ascii_lowercase().starts_with(scheme))
        && !target.contains(['<', '>', ' ']);
    if linkable {
        format!("[{}](<{target}>)", inline(shown, depth + 1))
    } else {
        inline(shown, depth + 1)
    }
}
