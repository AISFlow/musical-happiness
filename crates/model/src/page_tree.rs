//! The tree of a wiki's pages as a whole: where a page may go, how deep the pages are
//! and how many, and the place a page takes among its siblings, with its siblings
//! numbered anew where there is no room left between them.
//!
//! Every write of the tree (making and moving pages) decides here,
//! over the pages of the wiki read under its lock: the same rules on every database,
//! and none that a cycle of parents could send round for ever.

use std::collections::{HashMap, HashSet};

use crate::page::{DIGITS, PageNode, is_order, order_between, sort_pages};
use crate::unit::UnitNode;
use crate::{BlockError, OrderError};

/// How deep the pages of a wiki may go when nothing else says: a page at the top is at
/// depth 1.
pub const DEFAULT_PAGE_DEPTH: u32 = 10;

/// How many pages a wiki may have when nothing else says, those in the trash not
/// counted.
pub const DEFAULT_WIKI_PAGES: u32 = 5_000;

/// The longest order a page is given: past it, the pages of the parent are numbered
/// anew. One place asked for again and again grows an order by one character every five
/// or six pages, so this is some 150 pages put at one place before it happens.
pub(crate) const ORDER_MAX_CHARS: usize = 32;

/// How large the tree of a wiki may grow.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PageLimits {
    /// The deepest a page may be: a page at the top of the wiki is at depth 1.
    pub depth: u32,
    /// The most pages the wiki may have, those in the trash not counted.
    pub pages: u32,
}

impl Default for PageLimits {
    fn default() -> Self {
        Self {
            depth: DEFAULT_PAGE_DEPTH,
            pages: DEFAULT_WIKI_PAGES,
        }
    }
}

/// A page of the tree as its decisions need it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Node {
    parent_id: String,
    order: String,
}

/// The pages of a wiki: each with its parent (empty at the top) and its order.
#[derive(Debug, Clone, Default)]
pub struct PageTree {
    pages: HashMap<String, Node>,
    children: HashMap<String, Vec<String>>,
}

/// Where a page goes among its siblings: its order, and the siblings whose orders
/// change to leave it room.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    /// The order of the page that is placed.
    pub order: String,
    /// The siblings numbered anew, with their new orders, in the order they are listed
    /// in: empty where there was room between the two the page goes between.
    pub renumbered: Vec<(String, String)>,
}

impl FromIterator<PageNode> for PageTree {
    fn from_iter<I: IntoIterator<Item = PageNode>>(pages: I) -> Self {
        let mut tree = Self::default();
        for page in pages {
            tree.insert(page.id, page.parent_id, page.order);
        }
        tree
    }
}

impl FromIterator<UnitNode> for PageTree {
    fn from_iter<I: IntoIterator<Item = UnitNode>>(units: I) -> Self {
        let mut tree = Self::default();
        for unit in units {
            tree.insert(unit.id, unit.parent_id, unit.order);
        }
        tree
    }
}

impl PageTree {
    /// Adds one node to the tree.
    fn insert(&mut self, id: String, parent_id: String, order: String) {
        self.children
            .entry(parent_id.clone())
            .or_default()
            .push(id.clone());
        self.pages.insert(id, Node { parent_id, order });
    }
    /// How many pages the tree has.
    #[must_use]
    pub fn len(&self) -> usize {
        self.pages.len()
    }

    /// Whether the tree has no page.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.pages.is_empty()
    }

    /// Whether `page_id` is a page of the tree.
    #[must_use]
    pub fn contains(&self, page_id: &str) -> bool {
        self.pages.contains_key(page_id)
    }

    /// The parent of a page of the tree: empty at the top, `None` for no page of it.
    #[must_use]
    pub fn parent_of(&self, page_id: &str) -> Option<&str> {
        self.pages.get(page_id).map(|node| node.parent_id.as_str())
    }

    /// How many pages lead from the top of the wiki to `page_id`, the page itself
    /// counted: 1 at the top, and 0 for the top itself (the empty identifier). A cycle
    /// of parents, which no write makes, counts as deep as the tree is large.
    #[must_use]
    pub fn depth(&self, page_id: &str) -> usize {
        let mut depth = 0;
        let mut at = page_id;
        while let Some(node) = self.pages.get(at) {
            depth += 1;
            if depth > self.pages.len() {
                break;
            }
            at = &node.parent_id;
        }
        depth
    }

    /// The page and every page below it, each once, a parent before what is below it.
    #[must_use]
    pub fn below(&self, page_id: &str) -> Vec<&str> {
        let Some((id, _)) = self.pages.get_key_value(page_id) else {
            return Vec::new();
        };
        let mut found: Vec<&str> = vec![id.as_str()];
        let mut seen: HashSet<&str> = HashSet::from([id.as_str()]);
        let mut next = 0;
        while let Some(at) = found.get(next).copied() {
            next += 1;
            for child in self.children.get(at).into_iter().flatten() {
                if seen.insert(child.as_str()) {
                    found.push(child.as_str());
                }
            }
        }
        found
    }

    /// How many levels the page and the pages below it take: 1 for a page with none
    /// below it, 0 for no page of the tree.
    #[must_use]
    pub fn height(&self, page_id: &str) -> usize {
        let below = self.below(page_id);
        let mut levels: HashMap<&str, usize> = HashMap::with_capacity(below.len());
        // Parents come first: a page's level is its parent's and one.
        let mut height = 0;
        for id in below {
            let parent = self.parent_of(id).unwrap_or_default();
            let level = if id == page_id {
                1
            } else {
                levels.get(parent).copied().unwrap_or(0) + 1
            };
            levels.insert(id, level);
            height = height.max(level);
        }
        height
    }

    /// Checks that pages may come below `parent_id` (a page of the tree, or the empty
    /// identifier for the top): `height` levels of them, `adding` pages that the tree
    /// does not have yet.
    ///
    /// # Errors
    ///
    /// Returns [`BlockError::ParentNotOnContainer`] for a parent that is no page of the
    /// tree, [`BlockError::PageTooDeep`] if the lowest of the pages would be deeper than
    /// the limit, and [`BlockError::TooManyPages`] if the tree would have more pages
    /// than it may.
    pub fn check_room(
        &self,
        parent_id: &str,
        height: usize,
        adding: usize,
        limits: PageLimits,
    ) -> Result<(), BlockError> {
        if !parent_id.is_empty() && !self.contains(parent_id) {
            return Err(BlockError::ParentNotOnContainer);
        }
        if self.depth(parent_id) + height > depth_limit(limits) {
            return Err(BlockError::PageTooDeep {
                limit: limits.depth,
            });
        }
        if adding > 0 && self.len() + adding > usize::try_from(limits.pages).unwrap_or(usize::MAX) {
            return Err(BlockError::TooManyPages {
                limit: limits.pages,
            });
        }
        Ok(())
    }

    /// Checks that the tree as a whole is within `limits`, as a copy of it would be made
    /// anew: no page deeper, and no more pages, than they let a wiki have.
    ///
    /// # Errors
    ///
    /// Returns [`BlockError::PageTooDeep`] or [`BlockError::TooManyPages`], as
    /// [`PageTree::check_room`] does.
    pub fn check_whole(&self, limits: PageLimits) -> Result<(), BlockError> {
        let height = self
            .siblings("", "")
            .iter()
            .map(|top| self.height(&top.id))
            .max()
            .unwrap_or(0);
        Self::default().check_room("", height, self.len(), limits)
    }

    /// Checks that the page `page_id` may move below `parent_id`, with every page below
    /// it: neither the page itself nor a page below it, and no deeper than the limit.
    ///
    /// # Errors
    ///
    /// Returns [`BlockError::ParentBelowBlock`] for the page itself or a page below it,
    /// and what [`PageTree::check_room`] returns for the rest.
    pub fn check_move(
        &self,
        page_id: &str,
        parent_id: &str,
        limits: PageLimits,
    ) -> Result<(), BlockError> {
        if !parent_id.is_empty() && self.below(page_id).contains(&parent_id) {
            return Err(BlockError::ParentBelowBlock);
        }
        if !parent_id.is_empty() && !self.contains(parent_id) {
            return Err(BlockError::ParentNotOnContainer);
        }
        let height = self.height(page_id);
        // Pages deeper than a limit lowered since may still move, as long as no deeper:
        // among their siblings too, however far past the limit they are.
        let deepest_now = (self.depth(page_id) + height).saturating_sub(1);
        let deepest = self.depth(parent_id) + height;
        if deepest > depth_limit(limits) && deepest > deepest_now {
            return Err(BlockError::PageTooDeep {
                limit: limits.depth,
            });
        }
        Ok(())
    }

    /// Whether the page is already below `parent_id` at the place `after` says: a move
    /// there changes nothing.
    ///
    /// # Errors
    ///
    /// Returns [`BlockError::AfterNotSibling`] if `after` names no other page below the
    /// parent.
    pub fn is_at(
        &self,
        page_id: &str,
        parent_id: &str,
        after: Option<&str>,
    ) -> Result<bool, BlockError> {
        let at = place_index(&self.siblings(parent_id, page_id), after)?;
        let now = self
            .siblings(parent_id, "")
            .iter()
            .position(|page| page.id == page_id);
        Ok(now == Some(at))
    }

    /// The pages below `parent_id`, the empty identifier for the top, but `except`, in
    /// the order they are listed in: their identifiers and their orders.
    #[must_use]
    pub fn siblings(&self, parent_id: &str, except: &str) -> Vec<PageNode> {
        let mut siblings: Vec<PageNode> = self
            .children
            .get(parent_id)
            .into_iter()
            .flatten()
            .filter(|id| id.as_str() != except)
            .filter_map(|id| {
                self.pages.get(id).map(|node| PageNode {
                    id: id.clone(),
                    parent_id: parent_id.to_owned(),
                    order: node.order.clone(),
                    ..PageNode::default()
                })
            })
            .collect();
        sort_pages(&mut siblings);
        siblings
    }

    /// Where a page goes below `parent_id` (the empty identifier for the top) at the
    /// place `after` says, among the pages there but `except` (the page itself, when it
    /// is moved there): right after the page of that identifier, first for the empty
    /// identifier, and last for `None`.
    ///
    /// # Errors
    ///
    /// Returns [`BlockError::AfterNotSibling`] if `after` names no other page below the
    /// parent.
    pub fn place(
        &self,
        parent_id: &str,
        after: Option<&str>,
        except: &str,
    ) -> Result<Place, BlockError> {
        let siblings = self.siblings(parent_id, except);
        let at = place_index(&siblings, after)?;
        Ok(place_at(&siblings, at))
    }
}

/// The deepest a page may be, as an index.
fn depth_limit(limits: PageLimits) -> usize {
    usize::try_from(limits.depth).unwrap_or(usize::MAX)
}

/// The index among `siblings` that `after` names: right after the page of that
/// identifier, first for the empty identifier, and last for `None`.
fn place_index(siblings: &[PageNode], after: Option<&str>) -> Result<usize, BlockError> {
    Ok(match after {
        None => siblings.len(),
        Some("") => 0,
        Some(after) => {
            siblings
                .iter()
                .position(|page| page.id == after)
                .ok_or(BlockError::AfterNotSibling)?
                + 1
        }
    })
}

/// The place at index `at` of `siblings`, listed in their order: between the orders of
/// the two it goes between where there is a short one, and otherwise, or where two of
/// the siblings have one order or one has none, with every sibling numbered anew.
fn place_at(siblings: &[PageNode], at: usize) -> Place {
    let before = at.checked_sub(1).and_then(|index| siblings.get(index));
    let behind = siblings.get(at);
    let between: Result<String, OrderError> = order_between(
        before.map(|page| page.order.as_str()),
        behind.map(|page| page.order.as_str()),
    );
    let in_order = siblings.iter().all(|page| is_order(&page.order))
        && siblings
            .windows(2)
            .all(|pair| pair[0].order < pair[1].order);
    if in_order
        && let Ok(order) = between
        && order.len() <= ORDER_MAX_CHARS
    {
        return Place {
            order,
            renumbered: Vec::new(),
        };
    }
    // Two of the same order, one that is no order, or no short one left between them.
    let mut orders = spread_orders(siblings.len() + 1);
    let order = orders.remove(at);
    let renumbered = siblings
        .iter()
        .zip(orders)
        .filter(|(page, order)| page.order != *order)
        .map(|(page, order)| (page.id.clone(), order))
        .collect();
    Place { order, renumbered }
}

/// How many digits an order has, for the arithmetic of [`spread_orders`].
const BASE: u128 = 62;
const _: () = assert!(DIGITS.len() == 62, "BASE is the number of digits");

/// `count` orders, each after the one before, spread evenly over the orders of as few
/// digits as leave room between every two: short, and with room at both ends.
#[must_use]
pub fn spread_orders(count: usize) -> Vec<String> {
    let base = BASE;
    // A count is less than any `u128`.
    let slots = u128::try_from(count).unwrap_or(u128::MAX).saturating_add(1);
    // Room for at least one order between every two and at the ends.
    let mut width = 1_u32;
    while base.pow(width) < slots.saturating_mul(2) {
        width += 1;
    }
    let span = base.pow(width);
    (1..slots)
        .map(|index| {
            let mut value = index * span / slots;
            let mut digits: Vec<char> = Vec::new();
            for _ in 0..width {
                let digit = usize::try_from(value % base).unwrap_or_default();
                digits.push(char::from(DIGITS[digit]));
                value /= base;
            }
            // Least first: the order is the other way, and does not end in the least
            // digit, which leaves the same fraction.
            let order: String = digits.into_iter().rev().collect();
            order.trim_end_matches(char::from(DIGITS[0])).to_owned()
        })
        .collect()
}

#[cfg(test)]
mod tests;
