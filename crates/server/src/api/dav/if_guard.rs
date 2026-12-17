//! Shared RFC 4918 `If` header evaluation (`412 Precondition Failed`) and active write-lock
//! enforcement (`423 Locked` with `<D:lock-token-submitted>`).
//!
//! `If` is ALWAYS evaluated before checking active write locks so failing `If` conditions
//! return `412` while satisfied `If` conditions missing a required lock token return `423`.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use axum::http::header::{IF_MATCH, IF_NONE_MATCH};
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use fvoci_model::dav::{
    DavGuardReach, DavGuardTarget, DavLockRecord, DavNode, DavWriteGuard, first_unsatisfied_lock,
};
use fvoci_webdav::{
    Depth, EntityTag, Href, IfHeader, LockScope, LockToken, PathMode, Precondition, Property,
    ResourceState, ResourceTag,
};

use super::origin::{DavRoute, parse_dav_uri};
use super::{DavContext, DavReject, dav_precondition_response, header_error_response, reject};
use crate::app::dav::ResolvedDavNode;
use crate::auth::now_millis;

/// What a write does with the node its request found at a place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Taken {
    /// It writes whatever is at the place when it writes (`PUT`, `MKCOL`, a destination).
    Place,
    /// It acts on the node, which must still be the member there (`DELETE`, `PROPPATCH`,
    /// `MOVE`'s source).
    Node,
    /// It reads the node, which must still be the member there, and asks no lock of it
    /// (`COPY`'s source).
    Read,
}

/// Target whose active locks must be satisfied by submitted `If` tokens.
pub(super) struct LockTarget<'a> {
    /// What the write does with the node found there.
    pub(super) taken: Taken,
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
    /// The member's name in its parent (the last segment of its path).
    pub(super) name: &'a str,
}

/// What a write's `If` and lock checks let through: the store checks it again in the
/// write's own transaction, with the tree held, so that a lock taken or a change made
/// after the checks stops the write ([`DavWriteGuard`]).
pub(super) struct WriteChecks {
    user_id: String,
    tokens: Vec<String>,
    places: Vec<Place>,
    now: i64,
}

/// One place of [`WriteChecks`], owned.
struct Place {
    root_id: String,
    node_id: Option<String>,
    parent_id: Option<String>,
    name: String,
    membership: bool,
    reach: DavGuardReach,
    /// Whether the request's conditions read the place, found holding `etag`.
    checked: bool,
    etag: Option<String>,
}

impl WriteChecks {
    /// The places, as a guard borrows them.
    pub(super) fn targets(&self) -> Vec<DavGuardTarget<'_>> {
        self.places
            .iter()
            .map(|place| DavGuardTarget {
                root_id: &place.root_id,
                node_id: place.node_id.as_deref(),
                parent_id: place.parent_id.as_deref(),
                name: &place.name,
                membership: place.membership,
                reach: place.reach,
                seen_etag: place.checked.then_some(place.etag.as_deref()),
            })
            .collect()
    }

    /// The guard of `targets` ([`Self::targets`]).
    pub(super) fn guard<'a>(&'a self, targets: &'a [DavGuardTarget<'a>]) -> DavWriteGuard<'a> {
        DavWriteGuard {
            user_id: &self.user_id,
            tokens: &self.tokens,
            targets,
            now: self.now,
        }
    }
}

/// Whether the request's conditions read the state of its target (`If-Match`,
/// `If-None-Match`, or an entity tag in `If`, which is written in brackets).
fn reads_state(headers: &HeaderMap) -> bool {
    headers.contains_key(IF_MATCH)
        || headers.contains_key(IF_NONE_MATCH)
        || headers
            .get("if")
            .is_some_and(|raw| raw.as_bytes().contains(&b'['))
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
/// across `targets`, returning what they let through for the write to check again.
pub(super) async fn check_if_and_locks(
    ctx: &DavContext,
    headers: &HeaderMap,
    req_resolved: &ResolvedDavNode,
    targets: &[LockTarget<'_>],
) -> Result<WriteChecks, DavReject> {
    let now = now_millis();
    let submitted = evaluate_if_header(ctx, headers, req_resolved, now).await?;
    let tokens: Vec<String> = submitted.into_iter().collect();
    for target in targets {
        check_one_lock_target(ctx, target, &tokens, now).await?;
    }
    let reads_state = reads_state(headers);
    let req_node = req_resolved.node.as_ref().map(|node| node.id.as_str());
    let places = targets
        .iter()
        .map(|target| {
            let found = target.node.map(|node| node.id.as_str());
            // The request's conditions are of its own target alone.
            let is_request =
                found == req_node && target.ancestor_ids == req_resolved.ancestor_ids.as_slice();
            // The tree the request was let write: its path starts at the root.
            let root_id = target.ancestor_ids.first().map(String::as_str).or(found);
            // A write of a place takes whatever is there; one of a root, the root.
            let of_node = target.taken != Taken::Place || target.ancestor_ids.is_empty();
            Place {
                checked: reads_state && is_request,
                etag: target.node.map(|node| node.etag.clone()),
                root_id: root_id.unwrap_or_default().to_owned(),
                node_id: found.filter(|_| of_node).map(str::to_owned),
                parent_id: target.ancestor_ids.last().cloned(),
                name: target.name.to_owned(),
                membership: target.check_parent_membership,
                reach: match (target.taken, target.check_subtree) {
                    (Taken::Read, _) => DavGuardReach::Presence,
                    (_, true) => DavGuardReach::Subtree,
                    (_, false) => DavGuardReach::Place,
                },
            }
        })
        .collect();
    Ok(WriteChecks {
        user_id: ctx.verified.user_id.clone(),
        tokens,
        places,
        now,
    })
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
        DavRoute::ServiceRoot
        | DavRoute::Tus(_)
        | DavRoute::VaultRoot
        | DavRoute::VaultPersonal(_)
        | DavRoute::VaultWorkspace { .. } => return Ok((None, Vec::new())),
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
    tokens: &[String],
    now: i64,
) -> Result<(), DavReject> {
    if target.taken == Taken::Read {
        return Ok(());
    }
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
    if let Some(blocking_node) = first_unsatisfied_lock(&active, tokens, &ctx.verified.user_id) {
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
