//! The analysis as the index and the search rely on it: Korean and mixed texts as they
//! are stored, what a query asks for, input that tries to break it, and the round trip
//! through PostgreSQL's `to_tsvector('simple', …)` and `tsquery`.

mod golden;
mod hostile;
mod mixed;
mod postgres;

use fvoci_analyzer::{analyze, analyze_query};

/// The `tsquery` text of what was typed, or `None` if nothing of it is searched for.
fn tsquery(text: &str) -> Option<String> {
    analyze_query(text).map(|query| query.tsquery())
}

/// Whether the query typed as `query` finds the text `text`, as PostgreSQL would find
/// the `tsvector` of the text's best reading and what the next adds, one after the
/// other (`||`), with the query's `tsquery`: every term (`&`), by any of its forms
/// (`|`), a phrase by its lexemes one after another (`<->`). Read from the `tsquery`
/// text, which holds nothing but quoted lexemes, `&`, `|`, `<->` and parentheses.
fn finds(query: &str, text: &str) -> bool {
    let analysis = analyze(text);
    let positions: Vec<&str> = analysis
        .best
        .as_str()
        .split_whitespace()
        .chain(analysis.added.as_str().split_whitespace())
        .collect();
    let Some(tsquery) = tsquery(query) else {
        return false;
    };
    let mut tokens = tsquery
        .split_whitespace()
        .flat_map(|token| {
            let opened = token.len() - token.trim_start_matches('(').len();
            let closed = token.len() - token.trim_end_matches(')').len();
            let inner = &token[opened..token.len() - closed];
            std::iter::repeat_n("(", opened)
                .chain(std::iter::once(inner))
                .chain(std::iter::repeat_n(")", closed))
        })
        .peekable();
    let found = matches_any(&mut tokens, &positions);
    assert!(tokens.next().is_none(), "the whole of {tsquery} is read");
    found
}

/// `a | b | …` of [`matches_all`]s.
fn matches_any<'a>(
    tokens: &mut std::iter::Peekable<impl Iterator<Item = &'a str>>,
    positions: &[&str],
) -> bool {
    let mut found = matches_all(tokens, positions);
    while tokens.next_if_eq(&"|").is_some() {
        found |= matches_all(tokens, positions);
    }
    found
}

/// `a & b & …` of phrases or groups.
fn matches_all<'a>(
    tokens: &mut std::iter::Peekable<impl Iterator<Item = &'a str>>,
    positions: &[&str],
) -> bool {
    let mut found = matches_one(tokens, positions);
    while tokens.next_if_eq(&"&").is_some() {
        found &= matches_one(tokens, positions);
    }
    found
}

/// A group in parentheses, or a phrase: lexemes one after another (`<->`).
fn matches_one<'a>(
    tokens: &mut std::iter::Peekable<impl Iterator<Item = &'a str>>,
    positions: &[&str],
) -> bool {
    if tokens.next_if_eq(&"(").is_some() {
        let found = matches_any(tokens, positions);
        assert_eq!(tokens.next(), Some(")"), "a group is closed");
        return found;
    }
    let mut phrase = vec![tokens.next().expect("a lexeme").trim_matches('\'')];
    while tokens.next_if_eq(&"<->").is_some() {
        phrase.push(tokens.next().expect("a lexeme").trim_matches('\''));
    }
    positions
        .windows(phrase.len())
        .any(|window| window == phrase)
}
