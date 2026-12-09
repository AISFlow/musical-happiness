//! Where the tasks of an export go in a board's tree of cards: each after its parent,
//! under the nearest ancestor that keeps it within [`MAX_CARD_DEPTH`]. The file says how
//! deep its chains of parents go, up to as many tasks as it has, so the tree is read
//! without recursion: a chain of 10,000 is a loop of 10,000 steps, not as many frames
//! on a blocking thread's stack.

use std::collections::HashMap;

use fvoci_model::MAX_CARD_DEPTH;

use super::tasks::RawTaskItem;

/// What was given up of where the export put a task.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Moved {
    /// Deeper than a card may be: under the nearest ancestor that leaves room.
    UnderAncestor,
    /// Its parent is below it (a cycle of parents): it is a top-level card.
    OutOfCycle,
}

/// The place of every task of an export.
#[derive(Debug)]
pub(super) struct TaskTree {
    /// Every task, by its index, each after the one it is placed under.
    pub(super) order: Vec<usize>,
    /// The task each one is placed under, by index.
    pub(super) parent: Vec<Option<usize>>,
    /// Where a task is not where the export put it.
    pub(super) moved: Vec<Option<Moved>>,
}

impl TaskTree {
    pub(super) fn of(tasks: &[RawTaskItem]) -> Self {
        let index_by_key: HashMap<&str, usize> = tasks
            .iter()
            .enumerate()
            .map(|(idx, task)| (task.key.as_str(), idx))
            .collect();
        let parent_of = |idx: usize| {
            let key = tasks[idx].parent_key.as_deref()?;
            index_by_key.get(key).copied()
        };
        let most = usize::try_from(MAX_CARD_DEPTH).unwrap_or(usize::MAX).max(1);
        let count = tasks.len();
        // 0: not placed yet; else the depth of the card, 1 for a top-level one.
        let mut depth = vec![0_usize; count];
        let mut on_path = vec![false; count];
        let mut tree = Self {
            order: Vec::with_capacity(count),
            parent: vec![None; count],
            moved: vec![None; count],
        };
        let mut path = Vec::new();
        for start in 0..count {
            // Up from `start` to a placed task, a task with no parent here, or a cycle.
            let mut at = Some(start);
            while let Some(idx) = at.filter(|&idx| depth[idx] == 0) {
                if on_path[idx] {
                    if let Some(&closing) = path.last() {
                        tree.moved[closing] = Some(Moved::OutOfCycle);
                    }
                    break;
                }
                on_path[idx] = true;
                path.push(idx);
                at = parent_of(idx);
            }
            // Down again, the topmost first, so that a parent is placed before its tasks.
            while let Some(idx) = path.pop() {
                on_path[idx] = false;
                let up = parent_of(idx)
                    .filter(|&parent| depth[parent] != 0)
                    .filter(|_| tree.moved[idx] != Some(Moved::OutOfCycle));
                (tree.parent[idx], depth[idx]) = match up {
                    None => (None, 1),
                    Some(parent) if depth[parent] < most => (Some(parent), depth[parent] + 1),
                    Some(parent) => {
                        tree.moved[idx] = Some(Moved::UnderAncestor);
                        (tree.parent[parent], most)
                    }
                };
                tree.order.push(idx);
            }
        }
        tree
    }
}
