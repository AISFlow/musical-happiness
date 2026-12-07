//! Shared RFC 4918 `If` header evaluation (`412 Precondition Failed`) and active write-lock
//! enforcement (`423 Locked` with `<D:lock-token-submitted>`).
//!
//! `If` is ALWAYS evaluated before checking active write locks so failing `If` conditions
//! return `412` while satisfied `If` conditions missing a required lock token return `423`.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use fvoci_model::dav::{DavLockRecord, DavNode};
use fvoci_webdav::{
    Depth, EntityTag, Href, IfHeader, LockScope, LockToken, PathMode, Precondition, Property,
    ResourceState, ResourceTag,
};

use super::origin::{DavRoute, parse_dav_uri};
use super::{DavContext, DavReject, dav_precondition_response, header_error_response, reject};
use crate::app::dav::ResolvedDavNode;
use crate::auth::now_millis;

/// Target whose active locks must be satisfied by submitted `If` tokens.
pub(super) struct LockTarget<'a> {
    /// Strict ancestor node IDs from root down to `node`'s parent (inclusive).
    pub(super) ancestor_ids: &'a [String],
    /// Existing target node (`None` when creating a new member under `ancestor_ids.last()`).
    pub(super) node: Option<&'a DavNode>,
    /// Whether descendant locks under `node` must also be satisfied (`DELETE`, `MOVE`, overwrite).
    pub(super) check_subtree: bool,
    /// Whether direct (`Depth: 0`) locks on the parent (`ancestor_ids.last()`) also block.
    pub(super) check_parent_membership: bool,
    /// Fallback href for `<D:lock-token-submitted><D:href>` if a descendant lock conflicts.
    pub(super) fallback_href: Href,
    /// Map of known ancestor/target node IDs to their canonical hrefs.
    pub(super) href_map: BTreeMap<String, Href>,
}

/// Evaluates an optional `If` header alone (for read methods or `UNLOCK`).
/// Returns `400` on malformed `If`, `412` when `If` evaluates to `false`.
pub(super) async fn evaluate_if_only(
    ctx: &DavContext,
    headers: &HeaderMap,
    req_resolved: &ResolvedDavNode,
) -> Result<(), DavReject> {
    if headers.get("if").is_none() {
        return Ok(());
    }
    let _ = evaluate_if_header(ctx, headers, req_resolved, now_millis()).await?;
    Ok(())
}

/// Enforces RFC 4918 `If` preconditions (`412`) FIRST and active write locks (`423`) SECOND
/// across `targets`, returning the set of submitted lock token UUIDs.
pub(super) async fn check_if_and_locks(
    ctx: &DavContext,
    headers: &HeaderMap,
    req_resolved: &ResolvedDavNode,
    targets: &[LockTarget<'_>],
) -> Result<BTreeSet<String>, DavReject> {
    let now = now_millis();
    let submitted = evaluate_if_header(ctx, headers, req_resolved, now).await?;
    for target in targets {
        check_one_lock_target(ctx, target, &submitted, now).await?;
    }
    Ok(submitted)
}

/// Evaluates an optional `If` header against `req_resolved` and every `<Resource-Tag>` URI,
/// returning all submitted lock token UUIDs or `412 Precondition Failed`.
pub(super) async fn evaluate_if_header(
    ctx: &DavContext,
    headers: &HeaderMap,
    req_resolved: &ResolvedDavNode,
    now: i64,
) -> Result<BTreeSet<String>, DavReject> {
    let Some(raw) = headers.get("if") else {
        return Ok(BTreeSet::new());
    };
    let parsed =
        IfHeader::try_from(raw.as_bytes()).map_err(|err| reject(header_error_response(&err)))?;

    let req_state = load_node_if_state(ctx, req_resolved, now).await?;
    let mut tagged_states: BTreeMap<String, (Option<EntityTag>, Vec<LockToken>)> = BTreeMap::new();
    for tag in parsed.resources() {
        let state = load_tagged_if_state(ctx, headers, tag, now).await?;
        tagged_states.insert(tag.as_str().to_owned(), state);
    }

    let holds = parsed.evaluate(|tag| match tag {
        None => ResourceState {
            etag: req_state.0.as_ref(),
            locks: &req_state.1,
        },
        Some(t) => match tagged_states.get(t.as_str()) {
            Some((etag, locks)) => ResourceState {
                etag: etag.as_ref(),
                locks,
            },
            None => ResourceState::default(),
        },
    });
    if !holds {
        return Err(reject(StatusCode::PRECONDITION_FAILED.into_response()));
    }
    Ok(parsed.submitted().map(|t| t.id().to_owned()).collect())
}

/// Checks RFC 4918 §6.1 / §7.6 lock satisfaction grouped by lock root node: an exclusive
/// lock requires its exact token; shared locks on a node are satisfied when any one of that
/// node's active shared lock tokens is submitted.
pub(super) fn first_unsatisfied_lock_node<'a>(
    locks: &'a [DavLockRecord],
    submitted: &BTreeSet<String>,
) -> Option<&'a str> {
    let mut by_node: BTreeMap<&'a str, Vec<&'a DavLockRecord>> = BTreeMap::new();
    for lock in locks {
        by_node.entry(lock.node_id.as_str()).or_default().push(lock);
    }
    for (node_id, node_locks) in by_node {
        let has_exclusive = node_locks.iter().any(|l| l.scope == "exclusive");
        let satisfied = if has_exclusive {
            node_locks.iter().all(|l| submitted.contains(&l.token))
        } else {
            node_locks.iter().any(|l| submitted.contains(&l.token))
        };
        if !satisfied {
            return Some(node_id);
        }
    }
    None
}

/// Parsed protocol fields for one active lock record, ready to borrow into [`ActiveLock`].
pub(super) struct ParsedLockParts<'a> {
    pub(super) node_id: &'a str,
    pub(super) scope: LockScope,
    pub(super) depth: Depth,
    pub(super) owner: Option<Property>,
    pub(super) timeout: Duration,
    pub(super) token: LockToken,
}

/// Converts a stored `dav_locks` row into protocol-level parts for `<D:activelock>`.
pub(super) fn parse_lock_parts(rec: &DavLockRecord, now: i64) -> Option<ParsedLockParts<'_>> {
    let scope = match rec.scope.as_str() {
        "exclusive" => LockScope::Exclusive,
        "shared" => LockScope::Shared,
        _ => return None,
    };
    let depth = match rec.depth.as_str() {
        "0" => Depth::Zero,
        "infinity" => Depth::Infinity,
        _ => return None,
    };
    let token = LockToken::from_id(&rec.token)?;
    let owner = rec
        .owner_xml
        .as_deref()
        .and_then(|xml| Property::from_xml(xml).ok());
    let remaining_ms = rec.expires_at.saturating_sub(now).max(0);
    let timeout = Duration::from_secs(u64::try_from(remaining_ms / 1_000).unwrap_or(0));
    Some(ParsedLockParts {
        node_id: rec.node_id.as_str(),
        scope,
        depth,
        owner,
        timeout,
        token,
    })
}

async fn load_node_if_state(
    ctx: &DavContext,
    resolved: &ResolvedDavNode,
    now: i64,
) -> Result<(Option<EntityTag>, Vec<LockToken>), DavReject> {
    if let Some(node) = &resolved.node {
        let anc_ids: Vec<&str> = resolved.ancestor_ids.iter().map(String::as_str).collect();
        let locks = ctx
            .org_app()
            .list_covering_dav_locks(&anc_ids, &node.id, now)
            .await
            .map_err(|err| reject(err.into_response()))?;
        let tokens = locks
            .iter()
            .filter_map(|l| LockToken::from_id(&l.token))
            .collect();
        let etag = EntityTag::strong(&node.etag).ok();
        return Ok((etag, tokens));
    }
    if let Some(parent) = &resolved.parent {
        let parent_anc: Vec<&str> = resolved.ancestor_ids
            [..resolved.ancestor_ids.len().saturating_sub(1)]
            .iter()
            .map(String::as_str)
            .collect();
        let locks = ctx
            .org_app()
            .list_covering_dav_locks(&parent_anc, &parent.id, now)
            .await
            .map_err(|err| reject(err.into_response()))?;
        let tokens = locks
            .iter()
            .filter(|l| l.depth == "infinity")
            .filter_map(|l| LockToken::from_id(&l.token))
            .collect();
        return Ok((None, tokens));
    }
    Ok((None, Vec::new()))
}

async fn load_tagged_if_state(
    ctx: &DavContext,
    headers: &HeaderMap,
    tag: &ResourceTag,
    now: i64,
) -> Result<(Option<EntityTag>, Vec<LockToken>), DavReject> {
    let Ok(route) = parse_dav_uri(
        &ctx.root_app,
        headers,
        ctx.peer,
        tag.as_str(),
        PathMode::Lookup,
    ) else {
        return Ok((None, Vec::new()));
    };
    let (access, segs) = match route {
        DavRoute::Personal(s) => {
            match ctx.root_app.resolve_personal_dav_root(&ctx.verified).await {
                Ok(a) => (a, s),
                Err(_) => return Ok((None, Vec::new())),
            }
        }
        DavRoute::Workspace {
            workspace_id,
            segments,
        } => match ctx
            .root_app
            .resolve_workspace_dav_root(&ctx.verified, &workspace_id)
            .await
        {
            Ok(a) => (a, segments),
            Err(_) => return Ok((None, Vec::new())),
        },
        DavRoute::ServiceRoot | DavRoute::Tus(_) => return Ok((None, Vec::new())),
    };
    let resolved = ctx
        .org_app()
        .resolve_dav_path(&access.root, &segs)
        .await
        .map_err(|err| reject(err.into_response()))?;
    load_node_if_state(ctx, &resolved, now).await
}

async fn check_one_lock_target(
    ctx: &DavContext,
    target: &LockTarget<'_>,
    submitted: &BTreeSet<String>,
    now: i64,
) -> Result<(), DavReject> {
    let mut active: Vec<DavLockRecord> = Vec::new();
    if target.check_parent_membership
        && let Some(parent_id) = target.ancestor_ids.last()
    {
        let parent_anc: Vec<&str> = target.ancestor_ids
            [..target.ancestor_ids.len().saturating_sub(1)]
            .iter()
            .map(String::as_str)
            .collect();
        let p_locks = ctx
            .org_app()
            .list_covering_dav_locks(&parent_anc, parent_id, now)
            .await
            .map_err(|err| reject(err.into_response()))?;
        active.extend(p_locks);
    }
    if let Some(node) = target.node {
        let anc_ids: Vec<&str> = target.ancestor_ids.iter().map(String::as_str).collect();
        let n_locks = ctx
            .org_app()
            .list_covering_dav_locks(&anc_ids, &node.id, now)
            .await
            .map_err(|err| reject(err.into_response()))?;
        active.extend(n_locks);
        if target.check_subtree {
            let sub = ctx
                .org_app()
                .list_subtree_dav_locks(&node.id, now)
                .await
                .map_err(|err| reject(err.into_response()))?;
            active.extend(sub);
        }
    }
    if let Some(blocking_node) = first_unsatisfied_lock_node(&active, submitted) {
        let href = target
            .href_map
            .get(blocking_node)
            .cloned()
            .unwrap_or_else(|| target.fallback_href.clone());
        return Err(reject(dav_precondition_response(
            StatusCode::LOCKED,
            &Precondition::LockTokenSubmitted(href),
        )));
    }
    Ok(())
}
