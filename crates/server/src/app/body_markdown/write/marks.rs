//! The marks of inline text as Markdown writes them: between their signs, or between the
//! tags of HTML where no reader of Markdown would take the signs for marks.
//!
//! `**` closes nothing between a sign and a letter, and Korean writes a particle right
//! after the word in bold: `**중요!**는` is read as asterisks, `<strong>중요!</strong>는`
//! as bold. The import reads both (`import/markdown/marks.rs`), and the web's copy of a
//! body writes both.

use std::ops::Range;

use super::Within;
use super::format::{as_references, destination, escaped};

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

    /// The sign that opens it, which closes an emphasis too.
    fn sign(&self) -> &'static str {
        match self {
            Self::Link(_) => "[",
            Self::Bold => "**",
            Self::Italic => "*",
            Self::Strike => "~~",
        }
    }

    /// The tags an emphasis is written between where its signs would not be read.
    fn tags(&self) -> Option<(&'static str, &'static str)> {
        match self {
            Self::Link(_) => None,
            Self::Bold => Some(("<strong>", "</strong>")),
            Self::Italic => Some(("<em>", "</em>")),
            Self::Strike => Some(("<del>", "</del>")),
        }
    }
}

/// The sign that closes `mark`, and whether it is a link whose target in a summary HTML
/// would read as markup: it is written without it.
pub(super) fn closing_mark(mark: &Mark, within: Within) -> (String, bool) {
    let Mark::Link(href) = mark else {
        return (mark.sign().to_owned(), false);
    };
    if within != Within::Summary {
        return (format!("]({})", destination(href)), false);
    }
    let target = escaped(href, |letter| match letter {
        ' ' => Some("%20"),
        '<' => Some("%3C"),
        '>' => Some("%3E"),
        _ => None,
    });
    let markup = href.contains(['<', '>', ' ']);
    (
        format!("]({})", as_references(&destination(&target))),
        markup,
    )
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

/// A mark around a part of a line.
#[derive(Debug)]
struct Span {
    mark: Mark,
    /// What it is written between.
    opening: &'static str,
    closing: String,
    /// Whether that is a sign, not a tag of HTML.
    is_signed: bool,
}

/// A part of a line; a mark by its place in [`MarkedLine::spans`].
#[derive(Debug)]
enum Part {
    Written(String),
    Open(usize),
    Close(usize),
}

/// A run of inline text being written, its marks opened and closed as few times as they
/// may be. How each mark is written is decided when it [ends](Self::finish): by what stands
/// on both sides of both its ends.
#[derive(Debug, Default)]
pub(super) struct MarkedLine {
    parts: Vec<Part>,
    spans: Vec<Span>,
    open: Vec<usize>,
}

impl MarkedLine {
    /// Closes the marks open here that what comes next, marked `wanted`, has not. Returns
    /// how many of `wanted` stay open.
    pub(super) fn close_all_but(&mut self, wanted: &[Mark]) -> usize {
        let kept = self
            .open
            .iter()
            .zip(wanted)
            .take_while(|(open, wanted)| self.spans[**open].mark == **wanted)
            .count();
        for span in self.open.drain(kept..).rev() {
            // A mark around nothing is no mark: its signs alone would be read as text.
            if matches!(self.parts.last(), Some(Part::Open(last)) if *last == span) {
                self.parts.pop();
            } else {
                self.parts.push(Part::Close(span));
            }
        }
        kept
    }

    /// Opens `mark`, which `closing` closes ([`closing_mark`]).
    pub(super) fn open(&mut self, mark: Mark, closing: String) {
        self.open.push(self.spans.len());
        self.parts.push(Part::Open(self.spans.len()));
        self.spans.push(Span {
            opening: mark.sign(),
            mark,
            closing,
            is_signed: true,
        });
    }

    /// Goes on with `written`, in Markdown already.
    pub(super) fn push(&mut self, written: String) {
        if !written.is_empty() {
            self.parts.push(Part::Written(written));
        }
    }

    /// The run in Markdown.
    pub(super) fn finish(mut self) -> String {
        self.close_all_but(&[]);
        // A tag is a sign to what is around it, so one may ask for another: of the marks
        // around it, which are three at most.
        while self.write_tags() {}
        let mut out = String::new();
        for at in 0..self.parts.len() {
            let written = self.written(at);
            // `![` would begin an image.
            if written.starts_with('[') && out.ends_with('!') {
                out.pop();
                out.push_str("\\!");
            }
            out.push_str(written);
        }
        out
    }

    /// Writes as a tag the outermost mark of each run of signs that would not be read as
    /// the marks it is. Returns whether there was one.
    fn write_tags(&mut self) -> bool {
        let mut found = false;
        // How many marks of the signs `*` are open.
        let mut starred = 0_usize;
        let mut at = 0;
        while at < self.parts.len() {
            let mut end = at + 1;
            if let Some(sign) = self.sign(at) {
                while end < self.parts.len() && self.sign(end) == Some(sign) {
                    end += 1;
                }
                let misread = self.misread(at..end, if sign == '*' { starred } else { 0 });
                if sign == '*' {
                    for part in &self.parts[at..end] {
                        starred = match part {
                            Part::Open(_) => starred + 1,
                            _ => starred.saturating_sub(1),
                        };
                    }
                }
                if let Some(span) = misread.map(|span| &mut self.spans[span])
                    && let Some((opening, closing)) = span.mark.tags()
                {
                    span.opening = opening;
                    closing.clone_into(&mut span.closing);
                    span.is_signed = false;
                    found = true;
                }
            }
            at = end;
        }
        found
    }

    /// The letter the sign of a mark that is written with one is made of.
    fn sign(&self, at: usize) -> Option<char> {
        let (Part::Open(span) | Part::Close(span)) = self.parts[at] else {
            return None;
        };
        let span = &self.spans[span];
        match span.mark {
            Mark::Bold | Mark::Italic if span.is_signed => Some('*'),
            Mark::Strike if span.is_signed => Some('~'),
            _ => None,
        }
    }

    /// The outermost mark of the signs `run`, all of one letter and so read as one, if they
    /// would not be read as the marks they are; `around` is how many marks of that letter
    /// are open around them.
    fn misread(&self, run: Range<usize>, around: usize) -> Option<usize> {
        let first = |at: usize| self.written(at).chars().next();
        let last = |at: usize| self.written(at).chars().next_back();
        // To GitHub a `~` beside a `*` is not there: the letter outside is the one past it.
        let is_seen = |at: &usize| self.sign(*at) != Some('~');
        let (mut before, mut after) = ((0..run.start).rev(), run.end..self.parts.len());
        // The marks that close come first, the outermost last; then those that open, the
        // outermost first.
        let closing = |part: &Part| matches!(part, Part::Close(_));
        let (outermost, is_read) = match self.parts[run.clone()].iter().rposition(closing) {
            None => {
                let (inside, outside) = (after.next(), before.find(is_seen));
                let (inside, outside) = (inside.and_then(first), outside.and_then(last));
                let ends_one = around > 0 && may_close(outside, inside);
                (run.start, stands(inside, outside) && !ends_one)
            }
            Some(at) if run.start + at + 1 == run.end => {
                let (inside, outside) = (before.next(), after.find(is_seen));
                (
                    run.end - 1,
                    stands(inside.and_then(last), outside.and_then(first)),
                )
            }
            // Where one mark ends and the next begins is not told in one run.
            Some(at) => (run.start + at, false),
        };
        match self.parts[outermost] {
            Part::Open(span) | Part::Close(span) if !is_read => Some(span),
            _ => None,
        }
    }

    fn written(&self, at: usize) -> &str {
        match &self.parts[at] {
            Part::Written(text) => text,
            Part::Open(span) => self.spans[*span].opening,
            Part::Close(span) => &self.spans[*span].closing,
        }
    }
}

/// Whether the sign of a mark is read between what it marks, `inside`, and what is
/// `outside`: a letter inside is enough; a sign inside asks for a space or a sign outside.
///
/// Readers differ in what is a sign past ASCII. One not known to be is taken for a sign
/// inside and for a letter outside, and at worst a tag is written where a sign would do.
fn stands(inside: Option<char>, outside: Option<char>) -> bool {
    inside.is_some_and(|inside| {
        inside.is_alphanumeric()
            || (!inside.is_whitespace()
                && outside.is_none_or(|outside| outside.is_whitespace() || is_punctuation(outside)))
    })
}

/// Whether a sign that opens a mark between `before` and `after` could be read as the end of
/// one open before it.
fn may_close(before: Option<char>, after: Option<char>) -> bool {
    before.is_some_and(|before| {
        let opens_only = is_punctuation(before) && after.is_some_and(char::is_alphanumeric);
        !before.is_whitespace() && !opens_only
    })
}

/// Whether `letter` is punctuation to every reader: that of ASCII, and the dashes, quotes,
/// stops and brackets of Korean and Japanese text.
fn is_punctuation(letter: char) -> bool {
    letter.is_ascii_punctuation()
        || matches!(letter,
            '\u{2010}'..='\u{2027}' | '\u{3001}'..='\u{3003}' | '\u{3008}'..='\u{3011}')
        || matches!(
            letter,
            '！' | '（' | '）' | '，' | '．' | '：' | '；' | '？'
        )
}

#[cfg(test)]
mod tests;
