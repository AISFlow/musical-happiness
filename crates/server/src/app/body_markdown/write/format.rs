//! Low-level Markdown escaping, inline mark splitting, code fences/spans, and formula
//! syntax helpers for [`super::body_to_markdown`].

use fvoci_model::inline_comment::is_suggested_insertion;
use serde_json::Value;

use super::{Within, longest_run};

pub(super) fn children(node: &Value) -> &[Value] {
    node.get("content")
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

pub(super) fn kind(node: &Value) -> &str {
    node.get("type").and_then(Value::as_str).unwrap_or_default()
}

pub(super) fn attr<'v>(node: &'v Value, name: &str) -> Option<&'v Value> {
    node.get("attrs").and_then(|attrs| attrs.get(name))
}

pub(super) fn attr_text<'v>(node: &'v Value, name: &str) -> &'v str {
    attr(node, name).and_then(Value::as_str).unwrap_or_default()
}

pub(super) const MARKUP: [char; 3] = ['<', '>', '&'];

pub(super) fn reference_of(letter: char) -> Option<&'static str> {
    match letter {
        '<' => Some("&lt;"),
        '>' => Some("&gt;"),
        '&' => Some("&amp;"),
        _ => None,
    }
}

pub(super) fn as_references(text: &str) -> String {
    quick_xml::escape::partial_escape(text).into_owned()
}

pub(super) fn escaped(text: &str, escape: impl Fn(char) -> Option<&'static str>) -> String {
    let mut out = String::with_capacity(text.len());
    for letter in text.chars() {
        match escape(letter) {
            Some(replacement) => out.push_str(replacement),
            None => out.push(letter),
        }
    }
    out
}

/// Prefixes the first line of `text` with `first` and each other with `rest`; a line
/// that says nothing takes the prefix without its spaces.
pub(super) fn prefixed(text: &str, first: &str, rest: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for (index, line) in text.split('\n').enumerate() {
        if index > 0 {
            out.push('\n');
        }
        let prefix = if index == 0 { first } else { rest };
        if line.is_empty() {
            out.push_str(prefix.trim_end());
        } else {
            out.push_str(prefix);
            out.push_str(line);
        }
    }
    out
}

pub(super) fn code_block(node: &Value) -> String {
    let text: String = children(node)
        .iter()
        .filter_map(|text| text.get("text").and_then(Value::as_str))
        .collect();
    let fence = "`".repeat(longest_run(&text, '`').max(2) + 1);
    let language = attr_text(node, "language");
    if text.is_empty() {
        format!("{fence}{language}\n{fence}")
    } else {
        format!("{fence}{language}\n{text}\n{fence}")
    }
}

pub(super) fn code_span(code: &str, within: Within) -> String {
    let fence = "`".repeat(longest_run(code, '`') + 1);
    let padded = code.starts_with('`')
        || code.ends_with('`')
        || (code.starts_with(' ') && code.ends_with(' ') && code.trim() != "");
    let code = match within {
        Within::Cell => code.replace('|', "\\|"),
        Within::Summary => as_references(code),
        Within::Paragraph | Within::Heading => code.to_owned(),
    };
    if padded {
        format!("{fence} {code} {fence}")
    } else {
        format!("{fence}{code}{fence}")
    }
}

/// Whether `$…$` holds the formula `latex` as it is: Markdown reads no `$` inside but
/// after a backslash, and no space just inside the marks.
pub(super) fn inline_formula_is_written(latex: &str) -> bool {
    let unescaped_dollar = latex
        .char_indices()
        .any(|(at, letter)| letter == '$' && !latex[..at].ends_with('\\'));
    !latex.is_empty() && latex.trim() == latex && !unescaped_dollar
}

/// Whether `$$…$$` holds the formula `latex` as it is: no `$$` inside, no space at its
/// edges, and no line after the first that Markdown would read as a block of its own.
pub(super) fn block_formula_is_written(latex: &str) -> bool {
    let starts_a_block = |line: &str| {
        let line = line.trim_start_matches(' ');
        line.starts_with(['#', '-', '+', '*', '>', '`', '~', '<', '=', '|'])
            || line.starts_with(|letter: char| letter.is_ascii_digit())
            || line.is_empty()
    };
    !latex.is_empty()
        && latex.trim() == latex
        && !latex.contains("$$")
        && !latex.ends_with('$')
        && !latex.split('\n').skip(1).any(starts_a_block)
}

/// Where a run of text is on its line: Markdown reads marks at the start of a line,
/// and drops spaces at either end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Line {
    Starts,
    Ends,
    Whole,
    Inside,
}

impl Line {
    fn starts(self) -> bool {
        matches!(self, Self::Starts | Self::Whole)
    }

    fn ends(self) -> bool {
        matches!(self, Self::Ends | Self::Whole)
    }
}

/// Text as Markdown reads it back the same: every mark it would read is escaped.
pub(super) fn escape(text: &str, line: Line, within: Within) -> String {
    let letters: Vec<char> = text.chars().collect();
    let lead = if line.starts() {
        letters
            .iter()
            .take_while(|c| matches!(c, ' ' | '\t'))
            .count()
    } else {
        0
    };
    let trail_from = if line.ends() {
        letters.len()
            - letters[lead..]
                .iter()
                .rev()
                .take_while(|c| matches!(c, ' ' | '\t'))
                .count()
    } else {
        letters.len()
    };
    let digits = letters[lead..]
        .iter()
        .take_while(|c| c.is_ascii_digit())
        .count();
    let mut out = String::with_capacity(text.len() + 8);
    for (at, &letter) in letters.iter().enumerate() {
        let before = at.checked_sub(1).and_then(|before| letters.get(before));
        let after = letters.get(at + 1);
        let first = line.starts() && at == lead;
        if at < lead || at >= trail_from {
            out.push_str(if letter == '\t' { "&#9;" } else { "&#32;" });
            continue;
        }
        if within == Within::Summary
            && let Some(reference) = reference_of(letter)
        {
            out.push_str(reference);
            continue;
        }
        let escaped = match letter {
            '\\' | '`' | '*' | '[' | ']' | '<' | '~' | '|' | '$' => true,
            '_' => {
                !(before.is_some_and(|c| c.is_alphanumeric())
                    && after.is_some_and(|c| c.is_alphanumeric()))
            }
            '&' => after.is_some_and(|c| c.is_alphanumeric() || *c == '#'),
            '#' => within == Within::Heading || first,
            '>' | '+' | '-' | '=' => first,
            '.' | ')' => line.starts() && digits > 0 && at == lead + digits,
            _ => false,
        };
        if escaped {
            out.push('\\');
        }
        out.push(letter);
    }
    out
}

/// A mark of inline text, in the order they are opened: a link outside the others.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Mark {
    Link(String),
    Bold,
    Italic,
    Strike,
}

impl Mark {
    fn of(mark: &Value) -> Option<Self> {
        Some(match kind(mark) {
            "link" => Self::Link(attr_text(mark, "href").to_owned()),
            "bold" => Self::Bold,
            "italic" => Self::Italic,
            "strike" => Self::Strike,
            _ => return None,
        })
    }

    fn is_emphasis(&self) -> bool {
        !matches!(self, Self::Link(_))
    }

    pub(super) fn opening(&self) -> &'static str {
        match self {
            Self::Link(_) => "[",
            Self::Bold => "**",
            Self::Italic => "*",
            Self::Strike => "~~",
        }
    }

    pub(super) fn closing(&self) -> String {
        match self {
            Self::Link(href) => format!("]({})", destination(href)),
            Self::Bold => "**".to_owned(),
            Self::Italic => "*".to_owned(),
            Self::Strike => "~~".to_owned(),
        }
    }
}

pub(super) fn destination(href: &str) -> String {
    if href.contains(' ') {
        let bracket = |letter| match letter {
            '<' => Some("\\<"),
            '>' => Some("\\>"),
            _ => None,
        };
        format!("<{}>", escaped(href, bracket))
    } else {
        escaped(href, |letter| match letter {
            '(' => Some("\\("),
            ')' => Some("\\)"),
            '\\' => Some("\\\\"),
            '<' => Some("\\<"),
            '>' => Some("\\>"),
            _ => None,
        })
    }
}

#[derive(Debug)]
pub(super) enum What {
    Text(String),
    Code(String),
    Node(Value),
    Break,
}

#[derive(Debug)]
pub(super) struct Piece {
    pub(super) what: What,
    pub(super) marks: Vec<Mark>,
}

/// The pieces of a run of inline nodes: the spaces at the edge of a bold, italic or
/// struck text are a piece of their own, without those marks, as Markdown closes no
/// such mark after a space nor opens one before. A suggested insertion is not written
/// until accepted, nor a line break at the end: Markdown writes none there.
pub(super) fn pieces_of(nodes: &[Value]) -> Vec<Piece> {
    let mut end = nodes.len();
    while end > 0 && kind(&nodes[end - 1]) == "hardBreak" {
        end -= 1;
    }
    let mut pieces = Vec::with_capacity(end);
    for node in &nodes[..end] {
        let all_marks = node
            .get("marks")
            .and_then(Value::as_array)
            .map_or(&[][..], Vec::as_slice);
        let mut marks: Vec<Mark> = all_marks.iter().filter_map(Mark::of).collect();
        marks.sort();
        let coded = all_marks.iter().any(|mark| kind(mark) == "code");
        let words = node.get("text").and_then(Value::as_str).unwrap_or_default();
        let what = match kind(node) {
            "text" if is_suggested_insertion(node) => continue,
            "text" if coded => What::Code(words.to_owned()),
            "text" => What::Text(words.to_owned()),
            "hardBreak" => What::Break,
            _ => What::Node(node.clone()),
        };
        let emphasized = marks.iter().any(Mark::is_emphasis);
        if !(emphasized && matches!(what, What::Text(_))) {
            pieces.push(Piece { what, marks });
            continue;
        }
        let core = words.trim_matches([' ', '\t']);
        let lead = &words[..words.len() - words.trim_start_matches([' ', '\t']).len()];
        let trail = &words[lead.len() + core.len()..];
        let plain: Vec<Mark> = marks
            .iter()
            .filter(|mark| !mark.is_emphasis())
            .cloned()
            .collect();
        for (text, marks) in [(lead, plain.clone()), (core, marks), (trail, plain)] {
            if !text.is_empty() {
                pieces.push(Piece {
                    what: What::Text(text.to_owned()),
                    marks,
                });
            }
        }
    }
    pieces
}
