//! Low-level Markdown escaping, inline mark splitting, code fences/spans, and formula
//! syntax helpers for [`super::body_to_markdown`].

use super::{Within, longest_run};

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

pub(super) fn code_block(language: &str, text: &str) -> String {
    let fence = "`".repeat(longest_run(text, '`').max(2) + 1);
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
fn inline_formula_is_written(latex: &str) -> bool {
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
    pub(super) fn from_kind(kind: &str, href: &str) -> Option<Self> {
        Some(match kind {
            "link" => Self::Link(href.to_owned()),
            "bold" => Self::Bold,
            "italic" => Self::Italic,
            "strike" => Self::Strike,
            _ => return None,
        })
    }

    pub(super) fn is_emphasis(&self) -> bool {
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

/// Formats a `Mark`'s closing delimiter, also reporting whether a link href in a summary
/// contained raw HTML markup characters.
pub(super) fn closing_mark(mark: &Mark, within: Within) -> (String, bool) {
    match mark {
        Mark::Link(href) if within == Within::Summary => {
            let markup = href.contains(['<', '>', ' ']);
            let target = escaped(href, |letter| match letter {
                ' ' => Some("%20"),
                '<' => Some("%3C"),
                '>' => Some("%3E"),
                _ => None,
            });
            (
                format!("]({})", as_references(&destination(&target))),
                markup,
            )
        }
        _ => (mark.closing(), false),
    }
}

/// Formats an `inlineMath` node, reporting `(markdown, markup_in_summary, unwritten_formula)`.
pub(super) fn inline_math_markdown(latex: &str, within: Within) -> (String, bool, bool) {
    let markup = within == Within::Summary && latex.contains(MARKUP);
    let unwritten = !inline_formula_is_written(latex);
    let rendered = if within == Within::Summary {
        format!("${}$", as_references(latex))
    } else {
        format!("${latex}$")
    };
    (rendered, markup, unwritten)
}

/// Formats a `<details>` toggle block from its summary line and inner blocks.
pub(super) fn details_markdown(line: &str, inner: &str) -> String {
    if inner.is_empty() {
        format!("<details>\n<summary>{line}</summary>\n\n</details>")
    } else {
        format!("<details>\n<summary>{line}</summary>\n\n{inner}\n\n</details>")
    }
}

/// Splits leading and trailing spaces out of emphasized text so Markdown opens and
/// closes emphasis marks tightly around non-space characters.
pub(super) fn split_emphasized(words: &str, marks: Vec<Mark>) -> Vec<(String, Vec<Mark>)> {
    let core = words.trim_matches([' ', '\t']);
    let lead = &words[..words.len() - words.trim_start_matches([' ', '\t']).len()];
    let trail = &words[lead.len() + core.len()..];
    let plain: Vec<Mark> = marks
        .iter()
        .filter(|mark| !mark.is_emphasis())
        .cloned()
        .collect();
    [(lead, plain.clone()), (core, marks), (trail, plain)]
        .into_iter()
        .filter(|(text, _)| !text.is_empty())
        .map(|(text, m)| (text.to_owned(), m))
        .collect()
}
