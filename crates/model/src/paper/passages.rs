//! Passages: the text of a document that has no pages of its own (a `.docx`, `.hwpx` or
//! `.hwp`), cut where its paragraphs end into pieces small enough to search and to quote,
//! and to hand an embedding model whole.
//!
//! A passage holds at most [`PASSAGE_MAX_TOKENS`] tokens by [`passage_tokens`] and at most
//! [`PASSAGE_MAX_CHARS`] characters, and a document gives at most [`MAX_PASSAGES`]. The
//! count is an upper estimate of what a subword tokenizer makes of the text: every Hangul,
//! Han or kana character is a token, a run of other letters and digits is a token for
//! every four of its characters (rounded up), and every other visible character is one.
//! Splitting a run never lowers the sum, so the count of a passage is at most the sum of
//! the counts of the pieces it is made of.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

/// What the pieces of a file's text in the library are, told by the file's bytes when it
/// is read: the pages of a PDF, or the passages of a document that has no pages of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum PieceKind {
    /// A page of a PDF, numbered as the PDF numbers it.
    Page,
    /// A passage of a `.docx`, `.hwpx` or `.hwp` ([`split_passages`]), numbered from 1.
    Passage,
}

impl PieceKind {
    /// The kind as the database writes it.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Page => "page",
            Self::Passage => "passage",
        }
    }
}

impl fmt::Display for PieceKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A word that names no kind of piece.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("no kind of piece is called {0:?} (page or passage)")]
pub struct ParsePieceKindError(String);

impl FromStr for PieceKind {
    type Err = ParsePieceKindError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "page" => Ok(Self::Page),
            "passage" => Ok(Self::Passage),
            other => Err(ParsePieceKindError(other.to_owned())),
        }
    }
}

/// The most tokens one passage holds, by [`passage_tokens`].
pub const PASSAGE_MAX_TOKENS: usize = 512;

/// The most characters one passage holds.
pub const PASSAGE_MAX_CHARS: usize = 2_048;

/// The most passages one document gives; the rest of its text is not kept.
pub const MAX_PASSAGES: usize = 4_000;

/// The longest piece of a word that is not cut: a word longer than this (a URL, a run of
/// letters without spaces) is cut into pieces of this many characters, so that every
/// piece fits an empty passage.
const MAX_PIECE_CHARS: usize = 64;

/// How many characters of a run of letters and digits make one token.
const CHARS_PER_TOKEN: usize = 4;

/// The passages of `text`, in order, and whether [`MAX_PASSAGES`] left some of it out.
///
/// Paragraphs (lines of `text`) are kept whole where they fit and packed together while
/// they fit; a paragraph too long for one passage is cut between its words, and a word too
/// long for one between its characters. Passages are trimmed and none is empty.
#[must_use]
pub fn split_passages(text: &str) -> (Vec<String>, bool) {
    let mut packer = Packer::default();
    for paragraph in text.lines().map(str::trim).filter(|p| !p.is_empty()) {
        let size = Size::of(paragraph);
        if packer.current_fits(size) {
            packer.append(paragraph, size, '\n');
            continue;
        }
        packer.flush();
        if size.fits_alone() {
            packer.append(paragraph, size, '\n');
            continue;
        }
        for piece in pieces(paragraph) {
            let size = Size::of(piece);
            if !packer.current_fits(size) {
                packer.flush();
            }
            packer.append(piece, size, ' ');
        }
        if packer.is_full() {
            break;
        }
    }
    packer.finish()
}

/// The tokens of `text` by the estimate this module counts with.
#[must_use]
pub fn passage_tokens(text: &str) -> usize {
    let mut tokens = 0_usize;
    let mut run = 0_usize;
    for ch in text.chars() {
        if is_ideographic(ch) {
            tokens += run.div_ceil(CHARS_PER_TOKEN) + 1;
            run = 0;
        } else if ch.is_alphanumeric() {
            run += 1;
        } else {
            tokens += run.div_ceil(CHARS_PER_TOKEN);
            run = 0;
            if !ch.is_whitespace() {
                tokens += 1;
            }
        }
    }
    tokens + run.div_ceil(CHARS_PER_TOKEN)
}

/// Whether `ch` is a Hangul, Han or kana character, which a tokenizer cuts finely.
fn is_ideographic(ch: char) -> bool {
    matches!(ch,
        '\u{1100}'..='\u{11FF}' | '\u{3040}'..='\u{30FF}' | '\u{3130}'..='\u{318F}'
        | '\u{3400}'..='\u{4DBF}' | '\u{4E00}'..='\u{9FFF}' | '\u{A960}'..='\u{A97F}'
        | '\u{AC00}'..='\u{D7AF}' | '\u{D7B0}'..='\u{D7FF}' | '\u{F900}'..='\u{FAFF}'
        | '\u{20000}'..='\u{2FA1F}')
}

/// The words of `paragraph`, a word longer than [`MAX_PIECE_CHARS`] cut into pieces of
/// that many characters.
fn pieces(paragraph: &str) -> impl Iterator<Item = &str> {
    paragraph.split_whitespace().flat_map(|word| {
        let mut rest = word;
        std::iter::from_fn(move || {
            if rest.is_empty() {
                return None;
            }
            let end = rest
                .char_indices()
                .nth(MAX_PIECE_CHARS)
                .map_or(rest.len(), |(at, _)| at);
            let (piece, tail) = rest.split_at(end);
            rest = tail;
            Some(piece)
        })
    })
}

/// The tokens and characters of a piece of text.
#[derive(Debug, Clone, Copy, Default)]
struct Size {
    tokens: usize,
    chars: usize,
}

impl Size {
    fn of(text: &str) -> Self {
        Self {
            tokens: passage_tokens(text),
            chars: text.chars().count(),
        }
    }

    const fn fits_alone(self) -> bool {
        self.tokens <= PASSAGE_MAX_TOKENS && self.chars <= PASSAGE_MAX_CHARS
    }
}

#[derive(Debug, Default)]
struct Packer {
    done: Vec<String>,
    current: String,
    size: Size,
    cut: bool,
}

impl Packer {
    /// Whether `size` fits after the current passage and one separator.
    fn current_fits(&self, size: Size) -> bool {
        let gap = usize::from(!self.current.is_empty());
        self.size.tokens + size.tokens <= PASSAGE_MAX_TOKENS
            && self.size.chars + gap + size.chars <= PASSAGE_MAX_CHARS
    }

    fn append(&mut self, text: &str, size: Size, separator: char) {
        if self.is_full() {
            self.cut = true;
            return;
        }
        if !self.current.is_empty() {
            self.current.push(separator);
            self.size.chars += 1;
        }
        self.current.push_str(text);
        self.size.tokens += size.tokens;
        self.size.chars += size.chars;
    }

    fn flush(&mut self) {
        if self.current.is_empty() {
            return;
        }
        if self.done.len() < MAX_PASSAGES {
            self.done.push(std::mem::take(&mut self.current));
        } else {
            self.current.clear();
            self.cut = true;
        }
        self.size = Size::default();
    }

    fn is_full(&self) -> bool {
        self.done.len() >= MAX_PASSAGES
    }

    fn finish(mut self) -> (Vec<String>, bool) {
        self.flush();
        (self.done, self.cut)
    }
}

#[cfg(test)]
mod tests;
