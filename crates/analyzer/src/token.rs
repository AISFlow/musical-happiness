//! Words and tokens: the units the lexemes of a text come in, which the index lays out
//! and the query asks for alike.

use crate::lexeme::{Lexeme, Lexemes};

/// A word: its parts in the order of the text, and itself whole when it has more than
/// one part (`getUserName`: `get`, `user`, `name`, and `getusername`; `보고서`: `보고`,
/// `서`, and `보고서`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct Word {
    /// At least one.
    parts: Vec<Lexeme>,
    /// Never the one part itself.
    whole: Option<Lexeme>,
}

impl Word {
    /// The word of `parts`, with `whole` if there is more than one part; `None` without
    /// parts.
    pub(crate) fn new(parts: Vec<Lexeme>, whole: Option<Lexeme>) -> Option<Self> {
        match parts.len() {
            0 => None,
            1 => Some(Self { parts, whole: None }),
            _ => Some(Self { parts, whole }),
        }
    }

    /// The word of one lexeme.
    pub(crate) fn single(lexeme: Lexeme) -> Self {
        Self {
            parts: vec![lexeme],
            whole: None,
        }
    }
}

/// A token: the words that are searched for together. A Korean morpheme is a token of
/// one word; a run of other scripts between spaces (`v1.2.3`, `README.md`,
/// `10.1000/xyz123`) is one token of its words.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct Token {
    /// At least one.
    words: Vec<Word>,
}

impl Token {
    /// The token of `words`; `None` without words.
    pub(crate) fn new(words: Vec<Word>) -> Option<Self> {
        (!words.is_empty()).then_some(Self { words })
    }

    /// Lays the token out for the index: the parts of every word one after another, so
    /// that a query finds them next to each other, then each word whole.
    pub(crate) fn write(&self, lexemes: &mut Lexemes) {
        for part in self.words.iter().flat_map(|word| &word.parts) {
            lexemes.push(part);
        }
        for whole in self.words.iter().filter_map(|word| word.whole.as_ref()) {
            lexemes.push(whole);
        }
    }

    /// What a query asks of the token: its parts next to each other, or, for a token of
    /// one word, that word whole.
    pub(crate) fn into_term(self) -> Term {
        match <[Word; 1]>::try_from(self.words) {
            Ok([word]) => Term {
                parts: word.parts,
                whole: word.whole,
            },
            Err(words) => Term {
                parts: words.into_iter().flat_map(|word| word.parts).collect(),
                whole: None,
            },
        }
    }
}

/// One term of a query: its parts next to each other and in order (`<->`), or its whole.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct Term {
    /// At least one.
    pub(crate) parts: Vec<Lexeme>,
    pub(crate) whole: Option<Lexeme>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lexemes(words: &[&str]) -> Vec<Lexeme> {
        words
            .iter()
            .map(|word| Lexeme::new(word).expect("a word"))
            .collect()
    }

    fn word(parts: &[&str], whole: Option<&str>) -> Word {
        Word::new(lexemes(parts), whole.and_then(Lexeme::new)).expect("parts")
    }

    #[test]
    fn the_index_holds_the_parts_together_and_the_wholes_after() {
        let token = Token::new(vec![
            word(&["get", "user"], Some("getuser")),
            word(&["v", "2"], Some("v2")),
        ])
        .expect("words");
        let mut written = Lexemes::default();
        token.write(&mut written);
        assert_eq!(written.as_str(), "get user v 2 getuser v2");
    }

    #[test]
    fn a_word_of_one_part_has_no_whole() {
        assert_eq!(
            word(&["보고서"], Some("보고서")),
            Word::single(lexemes(&["보고서"]).remove(0))
        );
        assert_eq!(Word::new(Vec::new(), Lexeme::new("whole")), None);
        assert_eq!(Token::new(Vec::new()), None);
    }

    #[test]
    fn a_term_takes_a_lone_word_whole_and_the_parts_of_many() {
        let one = Token::new(vec![word(&["보고", "서"], Some("보고서"))]).expect("a word");
        assert_eq!(
            one.into_term(),
            Term {
                parts: lexemes(&["보고", "서"]),
                whole: Lexeme::new("보고서"),
            }
        );
        let many =
            Token::new(vec![word(&["v", "1"], Some("v1")), word(&["2"], None)]).expect("words");
        assert_eq!(
            many.into_term(),
            Term {
                parts: lexemes(&["v", "1", "2"]),
                whole: None,
            }
        );
    }
}
