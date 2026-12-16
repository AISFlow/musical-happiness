//! Batched external reference title resolution for cross-workspace container copies.

use std::collections::{HashMap, HashSet};

use fvoci_model::{Block, Container, LinkedBlock, is_id};
use fvoci_store::ContainerAccessFacts;

use crate::app::{App, MAX_REFERENCE_IDS};
use crate::error::AppError;
use crate::permissions::{self, Actor, ContainerFacts, ContainerScope};

/// Collects unique external block identifiers referenced by `blocks` (excluding blocks
/// already present in the copy).
pub(super) fn collect_external_ref_ids(blocks: &[Block]) -> Vec<String> {
    let internal_ids: HashSet<&str> = blocks.iter().map(|b| b.id.as_str()).collect();
    let mut external_ref_ids = Vec::new();
    let mut seen_refs = HashSet::new();
    for block in blocks {
        if let Some(body) = &block.body {
            for ref_id in body.reference_ids() {
                if !internal_ids.contains(ref_id)
                    && is_id(ref_id)
                    && seen_refs.insert(ref_id.to_owned())
                {
                    external_ref_ids.push(ref_id.to_owned());
                }
            }
        }
    }
    external_ref_ids
}

/// Resolves titles for external blocks referenced by a copied container using batched
/// container-access fact lookups instead of per-container queries.
///
/// Only blocks on shared containers of the source workspace (`ref_app`) where `user_id`
/// both holds a reading grant and an enrolled membership (direct or inherited team role)
/// have their titles included — never diaries, built-in templates, or open boards the
/// copier is not a member of.
pub(super) async fn resolve_external_titles(
    ref_app: &App,
    user_id: &str,
    source_actor: Actor,
    external_ref_ids: &[String],
) -> Result<HashMap<String, String>, AppError> {
    if external_ref_ids.is_empty() || user_id.is_empty() {
        return Ok(HashMap::new());
    }
    let mut member_containers: HashMap<String, Option<Container>> = HashMap::new();
    let mut external_titles = HashMap::new();
    for chunk in external_ref_ids.chunks(MAX_REFERENCE_IDS) {
        let asked: Vec<&str> = chunk.iter().map(String::as_str).collect();
        let blocks = ref_app.store().named_blocks(&asked).await?;
        let mut uncached = Vec::new();
        let mut seen = HashSet::new();
        for block in &blocks {
            let cid = block.container_id.as_str();
            if !member_containers.contains_key(cid) && seen.insert(cid) {
                uncached.push(cid);
            }
        }
        if !uncached.is_empty() {
            let mut fetched = ref_app
                .store()
                .container_access_facts_many(&uncached, user_id)
                .await?;
            for cid in uncached {
                let allowed = fetched
                    .remove(cid)
                    .and_then(|facts| member_readable_container(ref_app, source_actor, facts));
                member_containers.insert(cid.to_owned(), allowed);
            }
        }
        for block in &blocks {
            if let Some(Some(container)) = member_containers.get(&block.container_id)
                && let Some(linked) = LinkedBlock::of(block, container)
                    .or_else(|| LinkedBlock::view_of(block, container))
            {
                external_titles.insert(linked.id, linked.title);
            }
        }
    }
    Ok(external_titles)
}

fn member_readable_container(
    ref_app: &App,
    actor: Actor,
    facts: ContainerAccessFacts,
) -> Option<Container> {
    let container = facts.container?;
    if !ref_app.reaches_container(&container) || !ref_app.reaches_workspace(&container.workspace_id)
    {
        return None;
    }
    let direct = facts.member.is_some();
    let inherited = actor.works_there() && facts.team_role.is_some();
    if actor.workspace.is_none() || !(direct || inherited) {
        return None;
    }
    let grant = permissions::grant(
        actor,
        ContainerFacts {
            team_role: facts.team_role,
            scope: ContainerScope::of(&container),
            role: facts.member.as_ref().map(|member| member.role),
        },
    );
    grant.reads().then_some(container)
}
