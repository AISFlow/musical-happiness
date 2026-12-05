//! What a search asks for, as the lexemes the index holds.

use std::collections::HashSet;
use std::fmt::Write as _;

use crate::lexeme::Lexeme;
use crate::token::{Term, Token};

/// What [`crate::analyze_query`] makes of what was typed: terms that a text must all
/// match. A term is matched by its parts next to each other in its order, or by its
/// words joined: `보고서작성` asks for (`보고서`, or `보고` then `서`) and `작성`, which
/// `보고서를 작성했다` and `보고서 작성` both match, and `getusername.md` and
/// `get_user_name.md` find each other.
///
/// It is never empty, and it holds lexemes only: no text of the query reaches a
/// `tsquery` but as a lexeme, which cannot be read as an operator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Query {
    /// At least one, each once.
    terms: Vec<Term>,
}

impl Query {
    /// The query of `tokens`, each term once; `None` without tokens.
    pub(crate) fn new(tokens: Vec<Token>) -> Option<Self> {
        let mut seen: HashSet<Term> = HashSet::with_capacity(tokens.len());
        let terms: Vec<Term> = tokens
            .into_iter()
            .map(Token::into_term)
            .filter(|term| seen.insert(term.clone()))
            .collect();
        (!terms.is_empty()).then_some(Self { terms })
    }

    /// The query as the text of a `tsquery`, to bind as `$1::tsquery` against a
    /// `to_tsvector('simple', …)` of [`crate::analyze`]'s lexemes made by the same
    /// [`crate::ANALYZER_VERSION`]: every term with `&`, a term's parts with `<->`, its
    /// joined form with `|`, each lexeme between quotes, as in
    /// `('보고서' | '보고' <-> '서') & '작성'`.
    pub fn tsquery(&self) -> String {
        let mut text = String::new();
        for (index, term) in self.terms.iter().enumerate() {
            if index > 0 {
                text.push_str(" & ");
            }
            write_term(&mut text, term);
        }
        text
    }
}

/// Writes `term` as a `tsquery` that `&` may join: in parentheses unless it is one
/// lexeme, its joined form first, as `('getusername' <-> 'md' | 'get' <-> 'user' <->
/// 'name' <-> 'md')`.
fn write_term(text: &mut String, term: &Term) {
    let grouped = term.joined.is_some() || term.parts.len() > 1;
    if grouped {
        text.push('(');
    }
    if let Some(joined) = &term.joined {
        write_phrase(text, joined);
        text.push_str(" | ");
    }
    write_phrase(text, &term.parts);
    if grouped {
        text.push(')');
    }
}

/// Writes `lexemes` as a phrase: each next to the one before (`<->`).
fn write_phrase(text: &mut String, lexemes: &[Lexeme]) {
    for (index, lexeme) in lexemes.iter().enumerate() {
        if index > 0 {
            text.push_str(" <-> ");
        }
        write_lexeme(text, lexeme);
    }
}

/// Writes `lexeme` between quotes. A lexeme is letters and digits, so nothing in it
/// needs an escape.
fn write_lexeme(text: &mut String, lexeme: &Lexeme) {
    write!(text, "'{}'", lexeme.as_str()).expect("writing to a String does not fail");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::token::Word;

    fn token(parts: &[&str], whole: Option<&str>) -> Token {
        let parts = parts
            .iter()
            .map(|part| Lexeme::new(part).expect("a part"))
            .collect();
        let word = Word::new(parts, whole.and_then(Lexeme::new)).expect("parts");
        Token::new(vec![word]).expect("a word")
    }

    #[test]
    fn the_terms_are_all_asked_for_and_a_whole_is_one_way_to_match() {
        let query = Query::new(vec![
            token(&["보고", "서"], Some("보고서")),
            token(&["작성"], None),
            token(&["v", "1", "2"], None),
        ])
        .expect("terms");
        assert_eq!(
            query.tsquery(),
            "('보고서' | '보고' <-> '서') & '작성' & ('v' <-> '1' <-> '2')"
        );
    }

    #[test]
    fn a_file_is_asked_for_by_its_parts_or_its_words_joined() {
        let lexemes = |words: &[&str]| -> Vec<Lexeme> {
            words
                .iter()
                .map(|word| Lexeme::new(word).expect("a word"))
                .collect()
        };
        let file = Token::new(vec![
            Word::new(
                lexemes(&["get", "user", "name"]),
                Lexeme::new("getusername"),
            )
            .expect("parts"),
            Word::single(lexemes(&["md"]).remove(0)),
        ])
        .expect("words");
        assert_eq!(
            Query::new(vec![file]).expect("a term").tsquery(),
            "('getusername' <-> 'md' | 'get' <-> 'user' <-> 'name' <-> 'md')"
        );
    }

    #[test]
    fn a_term_is_asked_for_once_and_nothing_is_no_query() {
        let query = Query::new(vec![token(&["작성"], None), token(&["작성"], None)]);
        assert_eq!(
            query.map(|query| query.tsquery()).as_deref(),
            Some("'작성'")
        );
        assert_eq!(Query::new(Vec::new()), None);
    }
}
