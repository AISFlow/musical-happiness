//! A lexeme, and the lexemes of a text as `to_tsvector('simple', …)` reads them.

use std::fmt;

/// The most characters a lexeme keeps; a longer word keeps its first ones. PostgreSQL
/// refuses a lexeme of 2 KiB or more, and a word of more than this many characters (a
/// digest, a run of Base64) is told apart by its beginning.
pub(crate) const MAX_LEXEME_CHARS: usize = 64;

/// Whether `c` may be in a lexeme: a letter of any script, or an ASCII digit, which the
/// decimal digits of every other script have become before. Everything else separates
/// lexemes. PostgreSQL's default parser takes a run of these as one word
/// (`asciiword`, `word`, `numword`, `uint`), so `to_tsvector('simple', …)` keeps a
/// lexeme as it is.
pub(crate) fn is_lexeme_char(c: char) -> bool {
    c.is_alphabetic() || c.is_ascii_digit()
}

/// One lexeme: letters and digits ([`is_lexeme_char`]), in lowercase, at least one and
/// at most [`MAX_LEXEME_CHARS`]. It holds no quote, backslash, space or operator, so it
/// stands in a `tsquery` as it is, between quotes.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct Lexeme(String);

impl Lexeme {
    /// The lexeme of `word`: its lowercase, without what cannot be in a lexeme, cut to
    /// [`MAX_LEXEME_CHARS`]. `None` if nothing is left.
    pub(crate) fn new(word: &str) -> Option<Self> {
        let lexeme: String = word
            .chars()
            .flat_map(char::to_lowercase)
            .filter(|c| is_lexeme_char(*c))
            .take(MAX_LEXEME_CHARS)
            .collect();
        (!lexeme.is_empty()).then_some(Self(lexeme))
    }

    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }
}

/// What stands between the two layouts of one token in [`Lexemes`]: a word PostgreSQL's
/// parser reads as a signed integer (`int`), which takes a position of its own, so that
/// `<->`, the only distance a query asks for, never joins the end of one layout to the
/// start of the other. No query asks for it: a lexeme holds no `-`.
const GAP: &str = "-0";

/// What [`crate::analyze`] makes of a text, for the index: the lexemes of its best
/// reading, and apart from them the nouns that the next reading of its Korean adds
/// (see the `korean` module). Bound as `$1` and `$2` of
/// `setweight(to_tsvector('simple', $1), 'A') || setweight(to_tsvector('simple', $2), 'D')`,
/// a query finds the text by either, and `ts_rank` ranks a text it finds by the best
/// reading above one it finds only by what the next adds.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Analysis {
    /// The lexemes of the best reading: what a query of the same text asks for.
    pub best: Lexemes,
    /// The nouns that the next reading adds and `best` does not hold, each once and
    /// after a `-0`, so that no phrase runs into one of them from the lexeme before it,
    /// here or at the end of `best`.
    pub added: Lexemes,
}

/// Lexemes, in the order of the text, one space between two, and the word `-0` between
/// the two layouts of a token, which no query asks for. Bound as the text of
/// `to_tsvector('simple', $1)`, it gives each its own position, one after another.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Lexemes(String);

impl Lexemes {
    /// Adds `lexeme` after those there are.
    pub(crate) fn push(&mut self, lexeme: &Lexeme) {
        if !self.0.is_empty() {
            self.0.push(' ');
        }
        self.0.push_str(lexeme.as_str());
    }

    /// Adds the gap between two layouts of a token ([`GAP`]).
    pub(crate) fn push_gap(&mut self) {
        if !self.0.is_empty() {
            self.0.push(' ');
        }
        self.0.push_str(GAP);
    }

    /// Adds `lexeme` after a gap ([`GAP`]), next to no other lexeme.
    pub(crate) fn push_apart(&mut self, lexeme: &Lexeme) {
        self.push_gap();
        self.push(lexeme);
    }

    /// The lexemes as the text that `to_tsvector('simple', …)` is given.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Whether the text had nothing to search by.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl fmt::Display for Lexemes {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lexeme_is_the_lowercase_letters_and_digits_of_a_word() {
        let lexeme = |word| Lexeme::new(word).map(|lexeme| lexeme.0);
        assert_eq!(lexeme("ÉCOLE"), Some("école".to_owned()));
        assert_eq!(lexeme("보고서"), Some("보고서".to_owned()));
        assert_eq!(
            lexeme("a'b\\c d"),
            Some("abcd".to_owned()),
            "no quote, backslash or space"
        );
        assert_eq!(
            lexeme("İ"),
            Some("i".to_owned()),
            "the dot that lowercase adds goes"
        );
        assert_eq!(lexeme("..."), None);
        assert_eq!(lexeme(""), None);
    }

    #[test]
    fn a_long_word_keeps_its_beginning() {
        let long = "가".repeat(MAX_LEXEME_CHARS + 10);
        let lexeme = Lexeme::new(&long).expect("letters");
        assert_eq!(lexeme.as_str().chars().count(), MAX_LEXEME_CHARS);
        assert_eq!(
            Lexeme::new(&format!("{long}끝")),
            Some(lexeme),
            "what lies past the cut does not count"
        );
    }

    #[test]
    fn lexemes_are_spaced_by_one_space() {
        let mut lexemes = Lexemes::default();
        assert!(lexemes.is_empty());
        for word in ["보고서", "v", "1"] {
            lexemes.push(&Lexeme::new(word).expect("a word"));
        }
        assert_eq!(lexemes.as_str(), "보고서 v 1");
        assert_eq!(lexemes.to_string(), "보고서 v 1");
    }
}
