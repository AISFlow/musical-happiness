//! A local graph: the card, page or unit it is around, and what is one or two links
//! away from it, as a walk of the graph reads it a step at a time.
//!
//! Each step is held to what the whole graph is held to: the containers the reader
//! reads ([`App::workspace_graph`] gives them), no diary, no template, nothing in the
//! trash. A step reads the links that touch the blocks it is at
//! ([`fvoci_store::Store::graph_links_touching`]) and what their cards' relations name,
//! and goes on from the blocks it found; a board a link names by one of its views is a
//! node the walk does not go on from; the links of what the last step took are read
//! too, for the edges among them. The graph has at most
//! [`GRAPH_LOCAL_MAX_NODES`]: what the limit leaves out of a step, the blocks the most
//! linked to the step first, marks it `truncated`, and the next step goes on from what
//! was taken alone.

use std::collections::{BTreeMap, HashMap, HashSet};

use fvoci_model::{
    BlockType, Container, GRAPH_LOCAL_MAX_NODES, GraphKinds, GraphNodeKind, WorkspaceGraph,
    relation_property_ids,
};
use fvoci_store::{GraphBlock, GraphLink, RelationTargets};

use super::{App, Chosen, GraphFocus, link_ends, relation_links};
use crate::error::AppError;

/// How many links one step of the walk reads at most: four for each node the graph may
/// have. A step that touches more is shown in part (`truncated`).
const LINKS_PER_STEP: usize = 4 * GRAPH_LOCAL_MAX_NODES;

/// A walk of the graph from the block a local graph is around.
struct Walk<'r> {
    /// The containers the reader reads, of the kinds asked for.
    read: &'r BTreeMap<String, Container>,
    /// Their identifiers.
    ids: Vec<&'r str>,
    /// The kinds of node asked for.
    kinds: GraphKinds,
    /// The types of the blocks of those kinds.
    types: Vec<BlockType>,
    /// The most nodes the graph has.
    limit: usize,
    /// What the walk took, the block it is around first.
    chosen: Chosen,
    /// Every link the walk read.
    links: Vec<GraphLink>,
}

impl Walk<'_> {
    /// Whether a container is a node of the graph: one the reader reads, of a kind asked.
    fn shows_container(&self, id: &str) -> bool {
        self.read.get(id).is_some_and(|container| {
            GraphNodeKind::of_container(container.kind)
                .is_some_and(|kind| self.kinds.contains(kind))
        })
    }

    /// Takes in the blocks found, then the containers named, as many as the limit lets;
    /// gives back the blocks taken, from which the next step goes on.
    fn take(&mut self, found: Vec<GraphBlock>, containers: Vec<String>) -> Vec<GraphBlock> {
        let mut taken = Vec::new();
        for block in found {
            if !self.chosen.fits(1, self.limit) {
                break;
            }
            self.chosen.ids.insert(block.id.clone());
            self.chosen.blocks.push(block.clone());
            taken.push(block);
        }
        for container in containers {
            if !self.chosen.fits(1, self.limit) {
                break;
            }
            self.chosen.ids.insert(container.clone());
            self.chosen.containers.push(container);
        }
        taken
    }
}

impl App {
    /// The local graph around `focus`, of the containers in `read` (every one the reader
    /// reads, of the kinds asked for); `None` for a focus that is not a card, page or
    /// unit on one of them, of the kinds asked: one in a diary, in the trash, of a
    /// container the reader does not read and none at all are answered alike.
    pub(super) async fn local_graph(
        &self,
        read: &BTreeMap<String, Container>,
        kinds: GraphKinds,
        focus: &GraphFocus,
        limit: usize,
    ) -> Result<Option<WorkspaceGraph>, AppError> {
        let mut walk = Walk {
            read,
            ids: read.keys().map(String::as_str).collect(),
            kinds,
            types: kinds.block_types(),
            limit: limit.clamp(1, GRAPH_LOCAL_MAX_NODES),
            chosen: Chosen::default(),
            links: Vec::new(),
        };
        let found = self
            .store()
            .graph_blocks(&walk.ids, &walk.types, &[focus.id.as_str()])
            .await?;
        let Some(center) = found.into_iter().next() else {
            return Ok(None);
        };
        let mut frontier = walk.take(vec![center], Vec::new());
        for _ in 0..focus.depth.hops() {
            if frontier.is_empty() {
                break;
            }
            frontier = self.step(&mut walk, &frontier).await?;
        }
        // The links of what the last step took were not read: those among chosen nodes
        // (excluding out-of-depth neighbors) are edges of the graph too.
        if !frontier.is_empty() {
            let blocks: Vec<&str> = walk
                .chosen
                .blocks
                .iter()
                .map(|block| block.id.as_str())
                .collect();
            let containers: Vec<&str> = walk.chosen.containers.iter().map(String::as_str).collect();
            let read = self
                .store()
                .graph_links_among(&walk.ids, &blocks, &containers, LINKS_PER_STEP)
                .await?;
            walk.chosen.truncated |= read.more;
            walk.links.extend(read.links);
        }
        let relations = self.relations_among(read, &walk.chosen).await?;
        Ok(Some(walk.chosen.into_graph(read, &walk.links, &relations)))
    }

    /// One step of the walk from `frontier`: the blocks and the containers one link away
    /// from it that the walk has not taken, the most linked to it first, then those
    /// changed last. Gives back the blocks taken.
    async fn step(
        &self,
        walk: &mut Walk<'_>,
        frontier: &[GraphBlock],
    ) -> Result<Vec<GraphBlock>, AppError> {
        let at: Vec<&str> = frontier.iter().map(|block| block.id.as_str()).collect();
        let read = self
            .store()
            .graph_links_touching(&walk.ids, &at, LINKS_PER_STEP)
            .await?;
        walk.chosen.truncated |= read.more;
        let at: HashSet<&str> = at.into_iter().collect();
        let mut weight: HashMap<String, usize> = HashMap::new();
        let mut seen_links: HashSet<(&str, &str)> = HashSet::new();
        for (source, target) in link_ends(&read.links) {
            if !seen_links.insert((source, target)) {
                continue;
            }
            let other = if at.contains(source) {
                target
            } else if at.contains(target) {
                source
            } else {
                continue;
            };
            if source != target && !walk.chosen.ids.contains(other) {
                *weight.entry(other.to_owned()).or_default() += 1;
            }
        }
        let (related, more_relations) = self.related(walk.read, frontier).await?;
        walk.chosen.truncated |= more_relations;
        for other in related {
            if !walk.chosen.ids.contains(&other) {
                *weight.entry(other).or_default() += 1;
            }
        }
        let named: Vec<&str> = weight.keys().map(String::as_str).collect();
        let mut found = self
            .store()
            .graph_blocks(&walk.ids, &walk.types, &named)
            .await?;
        let count = |id: &str| weight.get(id).copied().unwrap_or_default();
        found.sort_by(|a, b| {
            count(&b.id)
                .cmp(&count(&a.id))
                .then(b.updated_at.cmp(&a.updated_at))
                .then_with(|| a.id.cmp(&b.id))
        });
        let mut containers: Vec<String> = weight
            .keys()
            .filter(|id| walk.shows_container(id))
            .cloned()
            .collect();
        containers.sort_by(|a, b| count(b).cmp(&count(a)).then_with(|| a.cmp(b)));
        let taken = walk.take(found, containers);
        walk.links.extend(read.links);
        Ok(taken)
    }

    /// The cards linked by relations with the cards among `frontier` — both outgoing
    /// (`frontier -> other`) and incoming (`other -> frontier`) on the boards that have a
    /// relation property — plus whether the incoming scan hit `LINKS_PER_STEP`.
    async fn related(
        &self,
        read: &BTreeMap<String, Container>,
        frontier: &[GraphBlock],
    ) -> Result<(Vec<String>, bool), AppError> {
        let relation_ids: HashMap<&str, HashSet<&str>> = frontier
            .iter()
            .filter(|block| block.block_type == BlockType::Card)
            .filter_map(|card| read.get(&card.container_id))
            .map(|board| {
                (
                    board.id.as_str(),
                    relation_property_ids(&board.card_properties),
                )
            })
            .filter(|(_, ids)| !ids.is_empty())
            .collect();
        let cards: Vec<&str> = frontier
            .iter()
            .filter(|block| {
                block.block_type == BlockType::Card
                    && relation_ids.contains_key(block.container_id.as_str())
            })
            .map(|block| block.id.as_str())
            .collect();
        if cards.is_empty() {
            return Ok((Vec::new(), false));
        }
        let mut seen_pairs: HashSet<(String, String)> = HashSet::new();
        let mut named = self
            .outgoing_related(frontier, &relation_ids, &cards, &mut seen_pairs)
            .await?;
        let more = self
            .incoming_related(frontier, &relation_ids, &cards, &mut seen_pairs, &mut named)
            .await?;
        Ok((named, more))
    }

    async fn outgoing_related(
        &self,
        frontier: &[GraphBlock],
        relation_ids: &HashMap<&str, HashSet<&str>>,
        cards: &[&str],
        seen_pairs: &mut HashSet<(String, String)>,
    ) -> Result<Vec<String>, AppError> {
        let boards: Vec<&str> = relation_ids.keys().copied().collect();
        let fields = self.store().graph_card_fields(&boards, cards).await?;
        let board_of: HashMap<&str, &str> = frontier
            .iter()
            .map(|block| (block.id.as_str(), block.container_id.as_str()))
            .collect();
        let mut named = Vec::new();
        for (card, fields) in &fields {
            let Some(relations) = board_of
                .get(card.as_str())
                .and_then(|board| relation_ids.get(board))
            else {
                continue;
            };
            for (target, _) in relation_links(fields, relations) {
                if target != *card && seen_pairs.insert((card.clone(), target.clone())) {
                    named.push(target);
                }
            }
        }
        Ok(named)
    }

    async fn incoming_related(
        &self,
        frontier: &[GraphBlock],
        relation_ids: &HashMap<&str, HashSet<&str>>,
        cards: &[&str],
        seen_pairs: &mut HashSet<(String, String)>,
        named: &mut Vec<String>,
    ) -> Result<bool, AppError> {
        let mut by_board: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for block in frontier {
            if block.block_type == BlockType::Card
                && relation_ids.contains_key(block.container_id.as_str())
            {
                by_board
                    .entry(block.container_id.as_str())
                    .or_default()
                    .push(block.id.as_str());
            }
        }
        let prop_lists: Vec<(&str, Vec<&str>)> = by_board
            .keys()
            .filter_map(|&board| {
                let mut props: Vec<&str> = relation_ids.get(board)?.iter().copied().collect();
                props.sort_unstable();
                Some((board, props))
            })
            .collect();
        let lookups: Vec<RelationTargets<'_>> = prop_lists
            .iter()
            .filter_map(|(board, props)| {
                let targets = by_board.get(board)?;
                Some(RelationTargets {
                    board_id: board,
                    property_ids: props,
                    target_ids: targets,
                })
            })
            .collect();
        let incoming = self
            .store()
            .graph_cards_relating_to(&lookups, LINKS_PER_STEP)
            .await?;
        let frontier_set: HashSet<&str> = cards.iter().copied().collect();
        for (source, board_id, fields) in &incoming.cards {
            let Some(relations) = relation_ids.get(board_id.as_str()) else {
                continue;
            };
            for (target, _) in relation_links(fields, relations) {
                if target != *source
                    && frontier_set.contains(target.as_str())
                    && seen_pairs.insert((source.clone(), target))
                {
                    named.push(source.clone());
                }
            }
        }
        Ok(incoming.more)
    }
}
