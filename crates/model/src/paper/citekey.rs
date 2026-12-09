//! Citation keys of library items (`kim2026attention`): what one may be, and the key an
//! item is given when it brings none of its own.
//!
//! A key goes verbatim into `\cite{…}`, `@article{…,` and `[@…]`, so it is held to a set
//! of characters none of those reads as anything but a key: ASCII letters, digits and
//! `_`, with `:` `.` `+` `-` inside but never first or last, at most
//! [`CITEKEY_MAX_CHARS`] characters. Two keys that differ only in case are the same key
//! to BibTeX, and to the library ([`Citekey::folded`]).

use std::fmt;
use std::str::FromStr;

use thiserror::Error;
use unicode_normalization::UnicodeNormalization as _;

use crate::dav::library_item::LibraryAuthor;

mod romanize;

/// The most characters a citation key has.
pub const CITEKEY_MAX_CHARS: usize = 100;

/// The most characters of the family name in a generated key.
const FAMILY_MAX_CHARS: usize = 30;

/// The most characters of the title's word in a generated key.
const WORD_MAX_CHARS: usize = 20;

/// The words of a title passed over for the key's word.
const STOP_WORDS: &[&str] = &[
    "a", "an", "and", "are", "as", "at", "by", "for", "from", "how", "in", "is", "of", "on", "or",
    "the", "to", "toward", "towards", "via", "what", "when", "why", "with",
];

/// A citation key, as [`Citekey::from_str`] checks it.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Citekey(String);

/// Why a text is no citation key.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error(
    "a citation key is 1 to {CITEKEY_MAX_CHARS} ASCII letters, digits and `_`, with `:` `.` \
     `+` `-` inside it"
)]
pub struct ParseCitekeyError;

impl FromStr for Citekey {
    type Err = ParseCitekeyError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let bytes = text.as_bytes();
        let edge = |b: &u8| b.is_ascii_alphanumeric() || *b == b'_';
        let inner = |b: &u8| edge(b) || matches!(b, b':' | b'.' | b'+' | b'-');
        let fits = !bytes.is_empty()
            && bytes.len() <= CITEKEY_MAX_CHARS
            && bytes.first().is_some_and(edge)
            && bytes.last().is_some_and(edge)
            && bytes.iter().all(inner);
        if fits {
            Ok(Self(text.to_owned()))
        } else {
            Err(ParseCitekeyError)
        }
    }
}

impl Citekey {
    /// The key as written.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The key in lower case: two keys of one fold are one key.
    #[must_use]
    pub fn folded(&self) -> String {
        self.0.to_ascii_lowercase()
    }

    /// The key a library item is given when it has none of its own: the family name of
    /// its first author, its year and the first word of its title that says something,
    /// in lower case ASCII (`kim2026attention`). Hangul is romanized; a part with nothing
    /// to write is `anon` for the author and `nd` for the year, and none for the word.
    #[must_use]
    pub fn generate(
        authors: Option<&[LibraryAuthor]>,
        year: Option<i32>,
        title: Option<&str>,
    ) -> Self {
        let family = authors
            .and_then(|list| list.first())
            .and_then(family_of)
            .map(|name| ascii_word(&name, FAMILY_MAX_CHARS, romanize::surname))
            .filter(|word| !word.is_empty())
            .unwrap_or_else(|| "anon".to_owned());
        let year = year
            .filter(|y| (0..=9999).contains(y))
            .map_or_else(|| "nd".to_owned(), |y| y.to_string());
        let word = title.map_or_default(title_word);
        Self(format!("{family}{year}{word}"))
    }

    /// The `attempt`-th key tried for an item whose key is taken: this key, then with
    /// `-b` to `-z`, then `-aa` to `-zz`, cut to fit [`CITEKEY_MAX_CHARS`]; `None` past
    /// those.
    #[must_use]
    pub fn candidate(&self, attempt: u32) -> Option<Self> {
        let suffix = match attempt {
            0 => return Some(self.clone()),
            1..=25 => letter(attempt).to_string(),
            26..=701 => {
                let n = attempt - 26;
                format!("{}{}", letter(n / 26), letter(n % 26))
            }
            _ => return None,
        };
        let room = CITEKEY_MAX_CHARS - suffix.len() - 1;
        let mut head = self.0[..self.0.len().min(room)].to_owned();
        while head.ends_with([':', '.', '+', '-']) {
            head.pop();
        }
        Some(Self(format!("{head}-{suffix}")))
    }
}

impl fmt::Display for Citekey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// The `n`-th lower case ASCII letter, `a` for 0.
fn letter(n: u32) -> char {
    char::from(b'a' + u8::try_from(n % 26).unwrap_or(0))
}

/// The family name of `author`: its family part, or the last word of a name written whole.
fn family_of(author: &LibraryAuthor) -> Option<String> {
    let family = author
        .family
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let literal = author
        .literal
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    family
        .or_else(|| literal.and_then(|name| name.split_whitespace().last()))
        .map(str::to_owned)
}

/// The first word of `title` that is no stop word, as an ASCII word.
fn title_word(title: &str) -> String {
    title
        .split(|c: char| c.is_whitespace() || c == '-' || c == '/')
        .map(|word| ascii_word(word, WORD_MAX_CHARS, romanize::syllables))
        .find(|word| !word.is_empty() && !STOP_WORDS.contains(&word.as_str()))
        .unwrap_or_default()
}

/// `text` in lower case ASCII letters and digits, at most `max` of them: Latin letters
/// lose their accents, Hangul is written as `hangul` romanizes it, the rest is dropped.
fn ascii_word(text: &str, max: usize, hangul: fn(&str) -> String) -> String {
    let romanized = hangul(&text.nfc().collect::<String>());
    romanized
        .nfkd()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .take(max)
        .collect()
}

#[cfg(test)]
mod tests;
