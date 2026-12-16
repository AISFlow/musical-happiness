//! Snapshot-consistent source authorization and batched external reference title
//! resolution for cross-workspace container copies.

use std::collections::{HashMap, HashSet};

use fvoci_model::{Block, Container, LinkedBlock, Session, is_id};
use fvoci_store::{ContainerAccessFacts, Making};

use crate::app::{App, MAX_REFERENCE_IDS, sso};
use crate::error::AppError;
use crate::permissions::{self, Actor, ContainerFacts, ContainerScope};

/// Authorizes copying `container_id` out of `source_ws_id` using one consistent
/// `REPEATABLE READ READ ONLY` snapshot of the container facts and the caller's current
/// workspace membership, so a concurrent demotion or removal can never combine with a
/// newer container visibility change (such as flipping a private template to `Open`).
pub(super) async fn authorize_source_copy(
    source_app: &App,
    session: &Session,
    source_ws_id: &str,
    container_id: &str,
) -> Result<(), AppError> {
    let (facts, ws_access) = source_app
        .store()
        .container_access_facts_with_workspace(container_id, source_ws_id, &session.user_id)
        .await
        .map_err(|error| AppError::from(error).context("reading a board to check access"))?;
    let Some(ws_access) = ws_access else {
        return Err(AppError::not_found("board"));
    };
    sso::require_session_opens(session.into(), &ws_access.org_id, &ws_access.takes)?;
    let Some(container) = facts
        .container
        .filter(|container| source_app.reaches_container(container))
    else {
        return Err(AppError::not_found("board"));
    };
    let actor = Actor {
        org: ws_access.org_role,
        workspace: Some(ws_access.workspace_role),
    };
    let grant = permissions::grant(
        actor,
        ContainerFacts {
            team_role: facts.team_role,
            scope: ContainerScope::of(&container),
            role: facts.member.as_ref().map(|member| member.role),
        },
    );
    if !grant.sees() || grant.manages_only() {
        return Err(AppError::not_found("board"));
    }
    let has_membership =
        facts.member.is_some() || (actor.works_there() && facts.team_role.is_some());
    if !actor.works_there() || (!container.is_template && !has_membership) {
        return Err(AppError::forbidden("access denied to copy board"));
    }
    Ok(())
}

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

/// Resolves titles for external blocks referenced by a copied container using one
/// snapshot-consistent batched lookup per chunk (`named_blocks`, current workspace
/// membership, and `container_access_facts_many`).
///
/// Container authorization is scoped to each chunk (never cached across chunks) and
/// evaluated against the workspace role observed in the same snapshot, preventing stale
/// authorizations after concurrent revocations or renames.
pub(super) async fn resolve_external_titles(
    ref_app: &App,
    source_ws_id: &str,
    session: &Session,
    external_ref_ids: &[String],
) -> Result<HashMap<String, String>, AppError> {
    if external_ref_ids.is_empty() || session.user_id.is_empty() {
        return Ok(HashMap::new());
    }
    let making = Making::from(session);
    let mut external_titles = HashMap::new();
    for chunk in external_ref_ids.chunks(MAX_REFERENCE_IDS) {
        let asked: Vec<&str> = chunk.iter().map(String::as_str).collect();
        let resolved = ref_app
            .store()
            .named_blocks_with_access_facts(&asked, source_ws_id, &session.user_id)
            .await?;
        let Some(ws_access) = resolved
            .workspace_access
            .filter(|access| access.takes.opened_by(making))
        else {
            continue;
        };
        let actor = Actor {
            org: ws_access.org_role,
            workspace: Some(ws_access.workspace_role),
        };
        let mut member_containers: HashMap<String, Option<Container>> =
            HashMap::with_capacity(resolved.containers.len());
        for (cid, facts) in resolved.containers {
            member_containers.insert(cid, member_readable_container(ref_app, actor, facts));
        }
        for block in &resolved.blocks {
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
