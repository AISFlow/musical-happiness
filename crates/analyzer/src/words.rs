//! The words of a run of scripts other than Hangul: English, numbers, versions, DOIs,
//! identifiers in code, the names of files.
//!
//! The run is split into words at the marks that hold it together (`.`, `/`, `:`…),
//! except `_` and `-`, which join the parts of one word (`snake_case`, `kebab-case`). A
//! word is split into parts where its case turns from lower to upper (`getUserName`),
//! where letters and digits meet (`v2`), and at every ideograph and kana, which are
//! searched one by one (`東京都`, `𰀀𰀁`). A word of more than one part is also kept whole:
//! `getUserName`, `get_user_name` and `get-user-name` are each `get`, `user`, `name`
//! and `getusername`.

use icu_properties::props::{Ideographic, Script};
use icu_properties::{CodePointMapData, CodePointSetData};

use crate::lexeme::{Lexeme, is_lexeme_char};
use crate::text::is_binding;
use crate::token::{Token, Word};

/// Whether `c` joins the parts of one word rather than two words.
fn is_joiner(c: char) -> bool {
    matches!(c, '_' | '-')
}

/// Whether `c` is searched as a part of its own: an ideograph (Unicode's property
/// `Ideographic`: the Chinese characters of every extension, and Tangut, Nüshu, Khitan),
/// a character of the Han script (`々`), or kana. By ICU4X's data of the properties, so
/// that the blocks Unicode adds are counted without a list here to keep.
fn is_unigram(c: char) -> bool {
    !c.is_ascii()
        && (CodePointSetData::new::<Ideographic>().contains(c)
            || matches!(
                CodePointMapData::<Script>::new().get(c),
                Script::Han | Script::Hiragana | Script::Katakana
            ))
}

/// What sort of character a part is made of, to find where one part ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sort {
    Lower,
    Upper,
    /// A letter without case.
    Caseless,
    Digit,
    Unigram,
}

fn sort(c: char) -> Sort {
    if c.is_ascii_digit() {
        Sort::Digit
    } else if is_unigram(c) {
        Sort::Unigram
    } else if c.is_uppercase() {
        Sort::Upper
    } else if c.is_lowercase() {
        Sort::Lower
    } else {
        Sort::Caseless
    }
}

/// Whether a part ends between `before` and `c`, `after` being the character after `c`.
fn ends_between(before: char, c: char, after: Option<char>) -> bool {
    match (sort(before), sort(c)) {
        (Sort::Unigram, _) | (_, Sort::Unigram) | (Sort::Lower, Sort::Upper) => true,
        // `XMLHttp`: the last capital of a run of them begins the next part.
        (Sort::Upper, Sort::Upper) => after.is_some_and(|after| sort(after) == Sort::Lower),
        (Sort::Digit, other) | (other, Sort::Digit) => other != Sort::Digit,
        _ => false,
    }
}

/// The token of the run `run`, or `None` if it holds no letter or digit.
pub(crate) fn token(run: &str) -> Option<Token> {
    let words: Vec<Word> = run
        .split(|c: char| is_binding(c) && !is_joiner(c))
        .filter_map(word)
        .collect();
    Token::new(words)
}

/// The word `text`, which holds no mark but `_` and `-`.
fn word(text: &str) -> Option<Word> {
    let mut parts: Vec<Lexeme> = Vec::new();
    for piece in text.split(is_joiner) {
        split_parts(piece, &mut parts);
    }
    let whole = (parts.len() > 1)
        .then(|| text.chars().filter(|c| !is_joiner(*c)).collect::<String>())
        .and_then(|whole| Lexeme::new(&whole));
    Word::new(parts, whole)
}

/// Adds the parts of `piece`, which holds no mark at all, to `parts`.
fn split_parts(piece: &str, parts: &mut Vec<Lexeme>) {
    let mut start = 0;
    let mut chars = piece.char_indices().peekable();
    let mut before: Option<char> = None;
    let mut scanned = 0_usize;
    while let Some((at, c)) = chars.next() {
        scanned += 1;
        let after = chars.peek().map(|(_, after)| *after);
        if before.is_some_and(|before| ends_between(before, c, after)) {
            parts.extend(Lexeme::new(&piece[start..at]));
            start = at;
        }
        before = Some(c).filter(|c| is_lexeme_char(*c));
    }
    crate::count_steps(scanned);
    parts.extend(Lexeme::new(&piece[start..]));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lexeme::Lexemes;

    fn written(run: &str) -> String {
        let mut lexemes = Lexemes::default();
        if let Some(token) = token(run) {
            token.write(&mut lexemes);
        }
        lexemes.as_str().to_owned()
    }

    #[test]
    fn identifiers_are_their_parts_and_their_whole() {
        for identifier in [
            "getUserName",
            "get_user_name",
            "get-user-name",
            "GetUserName",
        ] {
            assert_eq!(
                written(identifier),
                "get user name -0 getusername",
                "{identifier}"
            );
        }
        assert_eq!(
            written("XMLHttpRequest"),
            "xml http request -0 xmlhttprequest"
        );
        assert_eq!(written("__init__"), "init");
    }

    #[test]
    fn versions_dois_and_files_are_their_words() {
        assert_eq!(written("v1.2.3"), "v 1 2 3 -0 v1 2 3");
        assert_eq!(
            written("10.1000/xyz123"),
            "10 1000 xyz 123 -0 10 1000 xyz123"
        );
        assert_eq!(written("README.md"), "readme md");
        assert_eq!(
            written("report_2026-12.pdf"),
            "report 2026 12 pdf -0 report202612 pdf"
        );
    }

    #[test]
    fn chinese_characters_and_kana_are_searched_one_by_one() {
        assert_eq!(written("東京都"), "東 京 都 -0 東京都");
        assert_eq!(written("python3教程"), "python 3 教 程 -0 python3教程");
        // Extension B, G and H, past the basic plane.
        assert_eq!(written("𠀀𠀁"), "𠀀 𠀁 -0 𠀀𠀁");
        assert_eq!(written("𰀀𰀁"), "𰀀 𰀁 -0 𰀀𰀁");
        assert_eq!(written("𱍐𱍑"), "𱍐 𱍑 -0 𱍐𱍑");
        assert_eq!(written("カタカナ"), "カ タ カ ナ -0 カタカナ");
    }

    #[test]
    fn a_run_of_marks_alone_has_no_token() {
        assert_eq!(token("...//--"), None);
        assert_eq!(written("ÉCOLE"), "école");
    }
}
