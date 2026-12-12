//! CTC greedy label decoder matching `PaddleOCR` / `RapidOCR` ONNX recognition models.

use crate::language::RecLineOutput;

/// Minimum mean character confidence to keep a recognized line (matches `RapidOCR`).
pub const DEFAULT_TEXT_SCORE: f32 = 0.5;

/// Recognition batch size (matches `RapidOCR`).
pub const REC_BATCH_SIZE: usize = 6;

/// Character dictionary parsed from an ONNX recognition model's `"character"` metadata.
///
/// Layout matches `CTCLabelDecode`:
/// - index `0`: CTC blank token (ignored)
/// - indices `1..=N`: characters from metadata lines
/// - index `N + 1`: trailing space `" "`
#[derive(Debug, Clone)]
pub struct CtcDecoder {
    chars: Vec<String>,
}

/// Logits that are not the `[batch, steps, vocab]` tensor the decoder reads.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error(
    "{len} logits are not [{batch}, {steps}, {vocab}] over the decoder's vocabulary of \
     {decoder_vocab}"
)]
pub struct LogitsShapeError {
    /// Values given.
    pub len: usize,
    /// The shape they were said to have.
    pub batch: usize,
    /// Time steps a line.
    pub steps: usize,
    /// Scores a step.
    pub vocab: usize,
    /// The decoder's vocabulary, blank and space included.
    pub decoder_vocab: usize,
}

impl CtcDecoder {
    /// Builds a [`CtcDecoder`] from the raw newline-separated `"character"` ONNX metadata.
    pub fn from_metadata(raw_character_list: &str) -> Self {
        let lines: Vec<String> = raw_character_list
            .lines()
            .map(|line| line.trim_end_matches('\r').to_owned())
            .collect();
        Self::from_chars(lines)
    }

    /// Builds a [`CtcDecoder`] from an explicit list of dictionary symbols (without blank/space).
    pub fn from_chars(mut symbols: Vec<String>) -> Self {
        let mut chars = Vec::with_capacity(symbols.len() + 2);
        chars.push(String::new()); // index 0 = CTC blank
        chars.append(&mut symbols);
        chars.push(" ".to_owned()); // trailing space token
        Self { chars }
    }

    /// Total vocabulary size including blank (index 0) and trailing space.
    pub fn vocab_size(&self) -> usize {
        self.chars.len()
    }

    /// Greedy-decodes a flattened `[batch, steps, vocab]` probability tensor.
    ///
    /// # Errors
    ///
    /// [`LogitsShapeError`] when `vocab` is not the decoder's vocabulary or `logits` does
    /// not hold `batch × steps × vocab` values.
    pub fn decode_batch(
        &self,
        logits: &[f32],
        batch: usize,
        steps: usize,
        vocab: usize,
    ) -> Result<Vec<RecLineOutput>, LogitsShapeError> {
        let values = batch
            .checked_mul(steps)
            .and_then(|lines| lines.checked_mul(vocab));
        if vocab != self.vocab_size() || values != Some(logits.len()) {
            return Err(LogitsShapeError {
                len: logits.len(),
                batch,
                steps,
                vocab,
                decoder_vocab: self.vocab_size(),
            });
        }
        let mut results = Vec::with_capacity(batch);
        let item_stride = steps * vocab;
        for b in 0..batch {
            let item_offset = b * item_stride;
            let mut text = String::new();
            let mut char_confs = Vec::new();
            let mut prev_idx = 0_usize;

            for t in 0..steps {
                let row_start = item_offset + t * vocab;
                let row = &logits[row_start..row_start + vocab];
                let (best_idx, best_prob) = argmax_row(row);

                if best_idx != 0
                    && best_idx != prev_idx
                    && let Some(symbol) = self.chars.get(best_idx)
                {
                    for ch in symbol.chars() {
                        text.push(ch);
                        char_confs.push(best_prob);
                    }
                }
                prev_idx = best_idx;
            }

            let mean_conf = if char_confs.is_empty() {
                0.0
            } else {
                let sum: f32 = char_confs.iter().sum();
                sum / usize_to_f32(char_confs.len())
            };
            results.push(RecLineOutput {
                text,
                mean_conf,
                char_confs,
            });
        }
        Ok(results)
    }
}

fn argmax_row(row: &[f32]) -> (usize, f32) {
    let mut best_idx = 0_usize;
    let mut best_val = f32::NEG_INFINITY;
    for (idx, &val) in row.iter().enumerate() {
        if val > best_val {
            best_val = val;
            best_idx = idx;
        }
    }
    (best_idx, best_val)
}

#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "line length in characters is small and fits cleanly in f32"
)]
const fn usize_to_f32(value: usize) -> f32 {
    value as f32
}
