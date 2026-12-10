//! A source's text as it is sent to a model: in chunks of at most [`MAX_CHUNK_TOKENS`]
//! tokens, at most [`MAX_CHUNKS`] of them.
//!
//! The tokens are not counted by any tokenizer, but bounded: every token of a
//! `SentencePiece` model without byte fallback covers one character at least, and every
//! token of any other one byte at least ([`TokenUnit`]). A chunk of at most
//! `MAX_CHUNK_TOKENS - ADDED_TOKENS` such units is within the bound, whatever the text,
//! once what the tokenizer adds (the start and end markers, the space `SentencePiece` puts
//! before the first word) is kept aside. The text is made uniform first (NFKC), as such a
//! tokenizer makes it, so that its normalization lengthens nothing it is sent; controls
//! become spaces, and the words are joined by one.

use unicode_normalization::UnicodeNormalization as _;

/// The most tokens a chunk is: what the self-hosted lane's batch (`-ub 512`) takes whole.
pub const MAX_CHUNK_TOKENS: usize = 512;

/// The most tokens of what is typed, as it is sent: what the self-hosted query lane's
/// batch (`-ub 256`) takes whole.
pub const MAX_QUERY_TOKENS: usize = 256;

/// The most chunks of one source: what is past them is not embedded (about 16,000
/// characters of a block, a file or a page of the library for `bge-m3`).
pub const MAX_CHUNKS: usize = 32;

/// The tokens a tokenizer may add to what it is sent: `<s>`, `</s>`, the space before
/// the first word, and one to spare.
const ADDED_TOKENS: usize = 4;

/// The units of a chunk: [`MAX_CHUNK_TOKENS`] less what a tokenizer adds.
const CHUNK_UNITS: usize = MAX_CHUNK_TOKENS - ADDED_TOKENS;

/// The units of what is typed: [`MAX_QUERY_TOKENS`] less what a tokenizer adds.
const QUERY_UNITS: usize = MAX_QUERY_TOKENS - ADDED_TOKENS;

/// What one token of a model's tokenizer covers at least.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenUnit {
    /// A character: `SentencePiece` without byte fallback (XLM-RoBERTa's).
    Char,
    /// A byte of UTF-8: byte-level BPE, and `SentencePiece` with byte fallback.
    Byte,
}

impl TokenUnit {
    /// How many units `text` is.
    fn of(self, text: &str) -> usize {
        match self {
            Self::Char => text.chars().count(),
            Self::Byte => text.len(),
        }
    }

    /// How many units the character `c` is.
    fn of_char(self, c: char) -> usize {
        match self {
            Self::Char => 1,
            Self::Byte => c.len_utf8(),
        }
    }
}

/// A piece of a source's text of at most [`MAX_CHUNK_TOKENS`] tokens of the model it is
/// for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chunk(String);

impl Chunk {
    /// The text sent.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// The chunks of `text` for a model whose tokens cover a `unit` at least, in order, at
/// most [`MAX_CHUNKS`]: its words as many as a chunk holds, and a word longer than a
/// chunk cut where it must be. A text of no word has none.
#[must_use]
pub fn chunks(text: &str, unit: TokenUnit) -> Vec<Chunk> {
    cut(text, unit, CHUNK_UNITS, MAX_CHUNKS)
}

/// What is typed, `text`, as it is sent for a query's vector: made uniform as a chunk
/// is, and cut past [`MAX_QUERY_TOKENS`] tokens of a model whose tokens cover a `unit`
/// at least. `None` for no word.
#[must_use]
pub fn query_text(text: &str, unit: TokenUnit) -> Option<Chunk> {
    cut(text, unit, QUERY_UNITS, 1).into_iter().next()
}

/// `text` in at most `most` pieces of at most `units` units each, as [`chunks`] says.
fn cut(text: &str, unit: TokenUnit, units: usize, most: usize) -> Vec<Chunk> {
    let uniform: String = text
        .nfkc()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let mut chunks = Vec::new();
    let mut current = String::new();
    let mut used = 0;
    for word in uniform.split_whitespace() {
        for piece in pieces(word, unit, units) {
            let cost = unit.of(piece);
            let joined = if current.is_empty() { cost } else { cost + 1 };
            if used + joined > units {
                chunks.push(Chunk(std::mem::take(&mut current)));
                used = 0;
                if chunks.len() == most {
                    return chunks;
                }
            }
            if !current.is_empty() {
                current.push(' ');
                used += 1;
            }
            current.push_str(piece);
            used += cost;
        }
    }
    if !current.is_empty() {
        chunks.push(Chunk(current));
    }
    chunks
}

/// `word` in pieces of at most `units` units each, cut between characters.
fn pieces(word: &str, unit: TokenUnit, units: usize) -> Vec<&str> {
    let mut pieces = Vec::new();
    let mut start = 0;
    let mut used = 0;
    for (at, c) in word.char_indices() {
        let cost = unit.of_char(c);
        if used + cost > units {
            pieces.push(&word[start..at]);
            start = at;
            used = 0;
        }
        used += cost;
    }
    pieces.push(&word[start..]);
    pieces
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bound_holds(chunks: &[Chunk], unit: TokenUnit) {
        for chunk in chunks {
            let units = unit.of(chunk.as_str());
            assert!(units + ADDED_TOKENS <= MAX_CHUNK_TOKENS, "{units} {unit:?}");
            assert_ne!(chunk.as_str(), "");
        }
    }

    #[test]
    fn a_chunk_is_within_the_bound_in_characters_and_in_bytes() {
        let korean = "강화학습은 에이전트가 환경과 상호작용하며 보상을 최대화한다. ".repeat(80);
        for unit in [TokenUnit::Char, TokenUnit::Byte] {
            let made = chunks(&korean, unit);
            bound_holds(&made, unit);
            assert!(made.len() > 1, "{unit:?}");
            let words: usize = made.iter().map(|c| c.as_str().split(' ').count()).sum();
            assert_eq!(words, korean.split_whitespace().count(), "no word lost");
        }
        let bytes = chunks(&korean, TokenUnit::Byte).len();
        let characters = chunks(&korean, TokenUnit::Char).len();
        assert!(bytes > characters, "{bytes} {characters}");
    }

    #[test]
    fn a_word_longer_than_a_chunk_is_cut_between_characters() {
        let word = "가".repeat(CHUNK_UNITS * 2 + 3);
        let made = chunks(&word, TokenUnit::Byte);
        bound_holds(&made, TokenUnit::Byte);
        assert_eq!(
            made.iter()
                .map(|c| c.as_str().chars().count())
                .sum::<usize>(),
            word.chars().count()
        );
    }

    #[test]
    fn what_the_tokenizer_would_lengthen_is_made_uniform_first() {
        // One character of NFKC is eighteen: counted after, not before.
        let wide = "\u{FDFA}".repeat(400);
        let made = chunks(&wide, TokenUnit::Char);
        bound_holds(&made, TokenUnit::Char);
        assert_eq!(
            chunks("a\u{0}b\tc", TokenUnit::Char),
            [Chunk("a b c".to_owned())]
        );
        assert_eq!(chunks(" \n ", TokenUnit::Char), []);
    }

    #[test]
    fn what_is_typed_is_cut_to_the_query_lanes_bound() {
        let long = "환불 ".repeat(400);
        for unit in [TokenUnit::Char, TokenUnit::Byte] {
            let cut = query_text(&long, unit).expect("words");
            assert!(
                unit.of(cut.as_str()) + ADDED_TOKENS <= MAX_QUERY_TOKENS,
                "{unit:?}"
            );
            assert!(cut.as_str().starts_with("환불 환불"), "{unit:?}");
        }
        assert_eq!(
            query_text(" 환불\t규정 ", TokenUnit::Char),
            Some(Chunk("환불 규정".to_owned()))
        );
        assert_eq!(query_text("  ", TokenUnit::Char), None);
    }

    #[test]
    fn a_source_has_at_most_so_many_chunks() {
        let long = "word ".repeat(CHUNK_UNITS * MAX_CHUNKS);
        let made = chunks(&long, TokenUnit::Byte);
        assert_eq!(made.len(), MAX_CHUNKS);
        bound_holds(&made, TokenUnit::Byte);
    }
}
