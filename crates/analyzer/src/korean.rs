//! The words of Korean: its morphemes, as the ko-dic dictionary finds them.
//!
//! A span of Korean (`보고서를 작성했습니다`) is segmented as one sentence, so that each
//! word is read with the words around it, and only the morphemes that carry what the
//! text is about are kept: nouns, numerals, the stems of verbs and
//! adjectives, roots and adverbs. Particles, endings, suffixes, the copula, auxiliary
//! verbs, pronouns, determiners and bound nouns go. A conjugated form gives its stem
//! (`도와` gives `돕`), and a compound noun its parts and itself
//! (`대학교` gives `대`, `학교` and `대학교`).

use std::borrow::Cow;
use std::collections::HashSet;
use std::ops::Range;

use lindera::token::Token as Segment;

use crate::dictionary::SEGMENTER;
use crate::lexeme::Lexeme;
use crate::token::{Token, Word};

/// Where the dictionary's details of a morpheme keep its part of speech (`NNG`, or
/// `VV+EP` for a form of more than one morpheme).
const PART_OF_SPEECH: usize = 0;
/// Where they keep its type: `Compound`, `Inflect`, `Preanalysis`, or `*`.
const TYPE: usize = 4;
/// Where they keep what it is made of, for a type other than `*`:
/// `보고/NNG/*+서/NNG/*`.
const EXPRESSION: usize = 7;

/// The parts of speech kept (the tags of mecab-ko-dic): general and proper nouns, nouns
/// of units, numerals, verbs, adjectives, adverbs, roots, Chinese characters, foreign
/// words and numbers, and what the dictionary does not know.
const KEPT: [&str; 13] = [
    "NNG", "NNP", "NNBC", "NR", "VV", "VA", "MAG", "XR", "SH", "SL", "SN", "UNKNOWN", "UNK",
];

fn is_kept(part_of_speech: &str) -> bool {
    KEPT.contains(&part_of_speech)
}

/// One morpheme of what a form of the dictionary is made of: `보고/NNG/*`.
fn morpheme(expression_part: &str) -> Option<(&str, &str)> {
    let mut fields = expression_part.splitn(3, '/');
    let surface = fields.next().filter(|surface| !surface.is_empty())?;
    let part_of_speech = fields.next()?;
    Some((surface, part_of_speech))
}

/// What every span is analyzed with after it: a space and `등` ("and so on"), so that
/// its last word is read as a word inside a sentence, as most words of a text are. At
/// the end of a text a noun can read as a verb and its ending (`보고서` as `보` and
/// `고서`), and an unspaced compound can split elsewhere (`고객문의` as `고객`, `문` and
/// a particle). The morphemes of this continuation are not kept.
const CONTINUATION: &str = " 등";

/// Which readings of a span its tokens come from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Readings {
    /// The best reading: what a query asks for.
    Best,
    /// The best reading, then what the next best reads otherwise: what the index holds,
    /// so that a text whose best reading differs from a query's in one place
    /// (`협력사는` as `협력`, `살`; `협력사` as `협`, `력사`) is found by either.
    BestAndNext,
}

/// Adds the tokens of the span of Korean `span` to `tokens`, in the order of the text:
/// those of its best reading, and with [`Readings::BestAndNext`] after them those of
/// the next best that the best has not. `after` is the character of another script the
/// span follows without a space: it is read before the span, so that a particle on a
/// foreign word (`fvoci의`) is read as one, not as a noun at the start of a sentence.
///
/// # Panics
///
/// Never, with lindera 7.3.0: its segmentation has no way to fail.
pub(crate) fn tokens(span: &str, after: Option<char>, readings: Readings, tokens: &mut Vec<Token>) {
    let mut sentence = String::with_capacity(4 + span.len() + CONTINUATION.len());
    sentence.extend(after);
    let start = sentence.len();
    sentence.push_str(span);
    sentence.push_str(CONTINUATION);
    let within = start..start + span.len();
    let sentence = Cow::Owned(sentence);
    // The best reading is taken from the same search for both, so that a query reads
    // a text as the index read it.
    let count = match readings {
        Readings::Best => 1,
        Readings::BestAndNext => 2,
    };
    let mut results = SEGMENTER
        .segment_nbest(sentence, count, true, None)
        .expect("lindera 7.3.0 segments any text: its segmentation returns no error")
        .into_iter();
    let Some((best, _)) = results.next() else {
        return;
    };
    let from = tokens.len();
    read(best, &within, tokens);
    let mut seen: HashSet<Token> = tokens[from..].iter().cloned().collect();
    let mut next = Vec::new();
    for (other, _) in results {
        read(other, &within, &mut next);
    }
    tokens.extend(next.into_iter().filter(|token| seen.insert(token.clone())));
}

/// Adds the tokens of the morphemes `segments` that begin `within` the span (not in
/// the character before it or in the [`CONTINUATION`]) to `tokens`.
fn read(segments: Vec<Segment<'_>>, within: &Range<usize>, tokens: &mut Vec<Token>) {
    for mut segment in segments {
        if within.contains(&segment.byte_start) {
            read_one(&mut segment, tokens);
        }
    }
}

/// Adds the tokens of the morpheme `segment` to `tokens`, if it is one that is kept.
fn read_one(segment: &mut Segment<'_>, tokens: &mut Vec<Token>) {
    let surface = segment.surface.to_string();
    let details: Vec<&str> = segment.details_iter().collect();
    let detail = |index: usize| details.get(index).copied().unwrap_or("*");
    let part_of_speech = detail(PART_OF_SPEECH);
    let expression = detail(EXPRESSION);
    let morphemes: Option<Vec<(&str, &str)>> = (expression != "*")
        .then(|| expression.split('+').map(morpheme).collect::<Option<_>>())
        .flatten();
    let kept = |morphemes: &[(&str, &str)]| -> Vec<Lexeme> {
        morphemes
            .iter()
            .filter(|(_, part_of_speech)| is_kept(part_of_speech))
            .filter_map(|(surface, _)| Lexeme::new(surface))
            .collect()
    };
    let single = |lexeme: Lexeme| Token::new(vec![Word::single(lexeme)]);
    match morphemes {
        // A compound noun: its parts, and itself whole.
        Some(morphemes) if detail(TYPE) == "Compound" && is_kept(part_of_speech) => {
            let word = Word::new(kept(&morphemes), Lexeme::new(&surface))
                .or_else(|| Lexeme::new(&surface).map(Word::single));
            tokens.extend(word.and_then(|word| Token::new(vec![word])));
        }
        // A conjugated form: the stems it is made of.
        Some(morphemes) => tokens.extend(kept(&morphemes).into_iter().filter_map(single)),
        None if is_kept(part_of_speech) => tokens.extend(Lexeme::new(&surface).and_then(single)),
        None => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lexeme::Lexemes;

    fn written(span: &str) -> String {
        let mut found = Vec::new();
        tokens(span, None, Readings::Best, &mut found);
        let mut lexemes = Lexemes::default();
        for token in &found {
            token.write(&mut lexemes);
        }
        lexemes.as_str().to_owned()
    }

    #[test]
    fn particles_and_endings_go_and_stems_stay() {
        assert_eq!(written("보고서를"), "보고 서 -0 보고서");
        assert_eq!(
            written("보고서"),
            "보고 서 -0 보고서",
            "at the end of a text too"
        );
        assert_eq!(written("작성했습니다"), "작성");
        assert_eq!(written("찾았다"), "찾");
    }

    #[test]
    fn a_morpheme_of_an_expression_is_its_surface_and_its_tag() {
        assert_eq!(morpheme("보고/NNG/*"), Some(("보고", "NNG")));
        assert_eq!(morpheme("하/XSV"), Some(("하", "XSV")));
        assert_eq!(morpheme("/NNG/*"), None);
        assert_eq!(morpheme("보고"), None);
    }
}
