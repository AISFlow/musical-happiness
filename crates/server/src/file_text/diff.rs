//! Bounded pure-Rust line-by-line Myers diff for attachment version comparison.
//!
//! Operates on normalized UTF-8 plain text extracted from `.hwp`, `.hwpx`, `.docx`, and
//! `.doc` versions. Every dimension (input bytes, line count, edit-distance search depth,
//! inner step operations, and output lines) is strictly bounded so adversarial or very
//! large documents never cause OOM or CPU spikes; any hit limit sets `truncated = true`
//! and falls back cleanly without panicking.

mod myers;

use fvoci_model::{FileVersionDiffHunk, FileVersionDiffLine, FileVersionDiffLineKind};

use self::myers::myers_diff;
use super::MAX_EXTRACTED_BYTES;

/// Maximum UTF-8 bytes compared per version side (128 KiB, matching [`MAX_EXTRACTED_BYTES`]).
pub const MAX_DIFF_INPUT_BYTES: usize = MAX_EXTRACTED_BYTES;

/// Maximum lines compared per version side.
pub const MAX_DIFF_LINES: usize = 2_000;

/// Maximum Myers edit distance `D` explored before falling back to a bounded coarse diff.
///
/// Trace memory is at most `(D + 1)^2 * 4` bytes (~1.05 MiB at `D = 512`).
pub const MAX_DIFF_EDIT_DISTANCE: usize = 512;

/// Maximum total inner diagonal steps permitted during Myers search.
pub const MAX_DIFF_OPS: usize = 250_000;

/// Maximum diff lines emitted across all hunks in one response.
pub const MAX_DIFF_OUTPUT_LINES: usize = 1_500;

/// Unchanged context lines included before and after each changed block.
pub const DIFF_CONTEXT_LINES: usize = 3;

/// Whether a lower-cased (or mixed-case) dotted file extension supports plain-text diffing.
#[must_use]
pub fn is_text_diffable_extension(extension: &str) -> bool {
    matches!(
        extension.to_ascii_lowercase().as_str(),
        ".hwp" | ".hwpx" | ".docx" | ".doc"
    )
}

/// Output of [`compute_line_diff`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffSummary {
    /// Contiguous hunks with surrounding unchanged context lines.
    pub hunks: Vec<FileVersionDiffHunk>,
    /// Count of `Added` lines across `hunks`.
    pub added_lines: u32,
    /// Count of `Removed` lines across `hunks`.
    pub removed_lines: u32,
    /// Whether any input or computation bound triggered truncation.
    pub truncated: bool,
}

#[derive(Debug, Clone, Copy)]
struct Limits {
    max_input_bytes: usize,
    max_lines: usize,
    max_edit_distance: usize,
    max_ops: usize,
    max_output_lines: usize,
    context_lines: usize,
}

impl Limits {
    const DEFAULT: Self = Self {
        max_input_bytes: MAX_DIFF_INPUT_BYTES,
        max_lines: MAX_DIFF_LINES,
        max_edit_distance: MAX_DIFF_EDIT_DISTANCE,
        max_ops: MAX_DIFF_OPS,
        max_output_lines: MAX_DIFF_OUTPUT_LINES,
        context_lines: DIFF_CONTEXT_LINES,
    };
}

/// One raw edit step produced by Myers or the coarse fallback, referencing 0-based line indices.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Edit {
    Equal { from_idx: usize, to_idx: usize },
    Removed { from_idx: usize },
    Added { to_idx: usize },
}

/// Computes a bounded unified-style line diff between `from` and `to`.
#[must_use]
pub fn compute_line_diff(from: &str, to: &str) -> DiffSummary {
    compute_line_diff_with_limits(from, to, Limits::DEFAULT)
}

fn compute_line_diff_with_limits(from: &str, to: &str, limits: Limits) -> DiffSummary {
    let mut truncated = false;
    let from_lines = bounded_lines(from, limits, &mut truncated);
    let to_lines = bounded_lines(to, limits, &mut truncated);
    let (prefix, suffix) = common_affixes(&from_lines, &to_lines);
    let from_mid_end = from_lines.len() - suffix;
    let to_mid_end = to_lines.len() - suffix;

    if prefix == from_mid_end && prefix == to_mid_end {
        return DiffSummary {
            hunks: Vec::new(),
            added_lines: 0,
            removed_lines: 0,
            truncated,
        };
    }

    let mut edits = Vec::with_capacity(from_lines.len().max(to_lines.len()));
    for idx in 0..prefix {
        edits.push(Edit::Equal {
            from_idx: idx,
            to_idx: idx,
        });
    }

    let from_mid = &from_lines[prefix..from_mid_end];
    let to_mid = &to_lines[prefix..to_mid_end];
    let mut middle_omitted = false;
    if from_mid.is_empty() {
        edits.extend((0..to_mid.len()).map(|offset| Edit::Added {
            to_idx: prefix + offset,
        }));
    } else if to_mid.is_empty() {
        edits.extend((0..from_mid.len()).map(|offset| Edit::Removed {
            from_idx: prefix + offset,
        }));
    } else if let Some(mid_edits) = myers_diff(
        from_mid,
        to_mid,
        prefix,
        prefix,
        limits.max_edit_distance,
        limits.max_ops,
    ) {
        edits.extend(mid_edits);
    } else {
        truncated = true;
        middle_omitted = append_coarse_fallback(
            &mut edits,
            prefix,
            from_mid.len(),
            to_mid.len(),
            limits.max_output_lines,
        );
    }

    // Only attach matching trailing lines when the middle was not omitted; otherwise the
    // trailing context would jump over omitted line numbers inside the same hunk.
    if !middle_omitted {
        edits.extend((0..suffix).map(|offset| Edit::Equal {
            from_idx: from_mid_end + offset,
            to_idx: to_mid_end + offset,
        }));
    }

    let mut summary = build_hunks(&edits, &from_lines, &to_lines, limits);
    summary.truncated |= truncated;
    summary
}

/// Slices `text` to `limits.max_input_bytes` on a UTF-8 boundary and truncates to `limits.max_lines`.
fn bounded_lines<'a>(text: &'a str, limits: Limits, truncated: &mut bool) -> Vec<&'a str> {
    let slice = slice_utf8_bytes(text, limits.max_input_bytes, truncated);
    let mut lines = split_lines(slice);
    if lines.len() > limits.max_lines {
        lines.truncate(limits.max_lines);
        *truncated = true;
    }
    lines
}

/// Counts non-overlapping matching prefix and suffix lines of `from_lines` and `to_lines`.
fn common_affixes(from_lines: &[&str], to_lines: &[&str]) -> (usize, usize) {
    let prefix = from_lines
        .iter()
        .zip(to_lines)
        .take_while(|(left, right)| left == right)
        .count();
    let max_suffix = (from_lines.len() - prefix).min(to_lines.len() - prefix);
    let suffix = from_lines[prefix..]
        .iter()
        .rev()
        .zip(to_lines[prefix..].iter().rev())
        .take(max_suffix)
        .take_while(|(left, right)| left == right)
        .count();
    (prefix, suffix)
}

/// Slices `text` to at most `max_bytes` on a valid UTF-8 character boundary.
fn slice_utf8_bytes<'a>(text: &'a str, max_bytes: usize, truncated: &mut bool) -> &'a str {
    if text.len() <= max_bytes {
        return text;
    }
    *truncated = true;
    &text[..text.floor_char_boundary(max_bytes)]
}

/// Splits `text` into lines separated by `\r\n`, `\n`, or standalone `\r`.
///
/// Matches `str::lines` on empty input and trailing line endings while also recognizing
/// legacy standalone carriage returns (`\r`), keeping parity with web memory mode.
fn split_lines(text: &str) -> Vec<&str> {
    if text.is_empty() {
        return Vec::new();
    }
    let bytes = text.as_bytes();
    let mut lines = Vec::new();
    let mut start = 0usize;
    let mut idx = 0usize;
    while idx < bytes.len() {
        match bytes[idx] {
            b'\n' => {
                lines.push(&text[start..idx]);
                idx += 1;
                start = idx;
            }
            b'\r' => {
                lines.push(&text[start..idx]);
                idx += if bytes.get(idx + 1) == Some(&b'\n') {
                    2
                } else {
                    1
                };
                start = idx;
            }
            _ => idx += 1,
        }
    }
    if start < bytes.len() {
        lines.push(&text[start..]);
    }
    lines
}

/// Bounded coarse fallback when Myers exceeds its edit-distance or operation budget.
///
/// Emits removed then added lines from the start of the differing region, redistributing
/// unused output budget when one side is shorter than half. Returns `true` when any middle
/// line from either side was omitted.
fn append_coarse_fallback(
    edits: &mut Vec<Edit>,
    offset: usize,
    from_len: usize,
    to_len: usize,
    max_output_lines: usize,
) -> bool {
    let (take_from, take_to) = if max_output_lines == 0 {
        (0, 0)
    } else if from_len.saturating_add(to_len) <= max_output_lines {
        (from_len, to_len)
    } else {
        let half = max_output_lines / 2;
        if from_len <= half {
            (from_len, to_len.min(max_output_lines - from_len))
        } else if to_len <= max_output_lines - half {
            (from_len.min(max_output_lines - to_len), to_len)
        } else {
            let take_from = half.max(1).min(from_len).min(max_output_lines);
            let take_to = to_len.min(max_output_lines.saturating_sub(take_from));
            (take_from, take_to)
        }
    };
    for idx in 0..take_from {
        edits.push(Edit::Removed {
            from_idx: offset + idx,
        });
    }
    for idx in 0..take_to {
        edits.push(Edit::Added {
            to_idx: offset + idx,
        });
    }
    take_from < from_len || take_to < to_len
}

/// Groups an edit script into unified-style hunks with `limits.context_lines` context lines
/// and enforces `limits.max_output_lines`.
fn build_hunks(
    edits: &[Edit],
    from_lines: &[&str],
    to_lines: &[&str],
    limits: Limits,
) -> DiffSummary {
    let mut truncated = false;
    let change_ranges = changed_edit_ranges(edits, limits.context_lines);
    let mut hunks = Vec::with_capacity(change_ranges.len());
    let mut emitted_lines: usize = 0;
    let mut added_lines: u32 = 0;
    let mut removed_lines: u32 = 0;

    for (start, end) in change_ranges {
        if emitted_lines >= limits.max_output_lines {
            truncated = true;
            break;
        }
        let mut lines = Vec::with_capacity(end - start);
        let mut from_start: Option<u32> = None;
        let mut to_start: Option<u32> = None;
        let mut from_count: u32 = 0;
        let mut to_count: u32 = 0;
        let mut has_change = false;

        for &edit in &edits[start..end] {
            if emitted_lines >= limits.max_output_lines {
                truncated = true;
                break;
            }
            let line = edit_to_diff_line(edit, from_lines, to_lines);
            if let Some(fl) = line.from_line {
                from_start.get_or_insert(fl);
                from_count += 1;
            }
            if let Some(tl) = line.to_line {
                to_start.get_or_insert(tl);
                to_count += 1;
            }
            match line.kind {
                FileVersionDiffLineKind::Added => {
                    added_lines += 1;
                    has_change = true;
                }
                FileVersionDiffLineKind::Removed => {
                    removed_lines += 1;
                    has_change = true;
                }
                FileVersionDiffLineKind::Equal => {}
            }
            lines.push(line);
            emitted_lines += 1;
        }

        // Never emit a context-only ghost hunk if output budget ran out before its changes.
        if !has_change {
            truncated = true;
            break;
        }

        let resolved_from_start = from_start.unwrap_or_else(|| preceding_from_line(edits, start));
        let resolved_to_start = to_start.unwrap_or_else(|| preceding_to_line(edits, start));
        hunks.push(FileVersionDiffHunk {
            from_start: resolved_from_start,
            from_count,
            to_start: resolved_to_start,
            to_count,
            lines,
        });
    }

    DiffSummary {
        hunks,
        added_lines,
        removed_lines,
        truncated,
    }
}

fn edit_to_diff_line(edit: Edit, from_lines: &[&str], to_lines: &[&str]) -> FileVersionDiffLine {
    match edit {
        Edit::Equal { from_idx, to_idx } => FileVersionDiffLine {
            kind: FileVersionDiffLineKind::Equal,
            from_line: Some(to_line_no(from_idx)),
            to_line: Some(to_line_no(to_idx)),
            text: (*from_lines.get(from_idx).unwrap_or(&"")).to_owned(),
        },
        Edit::Removed { from_idx } => FileVersionDiffLine {
            kind: FileVersionDiffLineKind::Removed,
            from_line: Some(to_line_no(from_idx)),
            to_line: None,
            text: (*from_lines.get(from_idx).unwrap_or(&"")).to_owned(),
        },
        Edit::Added { to_idx } => FileVersionDiffLine {
            kind: FileVersionDiffLineKind::Added,
            from_line: None,
            to_line: Some(to_line_no(to_idx)),
            text: (*to_lines.get(to_idx).unwrap_or(&"")).to_owned(),
        },
    }
}

/// Computes merged `[start, end)` edit-index windows containing all non-`Equal` edits plus
/// up to `context` surrounding `Equal` lines.
fn changed_edit_ranges(edits: &[Edit], context: usize) -> Vec<(usize, usize)> {
    let mut ranges: Vec<(usize, usize)> = Vec::new();
    let len = edits.len();
    let mut idx = 0usize;
    while idx < len {
        if matches!(edits[idx], Edit::Equal { .. }) {
            idx += 1;
            continue;
        }
        let change_start = idx;
        while idx < len && !matches!(edits[idx], Edit::Equal { .. }) {
            idx += 1;
        }
        let win_start = change_start.saturating_sub(context);
        let win_end = idx.saturating_add(context).min(len);
        if let Some(last) = ranges.last_mut()
            && win_start <= last.1
        {
            last.1 = last.1.max(win_end);
        } else {
            ranges.push((win_start, win_end));
        }
    }
    ranges
}

fn to_line_no(zero_based: usize) -> u32 {
    u32::try_from(zero_based.saturating_add(1)).unwrap_or(u32::MAX)
}

fn preceding_from_line(edits: &[Edit], before: usize) -> u32 {
    for edit in edits[..before].iter().rev() {
        match *edit {
            Edit::Equal { from_idx, .. } | Edit::Removed { from_idx } => {
                return to_line_no(from_idx);
            }
            Edit::Added { .. } => {}
        }
    }
    0
}

fn preceding_to_line(edits: &[Edit], before: usize) -> u32 {
    for edit in edits[..before].iter().rev() {
        match *edit {
            Edit::Equal { to_idx, .. } | Edit::Added { to_idx } => return to_line_no(to_idx),
            Edit::Removed { .. } => {}
        }
    }
    0
}

#[cfg(test)]
#[path = "diff_tests.rs"]
mod tests;
