//! Original-NFC snippet windowing and character-offset highlight extraction for paper
//! search hits (never splits Korean morphemes or UTF-8 code points).

use fvoci_model::paper::SnippetHighlight;

/// Maximum characters shown in one search result snippet.
const SNIPPET_MAX_CHARS: usize = 220;

/// Extracts a bounded snippet from original NFC `text` centered around the first needle
/// match, snapped to whitespace boundaries, and returns exact character-offset highlight
/// spans inside the returned snippet. Never splits morphemes or UTF-8 code points.
#[must_use]
pub fn extract_nfc_snippet(text: &str, needles: &[String]) -> (String, Vec<SnippetHighlight>) {
    let chars: Vec<char> = text.chars().collect();
    if chars.is_empty() {
        return (String::new(), Vec::new());
    }
    let lowered: Vec<char> = chars.iter().flat_map(|c| c.to_lowercase()).collect();
    let lower_to_orig = map_lower_to_orig(&chars);
    let first_match_char = find_first_match(&lowered, &lower_to_orig, needles);

    let (win_start, win_end) = choose_window(&chars, first_match_char);
    let prefix = if win_start > 0 { "…" } else { "" };
    let suffix = if win_end < chars.len() { "…" } else { "" };
    let prefix_chars = prefix.chars().count();

    let slice: String = chars[win_start..win_end].iter().collect();
    let snippet = format!("{prefix}{slice}{suffix}");
    let highlights = find_highlights_in_slice(&chars[win_start..win_end], needles, prefix_chars);
    (snippet, highlights)
}

fn map_lower_to_orig(chars: &[char]) -> Vec<usize> {
    let mut map = Vec::with_capacity(chars.len());
    for (idx, &ch) in chars.iter().enumerate() {
        for _ in ch.to_lowercase() {
            map.push(idx);
        }
    }
    map
}

fn find_first_match(lowered: &[char], lower_to_orig: &[usize], needles: &[String]) -> usize {
    let mut best: Option<usize> = None;
    for needle in needles {
        let n_chars: Vec<char> = needle.chars().collect();
        if n_chars.is_empty() || n_chars.len() > lowered.len() {
            continue;
        }
        for i in 0..=lowered.len() - n_chars.len() {
            if lowered[i..i + n_chars.len()] == n_chars[..] {
                let orig = lower_to_orig[i];
                best = Some(best.map_or(orig, |cur| cur.min(orig)));
                break;
            }
        }
    }
    best.unwrap_or(0)
}

fn choose_window(chars: &[char], anchor: usize) -> (usize, usize) {
    if chars.len() <= SNIPPET_MAX_CHARS {
        return (0, chars.len());
    }
    let half = SNIPPET_MAX_CHARS / 3;
    let mut start = anchor.saturating_sub(half);
    let mut end = (start + SNIPPET_MAX_CHARS).min(chars.len());
    if end == chars.len() {
        start = end.saturating_sub(SNIPPET_MAX_CHARS);
    }
    if start > 0
        && let Some(ws) = chars[start..anchor.min(end)]
            .iter()
            .position(|c| c.is_whitespace())
        && ws < 30
    {
        start += ws + 1;
    }
    if end < chars.len()
        && let Some(ws) = chars[start..end].iter().rposition(|c| c.is_whitespace())
        && end - (start + ws) < 30
    {
        end = start + ws;
    }
    (start, end.max(start))
}

fn find_highlights_in_slice(
    slice: &[char],
    needles: &[String],
    offset: usize,
) -> Vec<SnippetHighlight> {
    let lowered: Vec<char> = slice.iter().flat_map(|c| c.to_lowercase()).collect();
    let lower_to_orig = map_lower_to_orig(slice);
    let mut spans: Vec<(usize, usize)> = Vec::new();
    for needle in needles {
        let n_chars: Vec<char> = needle.chars().collect();
        if n_chars.is_empty() || n_chars.len() > lowered.len() {
            continue;
        }
        let mut i = 0;
        while i + n_chars.len() <= lowered.len() {
            if lowered[i..i + n_chars.len()] == n_chars[..] {
                let start = lower_to_orig[i];
                let end = lower_to_orig[i + n_chars.len() - 1] + 1;
                spans.push((offset + start, offset + end));
                i += n_chars.len();
            } else {
                i += 1;
            }
        }
    }
    spans.sort_unstable();
    let mut merged: Vec<SnippetHighlight> = Vec::new();
    for (start, end) in spans {
        if let Some(last) = merged.last_mut()
            && start <= last.end
        {
            last.end = last.end.max(end);
        } else {
            merged.push(SnippetHighlight { start, end });
        }
    }
    merged
}
