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
/// `tsquery` but as a lexeme, which cannot be read as an operator. Nor is it ever too
/// long for PostgreSQL: what was typed is asked for up to 1,024 characters
/// ([`Query::is_cut`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Query {
    /// At least one, each once.
    clauses: Vec<Clause>,
    /// Whether all of what was typed is asked for.
    typed: Typed,
}

/// What a text must match of what was typed: one term, or the terms of a Korean word
/// the dictionary read in pieces, all of them or that word whole.
///
/// The dictionary reads a word with the words around it, and a word it does not know
/// it may read whole in one text and as pieces it knows in another: `다솜` is `다솜`
/// before `문서` and `다` and `솜` alone. What was typed is read alone, a text with what
/// it says, so a word typed alone that comes in pieces of which one is a syllable alone
/// asks for itself whole too (`('다솜' | '다' & '솜')`): a text read either way matches.
/// A word of longer pieces (`보고서작성`) is asked for by its terms alone, as
/// `보고서 작성` is.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct Clause {
    /// At least one.
    terms: Vec<Term>,
    /// The word whole, if it is asked for so too.
    whole: Option<Lexeme>,
}

impl Clause {
    /// The clauses of a word of `tokens`: one, its terms or `whole`, where there is a
    /// whole and more than one term; one a term otherwise.
    pub(crate) fn of_word(tokens: Vec<Token>, whole: Option<Lexeme>) -> Vec<Self> {
        let terms: Vec<Term> = tokens.into_iter().map(Token::into_term).collect();
        match whole {
            Some(whole) if terms.len() > 1 => vec![Self {
                terms,
                whole: Some(whole),
            }],
            _ => terms
                .into_iter()
                .map(|term| Self {
                    terms: vec![term],
                    whole: None,
                })
                .collect(),
        }
    }

    /// Every lexeme of the clause, in order: of every term its parts, then its joined
    /// form, then the word whole.
    fn lexemes(&self) -> impl Iterator<Item = &Lexeme> {
        self.terms
            .iter()
            .flat_map(|term| term.parts.iter().chain(term.joined.iter().flatten()))
            .chain(&self.whole)
    }
}

/// How much of what was typed a query asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Typed {
    /// All of it.
    Whole,
    /// Its first part, within [`MAX_QUERY_CHARS`].
    Cut,
}

/// The most characters of what was typed (made uniform) that a query asks for. A query
/// is a few words, and each character can add a lexeme to it: past about 15,000 in one
/// phrase PostgreSQL refuses to evaluate the `tsquery` (its stack runs out), and the
/// time it takes to read one grows faster than its length. Within this bound a phrase
/// has at most 1,024 parts and the query about two lexemes a character, which
/// PostgreSQL reads and evaluates in milliseconds; the analysis takes as little.
const MAX_QUERY_CHARS: usize = 1_024;

/// The most lexemes [`Query::rank_tsquery`] weighs: the words of a long sentence, which
/// is as many as ranking can tell apart, and few enough that weighing a row takes
/// microseconds however long the query.
pub const RANK_LEXEMES: usize = 32;

/// The most characters of what was typed, as it was typed, that are made uniform
/// before [`MAX_QUERY_CHARS`] is counted: four times as many, since making text uniform
/// composes at most three characters into one (a decomposed Hangul syllable, a letter
/// with two marks). A paste of a megabyte is cut here first and costs no more than this.
const MAX_TYPED_CHARS: usize = 4 * MAX_QUERY_CHARS;

/// `text` as it was typed, within [`MAX_TYPED_CHARS`] and cut as [`within_bound`] cuts:
/// what is made uniform of a query.
pub(crate) fn typed_within_bound(text: &str) -> (&str, Typed) {
    cut_at(text, MAX_TYPED_CHARS)
}

/// `text` within [`MAX_QUERY_CHARS`], and whether that is all of it: if not, the
/// words within the bound (those before the last space in it, unless a space follows
/// it), or, without a space, the characters up to the bound. What follows the bound
/// may be spaces only, which is all of it. A search box still searches the first part
/// of what is pasted into it.
pub(crate) fn within_bound(text: &str) -> (&str, Typed) {
    cut_at(text, MAX_QUERY_CHARS)
}

/// `text` within `bound` characters, cut as [`within_bound`] says.
fn cut_at(text: &str, bound: usize) -> (&str, Typed) {
    crate::count_steps(text.len().min(bound));
    let Some((end, _)) = text.char_indices().nth(bound) else {
        return (text, Typed::Whole);
    };
    let (head, rest) = text.split_at(end);
    if rest.trim().is_empty() {
        return (head, Typed::Whole);
    }
    if rest.starts_with(char::is_whitespace) {
        return (head, Typed::Cut);
    }
    let words = head
        .rfind(char::is_whitespace)
        .map(|space| &head[..space])
        .filter(|words| !words.trim().is_empty());
    (words.unwrap_or(head), Typed::Cut)
}

impl Query {
    /// The query of `tokens`, each term once, of `typed` (all of what was typed or its
    /// first part); `None` without tokens.
    #[cfg(test)]
    pub(crate) fn new(tokens: Vec<Token>, typed: Typed) -> Option<Self> {
        let clauses = tokens
            .into_iter()
            .flat_map(|token| Clause::of_word(vec![token], None))
            .collect();
        Self::of_clauses(clauses, typed)
    }

    /// The query of `clauses`, each once, of `typed`; `None` without clauses.
    pub(crate) fn of_clauses(clauses: Vec<Clause>, typed: Typed) -> Option<Self> {
        crate::count_steps(clauses.len());
        let mut seen: HashSet<Clause> = HashSet::with_capacity(clauses.len());
        let clauses: Vec<Clause> = clauses
            .into_iter()
            .filter(|clause| seen.insert(clause.clone()))
            .collect();
        (!clauses.is_empty()).then_some(Self { clauses, typed })
    }

    /// Whether what was typed was longer than a query asks for (1,024 characters), so
    /// that only its words before that are asked for: a search can say so.
    pub fn is_cut(&self) -> bool {
        self.typed == Typed::Cut
    }

    /// The lexemes the query asks for, each once, in the order typed: of every term its
    /// parts, then its joined form, and after the terms of a word asked for whole too,
    /// the word whole.
    pub fn lexemes(&self) -> impl Iterator<Item = &str> {
        let mut seen: HashSet<&str> = HashSet::new();
        self.clauses
            .iter()
            .flat_map(Clause::lexemes)
            .map(Lexeme::as_str)
            .filter(move |lexeme| seen.insert(lexeme))
    }

    /// The query a search ranks what it found with, as the text of a `tsquery`: the
    /// first [`RANK_LEXEMES`] of [`Query::lexemes`], any of them (`|`). PostgreSQL's
    /// `ts_rank` of a query of only `|` weighs each lexeme once against the vector, so its
    /// time grows with the lexemes asked for and their positions, never with their pairs
    /// as for `&` or `ts_rank_cd`'s extents: at the 1,024 characters of a query written to
    /// match a text, `ts_rank_cd` takes 70 seconds a row (#220, R2-F8). Matching stays
    /// with [`Query::tsquery`]: this weighs only what matched.
    pub fn rank_tsquery(&self) -> String {
        let mut text = String::new();
        for (index, lexeme) in self.lexemes().take(RANK_LEXEMES).enumerate() {
            if index > 0 {
                text.push_str(" | ");
            }
            write!(text, "'{lexeme}'").expect("writing to a String does not fail");
        }
        text
    }

    /// The query as the text of a `tsquery`, to bind as `$1::tsquery` against a
    /// `to_tsvector('simple', …)` of [`crate::analyze`]'s lexemes made by the same
    /// [`crate::ANALYZER_VERSION`]: every term with `&`, a term's parts with `<->`, its
    /// joined form with `|`, each lexeme between quotes, as in
    /// `('보고서' | '보고' <-> '서') & '작성'`; a word asked for whole too is that word
    /// or its terms, as in `('다솜' | '다' & '솜') & '문서'`.
    pub fn tsquery(&self) -> String {
        crate::count_steps(self.clauses.len());
        let mut text = String::new();
        for (index, clause) in self.clauses.iter().enumerate() {
            if index > 0 {
                text.push_str(" & ");
            }
            write_clause(&mut text, clause);
        }
        text
    }
}

/// Writes `clause` as a `tsquery` that `&` may join: its one term, or its word whole or
/// all of its terms, in parentheses.
fn write_clause(text: &mut String, clause: &Clause) {
    let Some(whole) = &clause.whole else {
        for (index, term) in clause.terms.iter().enumerate() {
            if index > 0 {
                text.push_str(" & ");
            }
            write_term(text, term);
        }
        return;
    };
    text.push('(');
    write_lexeme(text, whole);
    text.push_str(" | ");
    for (index, term) in clause.terms.iter().enumerate() {
        if index > 0 {
            text.push_str(" & ");
        }
        write_term(text, term);
    }
    text.push(')');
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
        let query = Query::new(
            vec![
                token(&["보고", "서"], Some("보고서")),
                token(&["작성"], None),
                token(&["v", "1", "2"], None),
            ],
            Typed::Whole,
        )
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
            Query::new(vec![file], Typed::Whole)
                .expect("a term")
                .tsquery(),
            "('getusername' <-> 'md' | 'get' <-> 'user' <-> 'name' <-> 'md')"
        );
    }

    #[test]
    fn a_query_ranks_with_its_first_lexemes_any_of_them() {
        let query = Query::new(
            vec![
                token(&["보고", "서"], Some("보고서")),
                token(&["작성"], None),
                token(&["보고"], None),
            ],
            Typed::Whole,
        )
        .expect("terms");
        assert_eq!(query.rank_tsquery(), "'보고' | '서' | '보고서' | '작성'");
        let many: Vec<Token> = (0..100)
            .map(|index| token(&[&format!("w{index}")], None))
            .collect();
        let query = Query::new(many, Typed::Whole).expect("terms");
        assert_eq!(query.lexemes().count(), 100, "every lexeme is matched");
        let rank = query.rank_tsquery();
        assert_eq!(rank.matches(" | ").count() + 1, RANK_LEXEMES, "{rank}");
        assert!(
            rank.starts_with("'w0' | 'w1'") && !rank.contains("w32"),
            "{rank}"
        );
    }

    #[test]
    fn a_term_is_asked_for_once_and_nothing_is_no_query() {
        let query = Query::new(
            vec![token(&["작성"], None), token(&["작성"], None)],
            Typed::Whole,
        );
        assert_eq!(
            query.map(|query| query.tsquery()).as_deref(),
            Some("'작성'")
        );
        assert_eq!(Query::new(Vec::new(), Typed::Whole), None);
    }

    #[test]
    fn what_was_typed_is_cut_before_it_is_made_uniform() {
        let pasted = format!("{} 끝", "가".repeat(MAX_TYPED_CHARS));
        let (head, typed) = typed_within_bound(&pasted);
        assert_eq!(
            (head.chars().count(), typed),
            (MAX_TYPED_CHARS, Typed::Cut),
            "a paste past the bound is cut at it"
        );
        let short = "보고서 작성";
        assert_eq!(typed_within_bound(short), (short, Typed::Whole));
    }

    #[test]
    fn what_was_typed_is_asked_for_up_to_the_bound_and_cut_between_words() {
        let at = "가".repeat(MAX_QUERY_CHARS);
        assert_eq!(
            within_bound(&at),
            (at.as_str(), Typed::Whole),
            "at the bound"
        );
        let past = format!("{at}나");
        assert_eq!(
            within_bound(&past),
            (at.as_str(), Typed::Cut),
            "no space: at the bound"
        );
        let words = format!("{} {}", "보고서".repeat(300), "작성".repeat(200));
        assert_eq!(
            within_bound(&words),
            ("보고서".repeat(300).as_str(), Typed::Cut),
            "before the last space"
        );
        let ended = format!("{at} 나");
        assert_eq!(
            within_bound(&ended),
            (at.as_str(), Typed::Cut),
            "a word that ends at the bound is kept"
        );
        let trailing = format!("{at}   ");
        assert_eq!(
            within_bound(&trailing),
            (at.as_str(), Typed::Whole),
            "spaces after the bound are nothing cut"
        );
        let spaced = format!(" {}", "가".repeat(MAX_QUERY_CHARS));
        assert_eq!(
            within_bound(&spaced).0.chars().count(),
            MAX_QUERY_CHARS,
            "a space before nothing is no place to cut"
        );
    }
}
