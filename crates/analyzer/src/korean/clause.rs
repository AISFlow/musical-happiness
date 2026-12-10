//! The clauses of a query of Korean: a word between spaces at a time, asked for as the
//! index reads it in a text too ([`Clause`]).

use super::{ParsedSegment, SEGMENTER, is_kept, parse_within, read, sentence_of};
use crate::lexeme::Lexeme;
use crate::query::Clause;
use crate::token::Token;

/// Adds the clauses of a query of the span of Korean `span` to `clauses`, in the order
/// of the text: the tokens of its best reading, as [`super::tokens`] reads them, a word
/// between spaces at a time. A word read as two tokens or more, one of them a syllable
/// alone, of morphemes kept next to each other, is asked for whole too ([`Clause`]):
/// those morphemes as one, as the dictionary may read them in a text.
///
/// # Panics
///
/// Never, with lindera 7.3.0: its segmentation has no way to fail.
pub(crate) fn clauses(span: &str, after: Option<char>, clauses: &mut Vec<Clause>) {
    let (sentence, within) = sentence_of(span, after);
    crate::count_steps(span.len());
    let mut results = SEGMENTER
        .segment_nbest(sentence, 1, true, None)
        .expect("lindera 7.3.0 segments any text: its segmentation returns no error")
        .into_iter();
    let Some((best_raw, _)) = results.next() else {
        return;
    };
    let best = parse_within(best_raw, &within);
    crate::count_steps(best.len());
    for word in best.split(|segment| segment.surface.trim().is_empty()) {
        let mut start = 0;
        for end in 1..=word.len() {
            // A gap between two segments is a space the dictionary did not segment.
            if end == word.len() || word[end - 1].byte_end != word[end].byte_start {
                clause_of_word(&word[start..end], clauses);
                start = end;
            }
        }
    }
}

/// Adds the clauses of the segments of one word, `word`, to `clauses`.
fn clause_of_word(word: &[ParsedSegment], clauses: &mut Vec<Clause>) {
    let mut tokens = Vec::new();
    read(word, &mut tokens);
    let pieces = tokens.len() > 1 && tokens.iter().any(Token::is_one_character);
    let whole = if pieces {
        let first = word.iter().position(yields);
        let last = word.iter().rposition(yields);
        // Pieces next to each other: a particle between two (`을를이가`) is no word.
        first
            .zip(last)
            .map(|(first, last)| &word[first..=last])
            .filter(|kept| kept.iter().all(yields))
            .and_then(|kept| {
                let surface: String = kept
                    .iter()
                    .map(|segment| segment.surface.as_str())
                    .collect();
                Lexeme::new(&surface)
            })
    } else {
        None
    };
    clauses.extend(Clause::of_word(tokens, whole));
}

/// Whether `segment` gives the reading a lexeme of its own, or of what it is made of.
fn yields(segment: &ParsedSegment) -> bool {
    is_kept(&segment.pos)
        || segment
            .expression_parts()
            .is_some_and(|parts| parts.iter().any(|(_, pos)| is_kept(pos)))
}
