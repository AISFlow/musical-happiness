//! The shortest edit script between two runs of lines (Myers' `O(ND)` search), bounded
//! by an edit distance and a count of steps.

use super::Edit;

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
/// Ties prefer `Down` (insertion) as the later step so that, after backtracking and
/// reversal, deletions (`Removed`) precede insertions (`Added`) in unified diff order.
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
            if down_from >= right_from {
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
pub(super) fn myers_diff(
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
