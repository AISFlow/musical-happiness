//! The tree of a space's pages: each page below the page the export puts it under, if
//! that page is in the export and not below the page itself, and no deeper than a wiki
//! takes (a page deeper is put below its ancestor at the deepest place, with a notice);
//! siblings in the export's order, then by title.

use std::collections::HashMap;

use fvoci_model::{PageLimits, order_between};

use crate::app::import::summary::{ImportSummary, ImportWarningCode};

/// A page of the tree.
#[derive(Debug, Clone)]
pub(crate) struct Placed {
    /// Its index among the pages given.
    pub(crate) index: usize,
    /// The index of the page above it.
    pub(crate) parent: Option<usize>,
    /// Its order among its siblings.
    pub(crate) order: String,
}

/// What a page is for the tree.
#[derive(Debug, Clone)]
pub(crate) struct Node<'a> {
    pub(crate) key: &'a str,
    pub(crate) title: &'a str,
    pub(crate) parent: Option<&'a str>,
    pub(crate) position: Option<i64>,
}

/// The tree of `nodes`, parents before their children.
pub(crate) fn place_pages(
    nodes: &[Node<'_>],
    limits: PageLimits,
    summary: &mut ImportSummary,
) -> Vec<Placed> {
    let by_key: HashMap<&str, usize> = nodes
        .iter()
        .enumerate()
        .rev()
        .map(|(at, node)| (node.key, at))
        .collect();
    let mut parent: Vec<Option<usize>> = nodes
        .iter()
        .map(|node| {
            let found = node.parent.and_then(|key| by_key.get(key).copied());
            if found.is_none()
                && let Some(key) = node.parent
            {
                summary.push_warning(
                    ImportWarningCode::UnresolvedReference,
                    node.title,
                    format!("the page above it ({key}) is not in the export; it is at the top"),
                );
            }
            found
        })
        .collect();
    break_cycles(nodes, &mut parent, summary);
    hold_to_depth(nodes, &mut parent, limits, summary);
    order_siblings(nodes, &parent)
}

/// Puts at the top each page whose parents go round.
fn break_cycles(nodes: &[Node<'_>], parent: &mut [Option<usize>], summary: &mut ImportSummary) {
    // 0: not seen, 1: on the walk, 2: done.
    let mut state = vec![0_u8; nodes.len()];
    for start in 0..nodes.len() {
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
                            nodes[last].title,
                            "the pages above it go round; it is at the top",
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

/// Puts each page deeper than `limits.depth` below its ancestor at that depth's parent.
fn hold_to_depth(
    nodes: &[Node<'_>],
    parent: &mut [Option<usize>],
    limits: PageLimits,
    summary: &mut ImportSummary,
) {
    let most = usize::try_from(limits.depth).unwrap_or(usize::MAX).max(1);
    for node in 0..nodes.len() {
        let mut ancestors = Vec::new();
        let mut at = parent[node];
        while let Some(above) = at {
            ancestors.push(above);
            at = parent[above];
        }
        // The page is at depth `ancestors.len() + 1`.
        if ancestors.len() < most {
            continue;
        }
        // Its ancestor at depth `most - 1` is `most - 2` from the top.
        let keep = ancestors.len() - (most - 1);
        parent[node] = ancestors.get(keep).copied();
        summary.push_warning(
            ImportWarningCode::ContentTruncated,
            nodes[node].title,
            format!("a wiki's pages nest at most {most} deep; it is put higher"),
        );
    }
}

fn order_siblings(nodes: &[Node<'_>], parent: &[Option<usize>]) -> Vec<Placed> {
    let mut children: HashMap<Option<usize>, Vec<usize>> = HashMap::new();
    for (node, above) in parent.iter().enumerate() {
        children.entry(*above).or_default().push(node);
    }
    for siblings in children.values_mut() {
        siblings.sort_by(|&left, &right| {
            let (left_node, right_node) = (&nodes[left], &nodes[right]);
            left_node
                .position
                .unwrap_or(i64::MAX)
                .cmp(&right_node.position.unwrap_or(i64::MAX))
                .then_with(|| left_node.title.cmp(right_node.title))
                .then(left.cmp(&right))
        });
    }
    let mut placed = Vec::with_capacity(nodes.len());
    let mut stack: Vec<Option<usize>> = vec![None];
    while let Some(above) = stack.pop() {
        let Some(siblings) = children.get(&above) else {
            continue;
        };
        let mut last: Option<String> = None;
        for &node in siblings {
            let order = order_between(last.as_deref(), None).unwrap_or_else(|_| "V".to_owned());
            placed.push(Placed {
                index: node,
                parent: above,
                order: order.clone(),
            });
            last = Some(order);
            stack.push(Some(node));
        }
    }
    placed
}
