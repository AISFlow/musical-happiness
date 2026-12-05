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
/// a `to_tsvector('simple', …)` of the text's lexemes with the query's `tsquery`: every
/// term, by its whole anywhere, or by its parts one after another. Read from the
/// `tsquery` text, which holds nothing but terms, `&`, `|`, `<->` and quoted lexemes.
fn finds(query: &str, text: &str) -> bool {
    let lexemes = analyze(text);
    let positions: Vec<&str> = lexemes.as_str().split(' ').collect();
    let Some(tsquery) = tsquery(query) else {
        return false;
    };
    tsquery.split(" & ").all(|term| {
        let term = term.trim_start_matches('(').trim_end_matches(')');
        term.split(" | ").any(|alternative| {
            let parts: Vec<&str> = alternative
                .split(" <-> ")
                .map(|part| part.trim_matches('\''))
                .collect();
            positions.windows(parts.len()).any(|window| window == parts)
        })
    })
}
