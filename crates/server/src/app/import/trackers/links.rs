//! How the issues of an export hang together: parents (epics, parent issues), held to
//! the depth a board's cards take and broken where they go round, and "is blocked by",
//! the predecessors of each issue, made into links a Gantt chart takes: none to
//! itself, none twice, at most [`RELATION_LIMIT`] of one issue, and none that closes a
//! cycle. Each link left out is told in the summary.

use std::collections::HashMap;

use fvoci_model::{MAX_CARD_DEPTH, RELATION_LIMIT};

use super::Issue;
use crate::app::import::summary::{ImportSummary, ImportWarningCode};

/// Where each issue of an export is, by its key and its aliases.
#[derive(Debug, Default)]
pub(crate) struct Keys {
    by_key: HashMap<String, usize>,
    by_alias: HashMap<String, Option<usize>>,
}

impl Keys {
    /// The keys and aliases of `issues`; an alias two issues share names neither.
    pub(crate) fn of(issues: &[Issue]) -> Self {
        let mut keys = Self::default();
        for (at, issue) in issues.iter().enumerate() {
            keys.by_key.entry(issue.key.clone()).or_insert(at);
        }
        for (at, issue) in issues.iter().enumerate() {
            for alias in &issue.aliases {
                keys.by_alias
                    .entry(alias.clone())
                    .and_modify(|found| {
                        if *found != Some(at) {
                            *found = None;
                        }
                    })
                    .or_insert(Some(at));
            }
        }
        keys
    }

    /// The issue `name` names: by its key, or else by an alias no other issue has.
    pub(crate) fn find(&self, name: &str) -> Option<usize> {
        let name = name.trim();
        let bare = name.strip_prefix('#').unwrap_or(name);
        self.by_key
            .get(name)
            .or_else(|| self.by_key.get(&format!("#{bare}")))
            .copied()
            .or_else(|| self.by_alias.get(name).copied().flatten())
    }
}

/// The parent of each issue, by its place: one the export names and has, never the
/// issue itself, no parents that go round, and none deeper than [`MAX_CARD_DEPTH`]
/// (a deeper issue hangs from its ancestor at the depth above the deepest).
pub(crate) fn parents(
    issues: &[Issue],
    keys: &Keys,
    summary: &mut ImportSummary,
) -> Vec<Option<usize>> {
    let mut parent: Vec<Option<usize>> = issues
        .iter()
        .enumerate()
        .map(|(at, issue)| {
            let named = issue.parent.as_deref()?;
            let found = keys.find(named).filter(|&found| found != at);
            if found.is_none() {
                summary.push_warning(
                    ImportWarningCode::UnresolvedReference,
                    &issue.key,
                    format!("its parent {named} is not in the export; it is a card of its own"),
                );
            }
            found
        })
        .collect();
    break_parent_cycles(issues, &mut parent, summary);
    hold_to_depth(issues, &mut parent, summary);
    parent
}

/// Takes the parent off the issue that closes each round of parents.
fn break_parent_cycles(
    issues: &[Issue],
    parent: &mut [Option<usize>],
    summary: &mut ImportSummary,
) {
    // 0: not reached, 1: on the walk now, 2: known to end at a top.
    let mut state = vec![0_u8; parent.len()];
    for start in 0..parent.len() {
        let mut walk: Vec<usize> = Vec::new();
        let mut at = Some(start);
        while let Some(node) = at {
            match state[node] {
                2 => break,
                1 => {
                    if let Some(&last) = walk.last() {
                        parent[last] = None;
                        summary.push_warning(
                            ImportWarningCode::UnresolvedReference,
                            &issues[last].key,
                            "its parents go round; it is a card of its own",
                        );
                    }
                    break;
                }
                _ => {
                    state[node] = 1;
                    walk.push(node);
                    at = parent[node];
                }
            }
        }
        for node in walk {
            state[node] = 2;
        }
    }
}

/// Hangs every issue deeper than [`MAX_CARD_DEPTH`] from its ancestor one above it.
fn hold_to_depth(issues: &[Issue], parent: &mut [Option<usize>], summary: &mut ImportSummary) {
    let deepest = usize::try_from(MAX_CARD_DEPTH).unwrap_or(usize::MAX);
    let mut children: Vec<Vec<usize>> = vec![Vec::new(); parent.len()];
    let mut order: Vec<usize> = Vec::with_capacity(parent.len());
    for (at, above) in parent.iter().enumerate() {
        match above {
            Some(above) => children[*above].push(at),
            None => order.push(at),
        }
    }
    // Parents before their children: the tops, then each one's children in turn.
    let mut next = 0;
    while next < order.len() {
        order.extend(children[order[next]].iter().copied());
        next += 1;
    }
    let mut depth = vec![1_usize; parent.len()];
    // Of each issue at least one below the top, its ancestor (or itself) one below it.
    let mut anchor: Vec<usize> = (0..parent.len()).collect();
    for node in order {
        let Some(above) = parent[node] else {
            continue;
        };
        depth[node] = depth[above] + 1;
        anchor[node] = if depth[node] < deepest {
            node
        } else {
            anchor[above]
        };
        if depth[node] > deepest {
            parent[node] = Some(anchor[above]);
            summary.push_warning(
                ImportWarningCode::ContentTruncated,
                &issues[node].key,
                format!("nested deeper than {deepest} levels; it hangs from an ancestor"),
            );
        }
    }
}

/// The predecessors of each issue (the issues that block it), by place: the first
/// [`RELATION_LIMIT`] of each, so that telling a link from one kept costs no more.
pub(crate) fn predecessors(
    issues: &[Issue],
    keys: &Keys,
    summary: &mut ImportSummary,
) -> Vec<Vec<usize>> {
    let mut before: Vec<Vec<usize>> = vec![Vec::new(); issues.len()];
    let mut over = vec![false; issues.len()];
    let mut add = |pred: usize, succ: usize| {
        if pred == succ || before[succ].contains(&pred) {
            return;
        }
        if before[succ].len() < RELATION_LIMIT {
            before[succ].push(pred);
        } else {
            over[succ] = true;
        }
    };
    for (at, issue) in issues.iter().enumerate() {
        for (named, blocks) in issue
            .blocked_by
            .iter()
            .map(|named| (named, false))
            .chain(issue.blocks.iter().map(|named| (named, true)))
        {
            match keys.find(named) {
                Some(other) if blocks => add(at, other),
                Some(other) => add(other, at),
                None => summary.push_warning(
                    ImportWarningCode::UnresolvedReference,
                    &issue.key,
                    format!("its dependency {named} is not in the export"),
                ),
            }
        }
    }
    for (at, _) in over.iter().enumerate().filter(|(_, over)| **over) {
        summary.push_warning(
            ImportWarningCode::ContentTruncated,
            &issues[at].key,
            format!("blocked by more than {RELATION_LIMIT} issues; the first are kept"),
        );
    }
    drop_cycles(issues, &mut before, summary);
    before
}

/// Takes out each link that closes a cycle of "blocks", found walking from the first
/// issue on: what is left has none.
fn drop_cycles(issues: &[Issue], before: &mut [Vec<usize>], summary: &mut ImportSummary) {
    let mut after: Vec<Vec<usize>> = vec![Vec::new(); before.len()];
    for (succ, preds) in before.iter().enumerate() {
        for &pred in preds {
            after[pred].push(succ);
        }
    }
    // 0: not reached, 1: on the walk now, 2: done.
    let mut state = vec![0_u8; before.len()];
    for start in 0..before.len() {
        if state[start] != 0 {
            continue;
        }
        let mut stack: Vec<(usize, usize)> = vec![(start, 0)];
        state[start] = 1;
        while let Some(&mut (node, ref mut next)) = stack.last_mut() {
            let Some(&succ) = after[node].get(*next) else {
                state[node] = 2;
                stack.pop();
                continue;
            };
            *next += 1;
            match state[succ] {
                0 => {
                    state[succ] = 1;
                    stack.push((succ, 0));
                }
                1 => {
                    before[succ].retain(|&pred| pred != node);
                    summary.push_warning(
                        ImportWarningCode::UnresolvedReference,
                        &issues[succ].key,
                        format!(
                            "its dependency on {} closes a cycle and is left out",
                            issues[node].key
                        ),
                    );
                }
                _ => {}
            }
        }
    }
}
