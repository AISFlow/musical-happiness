//! The words of Korean: its morphemes, as the ko-dic dictionary finds them.
//!
//! A span of Korean (`보고서를 작성했습니다`) is segmented as one sentence, so that each
//! word is read with the words around it, and only the morphemes that carry what the
//! text is about are kept: nouns, numerals, the stems of verbs and
//! adjectives, roots and adverbs. Particles, endings, suffixes, the copula, auxiliary
//! verbs, pronouns, determiners and bound nouns go. A conjugated form gives its stem
//! (`도와` gives `돕`), and a compound noun its parts and itself
//! (`대학교` gives `대`, `학교` and `대학교`).
//!
//! For the index, the reading the dictionary ranks next adds its nouns of two syllables
//! or more that the best reading of the text has not: `협력사` reads best as `협`,
//! `력사`, and next as `협력`, `사`, so `협력` finds it. The rest of that reading is more
//! often a piece of a word than a word (`보` of `보고서`, `인하` of `확인하세요`, `포` of
//! `배포`), and found more texts that were not asked for than ones that were.

use std::borrow::Cow;
use std::collections::HashSet;
use std::ops::Range;

use lindera::token::Token as Segment;

use crate::dictionary::SEGMENTER;
use crate::lexeme::Lexeme;
use crate::query::Clause;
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

/// Noun-attaching prefixes that negate or invert the following noun (`비공개`, `불가능`,
/// `무효`, `미완성`, `부적합`, `반사회`, `탈원전`, `역차별`). Never dropped on their own
/// when tagged as a noun prefix (`XPN`).
const NEGATING_PREFIXES: [&str; 8] = ["비", "불", "부", "무", "미", "반", "탈", "역"];

/// Number of N-best readings inspected for the index when recovering nouns and
/// particle-fused compounds (`협력사는/도/만/이다` reaches rank 4 on `협력사이다`).
const INDEX_NBEST: usize = 4;

fn is_kept(part_of_speech: &str) -> bool {
    KEPT.contains(&part_of_speech)
}

/// Parts of speech kept inside a `Compound` expression: everything in [`KEPT`] plus noun
/// prefixes (`XPN`) and pronouns (`NP`), so a compound's prefix or pronoun never falls away.
fn is_kept_in_compound(part_of_speech: &str) -> bool {
    is_kept(part_of_speech) || matches!(part_of_speech, "XPN" | "NP")
}

/// Whether `pos` is a noun or root that an immediately adjacent prefix (`XPN`) or pronoun
/// (`NP`) attaches to (`비공개`, `불가능`, `우리나라`, `신제품`).
fn is_prefix_target(part_of_speech: &str) -> bool {
    matches!(part_of_speech, "NNG" | "NNP" | "XR")
}

/// Whether `seg` is a Korean nominal particle (`J*`, excluding the sentence-ending polite
/// particle `요`) or copula (`VCP*`).
fn is_nominal_particle_or_copula(seg: &ParsedSegment) -> bool {
    (seg.pos.starts_with('J') && seg.surface != "요") || seg.pos.starts_with("VCP")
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

/// The parts of speech of the next reading that the index adds: general and proper
/// nouns.
const ADDED: [&str; 2] = ["NNG", "NNP"];

/// The fewest syllables of a noun of the next reading that the index adds.
const ADDED_SYLLABLES: usize = 2;

/// Parts of speech that may appear inside a particle-fused compound noun run (must start
/// with `NNG` or `NNP`; trailing 1-syllable `사` is often tagged `NR` by `mecab-ko-dic`).
const FUSED_PART_POS: [&str; 3] = ["NNG", "NNP", "NR"];

/// Minimum total syllables of a particle-fused compound recovered from an N-best reading.
const FUSED_COMPOUND_MIN_SYLLABLES: usize = 3;

/// Owned view of one `lindera` segment inside the span being analyzed.
struct ParsedSegment {
    surface: String,
    pos: String,
    kind: String,
    expression: String,
    byte_start: usize,
    byte_end: usize,
}

impl ParsedSegment {
    fn from_segment(segment: &mut Segment<'_>) -> Self {
        let surface = segment.surface.to_string();
        let byte_start = segment.byte_start;
        let byte_end = segment.byte_end;
        let details: Vec<&str> = segment.details_iter().collect();
        let detail = |index: usize| details.get(index).copied().unwrap_or("*");
        Self {
            surface,
            pos: detail(PART_OF_SPEECH).to_owned(),
            kind: detail(TYPE).to_owned(),
            expression: detail(EXPRESSION).to_owned(),
            byte_start,
            byte_end,
        }
    }

    fn expression_parts(&self) -> Option<Vec<(&str, &str)>> {
        (self.expression != "*")
            .then(|| {
                self.expression
                    .split('+')
                    .map(morpheme)
                    .collect::<Option<_>>()
            })
            .flatten()
    }
}

/// Adds the tokens of the best reading of the span of Korean `span` to `tokens`, in the
/// order of the text, and with `added` the nouns of two syllables or more of the next
/// reading plus particle-fused compound parts recovered from N-best readings. `after` is
/// the character of another script the span follows without a space: it is read before
/// the span, so that a particle on a foreign word (`fvoci의`) is read as one, not as a
/// noun at the start of a sentence.
///
/// # Panics
///
/// Never, with lindera 7.3.0: its segmentation has no way to fail.
pub(crate) fn tokens(
    span: &str,
    after: Option<char>,
    tokens: &mut Vec<Token>,
    added: Option<&mut Vec<Lexeme>>,
) {
    let (sentence, within) = sentence_of(span, after);
    let start = within.start;
    crate::count_steps(span.len());
    // The best reading is taken from the same search for both, so that a query reads
    // a text as the index read it.
    let count = if added.is_some() { INDEX_NBEST } else { 1 };
    let mut results = SEGMENTER
        .segment_nbest(sentence, count, true, None)
        .expect("lindera 7.3.0 segments any text: its segmentation returns no error")
        .into_iter();
    let Some((best_raw, _)) = results.next() else {
        return;
    };
    let best = parse_within(best_raw, &within);
    crate::count_steps(best.len());
    read(&best, tokens);
    let Some(added) = added else {
        return;
    };
    let best_particle_starts = particle_boundaries(&best);
    for (rank, (alt_raw, _)) in results.enumerate() {
        let alt = parse_within(alt_raw, &within);
        crate::count_steps(alt.len());
        if rank == 0 {
            collect_next_reading_nouns(&alt, added);
        }
        collect_particle_fused_compounds(&alt, &best_particle_starts, added);
    }
    if span.contains(' ') {
        recover_sentence_fused_compounds(span, start, &best_particle_starts, added);
    }
}

/// Adds the clauses of a query of the span of Korean `span` to `clauses`, in the order
/// of the text: the tokens of its best reading, as [`tokens`] reads them, a word between
/// spaces at a time. A word read as two tokens or more, one of them a syllable alone, of
/// morphemes kept next to each other, is asked for whole too ([`Clause`]): those
/// morphemes as one, as the dictionary may read them in a text.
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

/// The sentence a span is read in: the character of another script it follows, the
/// span, and [`CONTINUATION`]; and where the span is in it.
fn sentence_of(span: &str, after: Option<char>) -> (Cow<'static, str>, Range<usize>) {
    let mut sentence = String::with_capacity(4 + span.len() + CONTINUATION.len());
    sentence.extend(after);
    let start = sentence.len();
    sentence.push_str(span);
    sentence.push_str(CONTINUATION);
    (Cow::Owned(sentence), start..start + span.len())
}

/// For multi-word Korean spans, sentence-level N-best slots can be consumed by ambiguity in
/// other words before reaching a particle-fused compound like `협력사는`. Re-runs N-best
/// per bounded eojeol (`4..=12` syllables) only when the best reading found no nominal
/// particle inside that eojeol.
fn recover_sentence_fused_compounds(
    span: &str,
    span_start: usize,
    best_particle_starts: &HashSet<usize>,
    added: &mut Vec<Lexeme>,
) {
    let mut offset = 0_usize;
    for word in span.split(' ') {
        let word_offset = offset;
        offset = offset.saturating_add(word.len() + 1);
        let chars = word.chars().count();
        if !(4..=12).contains(&chars) {
            continue;
        }
        let range = (span_start + word_offset)..(span_start + word_offset + word.len());
        if best_particle_starts.iter().any(|pos| range.contains(pos)) {
            continue;
        }
        let mut buf = String::with_capacity(word.len() + 1);
        buf.push_str(word);
        buf.push('.');
        let word_within = 0..word.len();
        crate::count_steps(word.len());
        let no_particles = HashSet::new();
        for (alt_raw, _) in SEGMENTER
            .segment_nbest(Cow::Owned(buf), INDEX_NBEST, true, None)
            .expect("lindera 7.3.0 segments any text")
        {
            let alt = parse_within(alt_raw, &word_within);
            crate::count_steps(alt.len());
            collect_particle_fused_compounds(&alt, &no_particles, added);
        }
    }
}

/// Filters `segments` to those starting within `within` and extracts their metadata.
fn parse_within(segments: Vec<Segment<'_>>, within: &Range<usize>) -> Vec<ParsedSegment> {
    segments
        .into_iter()
        .filter(|segment| within.contains(&segment.byte_start))
        .map(|mut segment| ParsedSegment::from_segment(&mut segment))
        .collect()
}

/// Byte offsets in `segments` where a nominal particle or copula immediately follows a
/// kept content morpheme without whitespace.
fn particle_boundaries(segments: &[ParsedSegment]) -> HashSet<usize> {
    segments
        .windows(2)
        .filter(|pair| {
            pair[0].byte_end == pair[1].byte_start
                && is_kept(&pair[0].pos)
                && is_nominal_particle_or_copula(&pair[1])
        })
        .map(|pair| pair[1].byte_start)
        .collect()
}

/// Collects two-syllable+ nouns from the second-best reading, including whole surfaces
/// when the second reading pairs an adjacent prefix (`XPN`) or pronoun (`NP`) with a noun
/// (e.g. `비대면` when the best reading misread it as `비대/VV + 면/EC`).
fn collect_next_reading_nouns(alt: &[ParsedSegment], added: &mut Vec<Lexeme>) {
    let mut i = 0;
    while i < alt.len() {
        let seg = &alt[i];
        let starts_word = i == 0 || alt[i - 1].byte_end < seg.byte_start;
        if starts_word
            && matches!(seg.pos.as_str(), "XPN" | "NP")
            && let Some(next) = alt.get(i + 1)
            && seg.byte_end == next.byte_start
            && is_prefix_target(&next.pos)
        {
            let whole = format!("{}{}", seg.surface, next.surface);
            if whole.chars().count() >= ADDED_SYLLABLES {
                added.extend(Lexeme::new(&whole));
            }
            i += 2;
            continue;
        }
        added.extend(nouns(seg));
        i += 1;
    }
}

/// Recovers compound noun parts when an N-best reading splits an eojeol into 2+ contiguous
/// noun/numeral parts (starting with `NNG`/`NNP`, `>= 3` syllables total) followed by a
/// particle or copula (`협력사는/도/만/이다`, `고객사도/이다`, `정산서도`) at a boundary
/// where the best reading did not end a content morpheme before a particle/copula.
fn collect_particle_fused_compounds(
    alt: &[ParsedSegment],
    best_particle_starts: &HashSet<usize>,
    added: &mut Vec<Lexeme>,
) {
    let mut i = 0;
    while i < alt.len() {
        if !ADDED.contains(&alt[i].pos.as_str()) {
            i += 1;
            continue;
        }
        let run_start = i;
        let mut run_end_idx = i;
        while run_end_idx + 1 < alt.len()
            && alt[run_end_idx].byte_end == alt[run_end_idx + 1].byte_start
            && FUSED_PART_POS.contains(&alt[run_end_idx + 1].pos.as_str())
        {
            run_end_idx += 1;
        }
        let run = &alt[run_start..=run_end_idx];
        let next = alt.get(run_end_idx + 1);
        let run_byte_end = run[run.len() - 1].byte_end;
        let followed_by_fused_particle = next.is_some_and(|after| {
            after.byte_start == run_byte_end
                && is_nominal_particle_or_copula(after)
                && !best_particle_starts.contains(&run_byte_end)
        });
        let total_syllables: usize = run.iter().map(|seg| seg.surface.chars().count()).sum();
        if run.len() >= 2
            && total_syllables >= FUSED_COMPOUND_MIN_SYLLABLES
            && followed_by_fused_particle
        {
            for seg in run {
                added.extend(Lexeme::new(&seg.surface));
            }
        }
        i = run_end_idx + 1;
    }
}

/// The nouns of two syllables or more of `segment`: itself, and what it is made of (the
/// parts of a compound), of which the index adds those the best reading has not.
fn nouns(segment: &ParsedSegment) -> Vec<Lexeme> {
    let parts = (segment.expression != "*")
        .then(|| segment.expression.split('+').filter_map(morpheme))
        .into_iter()
        .flatten();
    [(segment.surface.as_str(), segment.pos.as_str())]
        .into_iter()
        .chain(parts)
        .filter(|(surface, part_of_speech)| {
            ADDED.contains(part_of_speech) && surface.chars().count() >= ADDED_SYLLABLES
        })
        .filter_map(|(surface, _)| Lexeme::new(surface))
        .collect()
}

/// Adds the tokens of the best reading's segments to `tokens`, preserving adjacent
/// prefix (`XPN`) or pronoun (`NP`) + noun compounds (`비공개`, `불가능`, `우리나라`)
/// and never dropping a negating prefix (`비`, `불`, `부`, `무`, `미`, `반`, `탈`, `역`).
fn read(segments: &[ParsedSegment], tokens: &mut Vec<Token>) {
    let mut i = 0;
    while i < segments.len() {
        let seg = &segments[i];
        let attaches = matches!(seg.pos.as_str(), "XPN" | "NP");
        if attaches
            && let Some(next) = segments.get(i + 1)
            && seg.byte_end == next.byte_start
            && is_prefix_target(&next.pos)
        {
            read_prefixed(seg, next, tokens);
            i += 2;
            continue;
        }
        if seg.pos == "XPN" && NEGATING_PREFIXES.contains(&seg.surface.as_str()) {
            if let Some(lexeme) = Lexeme::new(&seg.surface) {
                tokens.extend(Token::new(vec![Word::single(lexeme)]));
            }
            i += 1;
            continue;
        }
        read_one(seg, tokens);
        i += 1;
    }
}

/// Emits a combined compound token for an adjacent `XPN`/`NP` prefix + noun pair
/// (`비` + `공개` -> `비 공개 -0 비공개`, query `('비공개' | '비' <-> '공개')`).
fn read_prefixed(prefix: &ParsedSegment, noun: &ParsedSegment, tokens: &mut Vec<Token>) {
    let mut parts = Vec::new();
    if let Some(p) = Lexeme::new(&prefix.surface) {
        parts.push(p);
    }
    if noun.kind == "Compound"
        && let Some(morphemes) = noun.expression_parts()
    {
        for (surface, pos) in morphemes {
            if is_kept_in_compound(pos) {
                parts.extend(Lexeme::new(surface));
            }
        }
    } else if let Some(n) = Lexeme::new(&noun.surface) {
        parts.push(n);
    }
    let whole_surface = format!("{}{}", prefix.surface, noun.surface);
    let whole = Lexeme::new(&whole_surface);
    let word = Word::new(parts, whole.clone()).or_else(|| whole.map(Word::single));
    tokens.extend(word.and_then(|word| Token::new(vec![word])));
}

/// Adds the tokens of `segment` to `tokens`, if it is one that is kept.
fn read_one(segment: &ParsedSegment, tokens: &mut Vec<Token>) {
    let part_of_speech = segment.pos.as_str();
    let morphemes = segment.expression_parts();
    let kept = |morphemes: &[(&str, &str)], compound: bool| -> Vec<Lexeme> {
        morphemes
            .iter()
            .filter(|(_, pos)| {
                if compound {
                    is_kept_in_compound(pos)
                } else {
                    is_kept(pos)
                }
            })
            .filter_map(|(surface, _)| Lexeme::new(surface))
            .collect()
    };
    let single = |lexeme: Lexeme| Token::new(vec![Word::single(lexeme)]);
    match morphemes {
        // A compound noun: its parts (including any prefix/pronoun), and itself whole.
        Some(morphemes) if segment.kind == "Compound" && is_kept(part_of_speech) => {
            let word = Word::new(kept(&morphemes, true), Lexeme::new(&segment.surface))
                .or_else(|| Lexeme::new(&segment.surface).map(Word::single));
            tokens.extend(word.and_then(|word| Token::new(vec![word])));
        }
        // A conjugated form: the stems it is made of.
        Some(morphemes) => tokens.extend(kept(&morphemes, false).into_iter().filter_map(single)),
        None if is_kept(part_of_speech) => {
            tokens.extend(Lexeme::new(&segment.surface).and_then(single));
        }
        None => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lexeme::Lexemes;

    fn written(span: &str) -> String {
        let mut found = Vec::new();
        tokens(span, None, &mut found, None);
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
    fn a_compound_is_kept_whole_whatever_of_it_is_kept() {
        assert_eq!(written("대학교"), "대 학교 -0 대학교");
        assert_eq!(
            written("뒷거래를"),
            "거래 -0 뒷거래",
            "of `뒷/MM+거래/NNG` only the noun is kept"
        );
    }

    #[test]
    fn a_morpheme_of_an_expression_is_its_surface_and_its_tag() {
        assert_eq!(morpheme("보고/NNG/*"), Some(("보고", "NNG")));
        assert_eq!(morpheme("하/XSV"), Some(("하", "XSV")));
        assert_eq!(morpheme("/NNG/*"), None);
        assert_eq!(morpheme("보고"), None);
    }

    #[test]
    fn prefixes_and_pronouns_stay_attached_to_their_noun() {
        assert_eq!(written("비공개"), "비 공개 -0 비공개");
        assert_eq!(written("불가능"), "불 가능 -0 불가능");
        assert_eq!(written("우리나라"), "우리 나라 -0 우리나라");
        assert_eq!(written("비 공개"), "비 공개");
    }
}
