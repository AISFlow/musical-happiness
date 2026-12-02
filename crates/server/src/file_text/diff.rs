//! Bounded pure-Rust line-by-line Myers diff for attachment version comparison.
//!
//! Operates on normalized UTF-8 plain text extracted from `.hwp`, `.hwpx`, `.docx`, and
//! `.doc` versions. Every dimension (input bytes, line count, edit-distance search depth,
//! inner step operations, and output lines) is strictly bounded so adversarial or very
//! large documents never cause OOM or CPU spikes; any hit limit sets `truncated = true`
//! and falls back cleanly without panicking.

use fvoci_model::{FileVersionDiffHunk, FileVersionDiffLine, FileVersionDiffLineKind};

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
    let from_slice = slice_utf8_bytes(from, limits.max_input_bytes, &mut truncated);
    let to_slice = slice_utf8_bytes(to, limits.max_input_bytes, &mut truncated);

    let mut from_lines: Vec<&str> = from_slice.lines().collect();
    let mut to_lines: Vec<&str> = to_slice.lines().collect();

    if from_lines.len() > limits.max_lines {
        from_lines.truncate(limits.max_lines);
        truncated = true;
    }
    if to_lines.len() > limits.max_lines {
        to_lines.truncate(limits.max_lines);
        truncated = true;
    }

    let prefix = from_lines
        .iter()
        .zip(&to_lines)
        .take_while(|(left, right)| left == right)
        .count();

    let from_rem = from_lines.len() - prefix;
    let to_rem = to_lines.len() - prefix;
    let suffix = from_lines[prefix..]
        .iter()
        .rev()
        .zip(to_lines[prefix..].iter().rev())
        .take(from_rem.min(to_rem))
        .take_while(|(left, right)| left == right)
        .count();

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

    if from_mid.is_empty() {
        for offset in 0..to_mid.len() {
            edits.push(Edit::Added {
                to_idx: prefix + offset,
            });
        }
    } else if to_mid.is_empty() {
        for offset in 0..from_mid.len() {
            edits.push(Edit::Removed {
                from_idx: prefix + offset,
            });
        }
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
        append_coarse_fallback(
            &mut edits,
            prefix,
            from_mid.len(),
            to_mid.len(),
            limits.max_output_lines,
        );
    }

    for offset in 0..suffix {
        edits.push(Edit::Equal {
            from_idx: from_mid_end + offset,
            to_idx: to_mid_end + offset,
        });
    }

    let mut summary = build_hunks(&edits, &from_lines, &to_lines, limits);
    summary.truncated |= truncated;
    summary
}

/// Slices `text` to at most `max_bytes` on a valid UTF-8 character boundary.
fn slice_utf8_bytes<'a>(text: &'a str, max_bytes: usize, truncated: &mut bool) -> &'a str {
    if text.len() <= max_bytes {
        return text;
    }
    *truncated = true;
    &text[..text.floor_char_boundary(max_bytes)]
}

/// Bounded coarse fallback when Myers exceeds its edit-distance or operation budget.
///
/// Emits a balanced prefix of removed and added middle lines capped to `max_output_lines`.
fn append_coarse_fallback(
    edits: &mut Vec<Edit>,
    offset: usize,
    from_len: usize,
    to_len: usize,
    max_output_lines: usize,
) {
    let half = max_output_lines / 2;
    let take_from = from_len.min(half.max(1));
    let remaining = max_output_lines.saturating_sub(take_from);
    let take_to = to_len.min(remaining.max(1));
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
}

/// Sentinel stored in Myers `v` arrays for diagonals that cannot reach a valid `(from, to)`
/// inside `[0..=from_len] x [0..=to_len]`.
const UNREACHABLE: u32 = u32::MAX;

/// Choice between stepping down (`Added`) or right (`Removed`) onto diagonal `diag`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StepChoice {
    /// Came from diagonal `diag + 1` (inserted one line from `to_slice`).
    Down { prev_from: usize },
    /// Came from diagonal `diag - 1` (deleted one line from `from_slice`).
    Right { prev_from: usize },
}

/// Decides which predecessor diagonal (`diag + 1` down vs `diag - 1` right) reaches farther
/// along diagonal `diag` while staying strictly within `[0..=from_len] x [0..=to_len]`.
///
/// Ties prefer `Right` (deletion) so removed lines group cleanly before added lines.
fn choose_step(
    prev: &[u32],
    prev_depth: usize,
    diag: isize,
    from_len: usize,
    to_len: usize,
) -> Option<StepChoice> {
    let prev_depth_isize = isize::try_from(prev_depth).ok()?;
    let down = if diag < prev_depth_isize {
        let idx = usize::try_from(diag + 1 + prev_depth_isize).ok()?;
        let prev_val = *prev.get(idx)?;
        if prev_val == UNREACHABLE {
            None
        } else {
            let from_pos = usize::try_from(prev_val).ok()?;
            let to_isize = isize::try_from(from_pos).ok()?.checked_sub(diag)?;
            let to_pos = usize::try_from(to_isize).ok()?;
            (from_pos <= from_len && to_pos <= to_len).then_some(from_pos)
        }
    } else {
        None
    };

    let right = if diag > -prev_depth_isize {
        let idx = usize::try_from(diag - 1 + prev_depth_isize).ok()?;
        let prev_val = *prev.get(idx)?;
        if prev_val == UNREACHABLE {
            None
        } else {
            let prev_from = usize::try_from(prev_val).ok()?;
            let from_pos = prev_from.checked_add(1)?;
            let to_isize = isize::try_from(from_pos).ok()?.checked_sub(diag)?;
            let to_pos = usize::try_from(to_isize).ok()?;
            (from_pos <= from_len && to_pos <= to_len).then_some((prev_from, from_pos))
        }
    } else {
        None
    };

    match (down, right) {
        (Some(down_from), Some((prev_from, right_from))) => {
            if down_from > right_from {
                Some(StepChoice::Down {
                    prev_from: down_from,
                })
            } else {
                Some(StepChoice::Right { prev_from })
            }
        }
        (Some(down_from), None) => Some(StepChoice::Down {
            prev_from: down_from,
        }),
        (None, Some((prev_from, _))) => Some(StepChoice::Right { prev_from }),
        (None, None) => None,
    }
}

/// Runs bounded Myers shortest-edit-script diff on `from_slice` and `to_slice`.
///
/// Returns `None` if `max_edit_distance` or `max_ops` is exceeded.
fn myers_diff(
    from_slice: &[&str],
    to_slice: &[&str],
    from_offset: usize,
    to_offset: usize,
    max_edit_distance: usize,
    max_ops: usize,
) -> Option<Vec<Edit>> {
    let (final_depth, trace) = myers_forward(from_slice, to_slice, max_edit_distance, max_ops)?;
    myers_backtrack(
        from_slice.len(),
        to_slice.len(),
        from_offset,
        to_offset,
        final_depth,
        &trace,
    )
}

/// Forward pass of bounded Myers diff, returning `(final_depth, trace)` or `None` if limits hit.
fn myers_forward(
    from_slice: &[&str],
    to_slice: &[&str],
    max_edit_distance: usize,
    max_ops: usize,
) -> Option<(usize, Vec<Vec<u32>>)> {
    let from_len = from_slice.len();
    let to_len = to_slice.len();
    let max_depth = max_edit_distance.min(from_len.saturating_add(to_len));
    let mut ops: usize = 0;

    let mut start_from = 0usize;
    let mut start_to = 0usize;
    while start_from < from_len && start_to < to_len && from_slice[start_from] == to_slice[start_to]
    {
        start_from += 1;
        start_to += 1;
        ops += 1;
        if ops > max_ops {
            return None;
        }
    }
    if start_from == from_len && start_to == to_len {
        return Some((0, Vec::new()));
    }

    let mut trace: Vec<Vec<u32>> = vec![vec![u32::try_from(start_from).ok()?]];

    for depth in 1..=max_depth {
        let prev = trace.last()?;
        let mut curr = vec![UNREACHABLE; 2 * depth + 1];
        let depth_isize = isize::try_from(depth).ok()?;
        let mut diag = -depth_isize;
        while diag <= depth_isize {
            ops += 1;
            if ops > max_ops {
                return None;
            }
            if let Some(choice) = choose_step(prev, depth - 1, diag, from_len, to_len) {
                let mut from_pos = match choice {
                    StepChoice::Down { prev_from } => prev_from,
                    StepChoice::Right { prev_from } => prev_from + 1,
                };
                let mut to_pos = usize::try_from(isize::try_from(from_pos).ok()? - diag).ok()?;
                while from_pos < from_len
                    && to_pos < to_len
                    && from_slice[from_pos] == to_slice[to_pos]
                {
                    from_pos += 1;
                    to_pos += 1;
                    ops += 1;
                    if ops > max_ops {
                        return None;
                    }
                }
                let idx = usize::try_from(diag + depth_isize).ok()?;
                curr[idx] = u32::try_from(from_pos).ok()?;
                if from_pos == from_len && to_pos == to_len {
                    return Some((depth, trace));
                }
            }
            diag += 2;
        }
        trace.push(curr);
    }

    None
}

/// Reconstructs the shortest edit script by backtracking through `trace` from `(from_len, to_len)`.
fn myers_backtrack(
    from_len: usize,
    to_len: usize,
    from_offset: usize,
    to_offset: usize,
    final_depth: usize,
    trace: &[Vec<u32>],
) -> Option<Vec<Edit>> {
    let mut reversed = Vec::with_capacity(from_len.saturating_add(to_len));
    let mut from_pos = from_len;
    let mut to_pos = to_len;
    for depth in (1..=final_depth).rev() {
        let prev = trace.get(depth - 1)?;
        let diag = isize::try_from(from_pos).ok()? - isize::try_from(to_pos).ok()?;
        let choice = choose_step(prev, depth - 1, diag, from_len, to_len)?;
        let (prev_from, prev_to) = match choice {
            StepChoice::Down { prev_from } => {
                let prev_to =
                    usize::try_from(isize::try_from(prev_from).ok()? - (diag + 1)).ok()?;
                (prev_from, prev_to)
            }
            StepChoice::Right { prev_from } => {
                let prev_to =
                    usize::try_from(isize::try_from(prev_from).ok()? - (diag - 1)).ok()?;
                (prev_from, prev_to)
            }
        };
        let (mid_from, mid_to) = match choice {
            StepChoice::Down { .. } => (prev_from, prev_to + 1),
            StepChoice::Right { .. } => (prev_from + 1, prev_to),
        };
        while from_pos > mid_from && to_pos > mid_to {
            from_pos -= 1;
            to_pos -= 1;
            reversed.push(Edit::Equal {
                from_idx: from_offset + from_pos,
                to_idx: to_offset + to_pos,
            });
        }
        match choice {
            StepChoice::Down { .. } => {
                to_pos -= 1;
                reversed.push(Edit::Added {
                    to_idx: to_offset + to_pos,
                });
            }
            StepChoice::Right { .. } => {
                from_pos -= 1;
                reversed.push(Edit::Removed {
                    from_idx: from_offset + from_pos,
                });
            }
        }
    }
    while from_pos > 0 && to_pos > 0 {
        from_pos -= 1;
        to_pos -= 1;
        reversed.push(Edit::Equal {
            from_idx: from_offset + from_pos,
            to_idx: to_offset + to_pos,
        });
    }
    reversed.reverse();
    Some(reversed)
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

        for &edit in &edits[start..end] {
            if emitted_lines >= limits.max_output_lines {
                truncated = true;
                break;
            }
            let line = match edit {
                Edit::Equal { from_idx, to_idx } => {
                    let fl = to_line_no(from_idx);
                    let tl = to_line_no(to_idx);
                    from_start.get_or_insert(fl);
                    to_start.get_or_insert(tl);
                    from_count += 1;
                    to_count += 1;
                    FileVersionDiffLine {
                        kind: FileVersionDiffLineKind::Equal,
                        from_line: Some(fl),
                        to_line: Some(tl),
                        text: (*from_lines.get(from_idx).unwrap_or(&"")).to_owned(),
                    }
                }
                Edit::Removed { from_idx } => {
                    let fl = to_line_no(from_idx);
                    from_start.get_or_insert(fl);
                    from_count += 1;
                    removed_lines += 1;
                    FileVersionDiffLine {
                        kind: FileVersionDiffLineKind::Removed,
                        from_line: Some(fl),
                        to_line: None,
                        text: (*from_lines.get(from_idx).unwrap_or(&"")).to_owned(),
                    }
                }
                Edit::Added { to_idx } => {
                    let tl = to_line_no(to_idx);
                    to_start.get_or_insert(tl);
                    to_count += 1;
                    added_lines += 1;
                    FileVersionDiffLine {
                        kind: FileVersionDiffLineKind::Added,
                        from_line: None,
                        to_line: Some(tl),
                        text: (*to_lines.get(to_idx).unwrap_or(&"")).to_owned(),
                    }
                }
            };
            lines.push(line);
            emitted_lines += 1;
        }

        if lines.is_empty() {
            continue;
        }

        // For pure insertions or pure deletions with zero lines on one side, compute the
        // anchor position from the edits preceding this hunk (0 at the start of an empty file).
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
mod tests {
    use super::*;

    /// Reconstructs `to` by applying `hunks` onto `from` and verifies every line number.
    fn apply_hunks_and_verify(from: &str, to: &str, summary: &DiffSummary) {
        assert!(!summary.truncated, "expected non-truncated exact diff");
        let from_lines: Vec<&str> = from.lines().collect();
        let to_lines: Vec<&str> = to.lines().collect();

        let mut reconstructed: Vec<String> = Vec::new();
        let mut cursor_from = 0usize; // 0-based next unread line in `from_lines`

        for hunk in &summary.hunks {
            let mut f_count = 0u32;
            let mut t_count = 0u32;

            // Advance unchanged lines before this hunk.
            let first_from_idx = hunk
                .lines
                .iter()
                .find_map(|line| line.from_line)
                .map_or(usize::try_from(hunk.from_start).unwrap_or(0), |n| {
                    usize::try_from(n - 1).unwrap_or(0)
                });
            while cursor_from < first_from_idx {
                reconstructed.push(from_lines[cursor_from].to_owned());
                cursor_from += 1;
            }

            for line in &hunk.lines {
                match line.kind {
                    FileVersionDiffLineKind::Equal => {
                        let fl =
                            usize::try_from(line.from_line.expect("from_line") - 1).expect("usize");
                        let tl =
                            usize::try_from(line.to_line.expect("to_line") - 1).expect("usize");
                        assert_eq!(fl, cursor_from, "equal line aligns with cursor");
                        assert_eq!(from_lines[fl], line.text);
                        assert_eq!(to_lines[tl], line.text);
                        reconstructed.push(line.text.clone());
                        cursor_from += 1;
                        f_count += 1;
                        t_count += 1;
                    }
                    FileVersionDiffLineKind::Removed => {
                        let fl =
                            usize::try_from(line.from_line.expect("from_line") - 1).expect("usize");
                        assert!(line.to_line.is_none());
                        assert_eq!(fl, cursor_from, "removed line aligns with cursor");
                        assert_eq!(from_lines[fl], line.text);
                        cursor_from += 1;
                        f_count += 1;
                    }
                    FileVersionDiffLineKind::Added => {
                        let tl =
                            usize::try_from(line.to_line.expect("to_line") - 1).expect("usize");
                        assert!(line.from_line.is_none());
                        assert_eq!(to_lines[tl], line.text);
                        reconstructed.push(line.text.clone());
                        t_count += 1;
                    }
                }
            }
            assert_eq!(f_count, hunk.from_count, "hunk from_count matches lines");
            assert_eq!(t_count, hunk.to_count, "hunk to_count matches lines");
        }
        while cursor_from < from_lines.len() {
            reconstructed.push(from_lines[cursor_from].to_owned());
            cursor_from += 1;
        }
        let expected: Vec<String> = to_lines.into_iter().map(str::to_owned).collect();
        assert_eq!(reconstructed, expected, "hunks reconstruct target exactly");
    }

    #[test]
    fn identical_and_empty_inputs_produce_zero_hunks() {
        for (a, b) in [
            ("", ""),
            ("한 줄", "한 줄"),
            ("가\n나\n다", "가\r\n나\r\n다"),
        ] {
            let diff = compute_line_diff(a, b);
            assert!(diff.hunks.is_empty(), "a={a:?}, b={b:?}");
            assert_eq!(diff.added_lines, 0);
            assert_eq!(diff.removed_lines, 0);
            assert!(!diff.truncated);
        }
    }

    #[test]
    fn pure_insert_and_pure_delete_on_empty_sides() {
        let inserted = compute_line_diff("", "제1조 목적\n제2조 정의");
        apply_hunks_and_verify("", "제1조 목적\n제2조 정의", &inserted);
        assert_eq!(inserted.added_lines, 2);
        assert_eq!(inserted.removed_lines, 0);
        assert_eq!(inserted.hunks[0].from_start, 0);
        assert_eq!(inserted.hunks[0].from_count, 0);
        assert_eq!(inserted.hunks[0].to_start, 1);
        assert_eq!(inserted.hunks[0].to_count, 2);

        let deleted = compute_line_diff("제1조 목적\n제2조 정의", "");
        apply_hunks_and_verify("제1조 목적\n제2조 정의", "", &deleted);
        assert_eq!(deleted.added_lines, 0);
        assert_eq!(deleted.removed_lines, 2);
        assert_eq!(deleted.hunks[0].from_start, 1);
        assert_eq!(deleted.hunks[0].from_count, 2);
        assert_eq!(deleted.hunks[0].to_start, 0);
        assert_eq!(deleted.hunks[0].to_count, 0);
    }

    #[test]
    fn korean_paragraphs_split_distant_hunks_and_group_nearby_changes() {
        let v1 = [
            "제1장 총칙",
            "제1조 목적",
            "초판 설명입니다.",
            "공통 조항 1",
            "공통 조항 2",
            "공통 조항 3",
            "공통 조항 4",
            "공통 조항 5",
            "공통 조항 6",
            "공통 조항 7",
            "공통 조항 8",
            "제2장 부칙",
            "시행일: 2026년 1월 1일",
        ]
        .join("\n");
        let v2 = [
            "제1장 총칙",
            "제1조 목적",
            "개정판 상세 설명입니다.",
            "추가된 특약 조항입니다.",
            "공통 조항 1",
            "공통 조항 2",
            "공통 조항 3",
            "공통 조항 4",
            "공통 조항 5",
            "공통 조항 6",
            "공통 조항 7",
            "공통 조항 8",
            "제2장 부칙",
            "시행일: 2026년 12월 1일",
        ]
        .join("\n");

        let diff = compute_line_diff(&v1, &v2);
        apply_hunks_and_verify(&v1, &v2, &diff);
        assert_eq!(diff.hunks.len(), 2, "distant changes produce 2 hunks");
        assert_eq!(diff.added_lines, 3);
        assert_eq!(diff.removed_lines, 2);
    }

    #[test]
    fn deterministic_property_sweep_reconstructs_target_for_diverse_pairs() {
        // Simple deterministic LCG for repeatable fuzz-like coverage of edge shapes.
        let mut seed: u64 = 0x5EED_CAFE_1234_5678;
        let mut next = || -> usize {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            usize::try_from((seed >> 33) & 0xFFFF).unwrap_or(0)
        };
        let vocab = ["가", "나", "다", "라", "마", "바", "사"];
        for _ in 0..250 {
            let n = next() % 18;
            let m = next() % 18;
            let a = (0..n)
                .map(|_| vocab[next() % vocab.len()])
                .collect::<Vec<_>>()
                .join("\n");
            let b = (0..m)
                .map(|_| vocab[next() % vocab.len()])
                .collect::<Vec<_>>()
                .join("\n");
            let diff = compute_line_diff(&a, &b);
            apply_hunks_and_verify(&a, &b, &diff);
        }
    }

    #[test]
    fn multibyte_byte_limit_truncates_safely_on_utf8_boundary() {
        let repeated_korean = "가나다라마바사\n".repeat(10_000); // > 220 KiB
        let modified = format!("앞부분 수정\n{repeated_korean}");
        let diff = compute_line_diff(&repeated_korean, &modified);
        assert!(diff.truncated, "byte cap marks truncated");
        assert!(diff.added_lines > 0, "first-line change detected");
        assert!(
            diff.hunks
                .iter()
                .flat_map(|h| &h.lines)
                .all(|l| l.text.is_char_boundary(l.text.len()))
        );
    }

    #[test]
    fn edit_distance_and_line_limits_fall_back_gracefully_without_oom() {
        let a = (0..2_500)
            .map(|i| format!("old-line-{i}"))
            .collect::<Vec<_>>()
            .join("\n");
        let b = (0..2_500)
            .map(|i| format!("new-line-{i}"))
            .collect::<Vec<_>>()
            .join("\n");
        let diff = compute_line_diff(&a, &b);
        assert!(
            diff.truncated,
            "exceeding line/D/output limits sets truncated"
        );
        let emitted: usize = diff.hunks.iter().map(|h| h.lines.len()).sum();
        assert!(
            emitted <= MAX_DIFF_OUTPUT_LINES,
            "emitted {emitted} lines exceeds cap"
        );
        assert!(diff.added_lines > 0 && diff.removed_lines > 0);
    }

    #[test]
    fn tight_ops_limit_triggers_coarse_fallback() {
        let a = (0..20)
            .map(|i| format!("a-{i}"))
            .collect::<Vec<_>>()
            .join("\n");
        let b = (0..20)
            .map(|i| format!("b-{i}"))
            .collect::<Vec<_>>()
            .join("\n");
        let diff = compute_line_diff_with_limits(
            &a,
            &b,
            Limits {
                max_input_bytes: 4096,
                max_lines: 100,
                max_edit_distance: 4,
                max_ops: 20,
                max_output_lines: 10,
                context_lines: 2,
            },
        );
        assert!(diff.truncated);
        let emitted: usize = diff.hunks.iter().map(|h| h.lines.len()).sum();
        assert!(emitted <= 10);
        for hunk in &diff.hunks {
            let f = hunk
                .lines
                .iter()
                .filter(|l| l.kind != FileVersionDiffLineKind::Added)
                .count();
            let t = hunk
                .lines
                .iter()
                .filter(|l| l.kind != FileVersionDiffLineKind::Removed)
                .count();
            assert_eq!(usize::try_from(hunk.from_count).unwrap_or(0), f);
            assert_eq!(usize::try_from(hunk.to_count).unwrap_or(0), t);
        }
    }

    #[test]
    fn diffable_extension_matches_document_formats_case_insensitively() {
        for ext in [
            ".hwp", ".HWP", ".hwpx", ".HWPX", ".docx", ".Docx", ".doc", ".DOC",
        ] {
            assert!(is_text_diffable_extension(ext), "{ext}");
        }
        for ext in [".png", ".jpg", ".pdf", ".xlsx", ".pptx", ".txt", ""] {
            assert!(!is_text_diffable_extension(ext), "{ext}");
        }
    }
}
