//! Words and tokens: the units the lexemes of a text come in, which the index lays out
//! and the query asks for alike.

use crate::lexeme::{Lexeme, Lexemes};

/// A word: its parts in the order of the text, and itself whole when that is not its
/// one part (`getUserName`: `get`, `user`, `name`, and `getusername`; `보고서`: `보고`,
/// `서`, and `보고서`; `뒷거래`, of whose parts only `거래` is kept: `거래`, and `뒷거래`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct Word {
    /// At least one.
    parts: Vec<Lexeme>,
    /// Never the one part itself.
    whole: Option<Lexeme>,
}

impl Word {
    /// The word of `parts`, with `whole` unless it is the one part itself; `None` without
    /// parts.
    pub(crate) fn new(parts: Vec<Lexeme>, whole: Option<Lexeme>) -> Option<Self> {
        if parts.is_empty() {
            return None;
        }
        let whole = whole.filter(|whole| !matches!(parts.as_slice(), [part] if part == whole));
        Some(Self { parts, whole })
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

    /// Lays the token out for the index: its parts, then, if a word of it has a whole,
    /// a gap and its joined form ([`Term`]), each one after another, so that a query
    /// finds either next to each other and nothing across the two. `getUserName.md` is
    /// `get user name md`, then `getusername md`: `getusername.md` and
    /// `get_user_name.md` find it alike, and `md/getusername.md` does not.
    pub(crate) fn write(&self, lexemes: &mut Lexemes) {
        for part in self.parts() {
            lexemes.push(part);
        }
        if let Some(joined) = self.joined() {
            lexemes.push_gap();
            for lexeme in joined {
                lexemes.push(lexeme);
            }
        }
    }

    /// What a query asks of the token: the same two forms the index holds.
    pub(crate) fn into_term(self) -> Term {
        Term {
            joined: self
                .joined()
                .map(|joined| joined.into_iter().cloned().collect()),
            parts: self.parts().cloned().collect(),
        }
    }

    /// Whether the token is one lexeme of one character: a syllable alone, as the
    /// dictionary reads a piece of a word it does not know (`다` and `솜` of `다솜`).
    pub(crate) fn is_one_character(&self) -> bool {
        matches!(
            self.words.as_slice(),
            [Word { parts, whole: None }]
                if matches!(parts.as_slice(), [one] if one.as_str().chars().count() == 1)
        )
    }

    /// Every lexeme of the token: the parts of its words, and their wholes.
    pub(crate) fn lexemes(&self) -> impl Iterator<Item = &Lexeme> {
        self.words
            .iter()
            .flat_map(|word| word.parts.iter().chain(&word.whole))
    }

    /// The parts of every word, one after another.
    fn parts(&self) -> impl Iterator<Item = &Lexeme> {
        self.words.iter().flat_map(|word| &word.parts)
    }

    /// The words one after another, each whole that has a whole; `None` if none has one.
    fn joined(&self) -> Option<Vec<&Lexeme>> {
        if self.words.iter().all(|word| word.whole.is_none()) {
            return None;
        }
        let mut joined = Vec::new();
        for word in &self.words {
            match &word.whole {
                Some(whole) => joined.push(whole),
                None => joined.extend(&word.parts),
            }
        }
        Some(joined)
    }
}

/// One term of a query: its parts next to each other and in order (`<->`), or, where a
/// word of it has a whole, its words next to each other with those words whole: the two
/// forms [`Token::write`] lays out in the index, each a phrase of its own.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct Term {
    /// At least one.
    pub(crate) parts: Vec<Lexeme>,
    /// At least one, and not `parts`.
    pub(crate) joined: Option<Vec<Lexeme>>,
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

    fn written(token: &Token) -> String {
        let mut written = Lexemes::default();
        token.write(&mut written);
        written.as_str().to_owned()
    }

    #[test]
    fn the_index_holds_the_parts_together_and_the_words_joined_after() {
        let file = Token::new(vec![
            word(&["get", "user", "name"], Some("getusername")),
            word(&["md"], None),
        ])
        .expect("words");
        assert_eq!(written(&file), "get user name md -0 getusername md");
        let identifier = Token::new(vec![word(&["get", "user"], Some("getuser"))]).expect("a word");
        assert_eq!(written(&identifier), "get user -0 getuser");
        let plain = Token::new(vec![word(&["readme"], None), word(&["md"], None)]).expect("words");
        assert_eq!(
            written(&plain),
            "readme md",
            "nothing to join, nothing twice"
        );
    }

    #[test]
    fn a_word_keeps_its_whole_unless_that_is_its_one_part() {
        assert_eq!(
            word(&["보고서"], Some("보고서")),
            Word::single(lexemes(&["보고서"]).remove(0)),
            "nothing twice"
        );
        let compound = Token::new(vec![word(&["거래"], Some("뒷거래"))]).expect("a word");
        assert_eq!(written(&compound), "거래 -0 뒷거래");
        assert_eq!(
            compound.into_term(),
            Term {
                parts: lexemes(&["거래"]),
                joined: Some(lexemes(&["뒷거래"])),
            }
        );
        assert_eq!(Word::new(Vec::new(), Lexeme::new("whole")), None);
        assert_eq!(Token::new(Vec::new()), None);
    }

    #[test]
    fn a_term_asks_for_the_parts_or_the_words_joined() {
        let one = Token::new(vec![word(&["보고", "서"], Some("보고서"))]).expect("a word");
        assert_eq!(
            one.into_term(),
            Term {
                parts: lexemes(&["보고", "서"]),
                joined: Some(lexemes(&["보고서"])),
            }
        );
        let many =
            Token::new(vec![word(&["v", "1"], Some("v1")), word(&["2"], None)]).expect("words");
        assert_eq!(
            many.into_term(),
            Term {
                parts: lexemes(&["v", "1", "2"]),
                joined: Some(lexemes(&["v1", "2"])),
            }
        );
        let plain = Token::new(vec![word(&["readme"], None), word(&["md"], None)]).expect("words");
        assert_eq!(plain.into_term().joined, None);
    }
}
