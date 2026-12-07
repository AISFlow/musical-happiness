//! Parser and helpers for Anki-style `{{c1::answer}}`, `{{c1::answer::hint}}`, and
//! shorthand `{{answer}}` cloze deletions.
//!
//! Handles nested LaTeX braces cleanly (e.g., `{{c1::$\frac{a}{b}$::ratio}}`): a single `}`
//! inside math or braced expressions does not close the deletion until `}}` is reached
//! outside nested `{...}` pairs.

use std::collections::BTreeSet;

/// Minimum cloze deletion index (`c1`).
pub const MIN_CLOZE_INDEX: i32 = 1;
/// Maximum cloze deletion index (`c50`).
pub const MAX_CLOZE_INDEX: i32 = 50;

/// One parsed cloze deletion span inside a card's front text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClozeSpan {
    /// Cloze deletion group index (`1..=50`); shorthand `{{answer}}` yields `1`.
    pub index: i32,
    /// Hidden answer text inside the cloze deletion.
    pub answer: String,
    /// Optional learner hint displayed inside `[hint]` before reveal.
    pub hint: Option<String>,
    /// Start byte offset of `{{...}}` in the source string.
    pub start: usize,
    /// End byte offset (exclusive) of `{{...}}` in the source string.
    pub end: usize,
}

/// Parses every valid cloze deletion in `text`, in order of appearance.
///
/// Supports:
/// - `{{c1::answer}}`
/// - `{{c1::answer::hint}}`
/// - `{{answer}}` (shorthand normalized to `c1`)
///
/// Unclosed `{{` or empty answers are ignored rather than panicking. Matches nested
/// braces in a single linear pass so pathological inputs like nested invalid `{{c0::`
/// patterns cannot trigger quadratic rescanning.
#[must_use]
pub fn parse_cloze_spans(text: &str) -> Vec<ClozeSpan> {
    let pairs = match_double_braces(text);
    let mut spans = Vec::new();
    let mut cursor = 0;

    for (open, maybe_close) in pairs {
        if open < cursor {
            continue;
        }
        let Some(inner_end) = maybe_close else {
            continue;
        };
        let inner_start = open + 2;
        let end = inner_end + 2;
        if let Some(span) = parse_cloze_body(&text[inner_start..inner_end], open, end) {
            spans.push(span);
            cursor = end;
        }
    }
    spans
}

/// Returns the sorted unique cloze indices present in `text`.
#[must_use]
pub fn cloze_indices(text: &str) -> Vec<i32> {
    let unique: BTreeSet<i32> = parse_cloze_spans(text)
        .into_iter()
        .map(|span| span.index)
        .collect();
    unique.into_iter().collect()
}

/// Returns whether `text` contains at least one valid cloze deletion.
#[must_use]
pub fn has_cloze(text: &str) -> bool {
    !parse_cloze_spans(text).is_empty()
}

/// Whether active cloze spans are masked as `[...]` / `[hint]` or revealed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClozeDisplay {
    /// Hide the active cloze index behind `[...]` or `[hint]`.
    Masked,
    /// Uncover all cloze answer text.
    Revealed,
}

/// Renders `text` for the given active `cloze_index`, masking matching spans as `[...]`
/// (or `[hint]`) when `display` is [`ClozeDisplay::Masked`] and uncovering their answer
/// text when [`ClozeDisplay::Revealed`].
#[must_use]
pub fn render_cloze_prompt(text: &str, cloze_index: i32, display: ClozeDisplay) -> String {
    let spans = parse_cloze_spans(text);
    if spans.is_empty() {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
    let mut pos = 0;
    for span in spans {
        out.push_str(&text[pos..span.start]);
        if span.index == cloze_index {
            if display == ClozeDisplay::Revealed {
                out.push_str(&span.answer);
            } else if let Some(hint) = &span.hint {
                out.push('[');
                out.push_str(hint);
                out.push(']');
            } else {
                out.push_str("[...]");
            }
        } else {
            out.push_str(&span.answer);
        }
        pos = span.end;
    }
    out.push_str(&text[pos..]);
    out
}

struct OpenDoubleBrace {
    pair_idx: usize,
    single_depth: usize,
}

/// Matches every `{{` with its closing `}}` in a single linear pass, tracking nested
/// single `{...}` groups so LaTeX formulas such as `$\frac{1}{2}$` do not prematurely
/// close a cloze deletion. Returns pairs in ascending order of opening byte offset.
fn match_double_braces(text: &str) -> Vec<(usize, Option<usize>)> {
    let bytes = text.as_bytes();
    let mut pairs: Vec<(usize, Option<usize>)> = Vec::new();
    let mut stack: Vec<OpenDoubleBrace> = Vec::new();
    let mut i = 0;

    while i < bytes.len() {
        match bytes[i] {
            b'\\' if !stack.is_empty() => {
                // Skip escaped character inside a cloze body (e.g. `\{` or `\}`).
                i += 2;
            }
            b'{' if i + 1 < bytes.len() && bytes[i + 1] == b'{' => {
                let pair_idx = pairs.len();
                pairs.push((i, None));
                stack.push(OpenDoubleBrace {
                    pair_idx,
                    single_depth: 0,
                });
                i += 2;
            }
            b'{' => {
                if let Some(frame) = stack.last_mut() {
                    frame.single_depth += 1;
                }
                i += 1;
            }
            b'}' => {
                if let Some(frame) = stack.last_mut() {
                    if frame.single_depth > 0 {
                        frame.single_depth -= 1;
                        i += 1;
                    } else if i + 1 < bytes.len() && bytes[i + 1] == b'}' {
                        if let Some(closed) = stack.pop() {
                            pairs[closed.pair_idx].1 = Some(i);
                        }
                        i += 2;
                    } else {
                        i += 1;
                    }
                } else {
                    i += 1;
                }
            }
            _ => i += 1,
        }
    }
    pairs
}

fn split_cloze_prefix(body: &str) -> Option<(Option<i32>, &str)> {
    let after_c = body.strip_prefix('c').or_else(|| body.strip_prefix('C'))?;
    let digit_len = after_c.bytes().take_while(u8::is_ascii_digit).count();
    if digit_len == 0 {
        return None;
    }
    let remainder = after_c[digit_len..].strip_prefix("::")?;
    let parsed = after_c[..digit_len]
        .parse::<i32>()
        .ok()
        .filter(|index| (MIN_CLOZE_INDEX..=MAX_CLOZE_INDEX).contains(index));
    Some((parsed, remainder))
}

fn parse_cloze_body(body: &str, start: usize, end: usize) -> Option<ClozeSpan> {
    let (index, rest) = match split_cloze_prefix(body) {
        Some((Some(parsed), remainder)) => (parsed, remainder),
        Some((None, _)) => return None,
        None => (MIN_CLOZE_INDEX, body),
    };

    // Fast-path empty answer check before scanning for a hint separator so nested
    // empty answers never rescan their entire tail.
    let leading_trimmed = rest.trim_start();
    if leading_trimmed.is_empty() || leading_trimmed.starts_with("::") {
        return None;
    }

    let (raw_answer, raw_hint) = match rest.split_once("::") {
        Some((answer, hint)) => (answer, Some(hint)),
        None => (rest, None),
    };
    let answer = raw_answer.trim();
    if answer.is_empty() {
        return None;
    }
    let hint = raw_hint
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned);

    Some(ClozeSpan {
        index,
        answer: answer.to_owned(),
        hint,
        start,
        end,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_numbered_hinted_shorthand_and_latex_cloze_spans() {
        let text = "Euler's identity: {{c1::$e^{i\\pi} + 1 = 0$::formula}} and {{c2::\\frac{1}{2}}} plus {{shorthand}}.";
        let spans = parse_cloze_spans(text);
        assert_eq!(spans.len(), 3);
        assert_eq!(spans[0].index, 1);
        assert_eq!(spans[0].answer, "$e^{i\\pi} + 1 = 0$");
        assert_eq!(spans[0].hint.as_deref(), Some("formula"));
        assert_eq!(spans[1].index, 2);
        assert_eq!(spans[1].answer, "\\frac{1}{2}");
        assert_eq!(spans[1].hint, None);
        assert_eq!(spans[2].index, 1);
        assert_eq!(spans[2].answer, "shorthand");
        assert_eq!(cloze_indices(text), vec![1, 2]);
    }

    #[test]
    fn masks_active_index_and_reveals_other_indices() {
        let text = "{{c1::ATP::molecule}} powers {{c2::active transport}}.";
        assert_eq!(
            render_cloze_prompt(text, 1, ClozeDisplay::Masked),
            "[molecule] powers active transport."
        );
        assert_eq!(
            render_cloze_prompt(text, 1, ClozeDisplay::Revealed),
            "ATP powers active transport."
        );
        assert_eq!(
            render_cloze_prompt(text, 2, ClozeDisplay::Masked),
            "ATP powers [...]."
        );
    }

    #[test]
    fn ignores_empty_and_out_of_range_cloze() {
        assert!(!has_cloze("plain text without cloze"));
        assert!(!has_cloze("{{c0::bad}} {{c51::too high}} {{c1::   }} {{}}"));
        assert!(!has_cloze("unclosed {{c1::missing"));
    }

    #[test]
    fn nested_invalid_cloze_parses_in_linear_time() {
        // ~2 MiB of nested invalid `{{c0::...}}` must finish in linear time without quadratic rescanning.
        let depth = 250_000;
        let mut payload = String::with_capacity(depth * 8 + 16);
        for _ in 0..depth {
            payload.push_str("{{c0::");
        }
        payload.push_str("{{c1::ok}}");
        for _ in 0..depth {
            payload.push_str("}}");
        }
        let spans = parse_cloze_spans(&payload);
        assert_eq!(spans.len(), 1);
        assert_eq!(spans[0].index, 1);
        assert_eq!(spans[0].answer, "ok");

        // ~2 MiB of unclosed `{{c0::` also stays linear.
        let unclosed = "{{c0::".repeat(340_000);
        assert_eq!(parse_cloze_spans(&unclosed), []);
    }
}
