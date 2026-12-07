//! RFC 4918 Class 2 `LOCK` and `UNLOCK` handlers (exclusive & shared locks, `Depth: 0 |
//! infinity`, direct & indirect lock refresh, and RFC 4918 §7.3 unmapped-URL locks).

use std::collections::{BTreeMap, BTreeSet};

use axum::body::Body;
use axum::http::header::CONTENT_TYPE;
use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use fvoci_model::dav::{
    DavGuardReach, DavGuardTarget, DavLockRecord, DavNode, DavNodeKind, DavRefusal, DavWriteGuard,
};
use fvoci_webdav::{
    ActiveLock, Depth, Header, HeaderError, Href, LockInfo, LockRequest, LockToken, Method,
    Precondition, Property, ResourceKind, StateToken, Timeout, lock_response,
};

use super::if_guard::{ParsedLockParts, evaluate_if_header, evaluate_if_only, parse_lock_parts};
use super::propfind::node_resource_kind;
use super::{
    DavContext, DavReject, ancestor_href_map, body_error_response, dav_precondition_response,
    header_error_response, href_for_node, read_bounded_xml, reject, xml_response,
};
use crate::app::dav::{
    DavCreateLock, DavLockAt, DavLockGrant, DavWriteError, LockOverride, ResolvedDavNode,
};
use crate::auth::now_millis;

/// Default lock timeout when the client omits `Timeout` or asks for `Infinite` (30 min).
const DEFAULT_LOCK_TIMEOUT_SECS: u64 = 1_800;

/// Maximum granted lock timeout (24 hours).
const MAX_LOCK_TIMEOUT_SECS: u64 = 86_400;

const HDR_LOCK_TOKEN: HeaderName = HeaderName::from_static("lock-token");

/// Handles RFC 4918 Class 2 `LOCK` (new exclusive/shared lock on existing or unmapped URL,
/// and direct or indirect lock refresh on an empty body).
pub(super) async fn handle_lock(ctx: &DavContext, req_headers: &HeaderMap, body: Body) -> Response {
    if !ctx.root_access.can_write {
        return StatusCode::FORBIDDEN.into_response();
    }
    let raw = match read_bounded_xml(body).await {
        Ok(b) => b,
        Err(resp) => return resp.into_response(),
    };
    let parsed = match LockRequest::parse(&raw) {
        Ok(req) => req,
        Err(err) => return body_error_response(&err),
    };
    let timeout_secs = match grant_timeout_secs(req_headers) {
        Ok(secs) => secs,
        Err(resp) => return resp.into_response(),
    };
    let resolved = match ctx.resolve_target().await {
        Ok(r) => r,
        Err(resp) => return resp.into_response(),
    };
    match parsed {
        LockRequest::Refresh => {
            handle_lock_refresh(ctx, req_headers, &resolved, timeout_secs).await
        }
        LockRequest::New(info) => {
            handle_lock_create(ctx, req_headers, &resolved, &info, timeout_secs).await
        }
    }
}

/// Handles RFC 4918 Class 2 `UNLOCK` (`204 No Content` or `409 <D:lock-token-matches-request-uri/>`).
pub(super) async fn handle_unlock(ctx: &DavContext, req_headers: &HeaderMap) -> Response {
    if !ctx.root_access.can_write {
        return StatusCode::FORBIDDEN.into_response();
    }
    let Some(raw_token) = req_headers.get(&HDR_LOCK_TOKEN) else {
        return header_error_response(&HeaderError::Malformed(Header::LockToken));
    };
    let state_token = match StateToken::try_from(raw_token.as_bytes()) {
        Ok(tok) => tok,
        Err(err) => return header_error_response(&err),
    };
    let resolved = match ctx.resolve_target().await {
        Ok(r) => r,
        Err(resp) => return resp.into_response(),
    };
    if let Err(resp) = evaluate_if_only(ctx, req_headers, &resolved).await {
        return resp.into_response();
    }
    let Some(target) = resolved.node else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let StateToken::Lock(lock_token) = state_token else {
        return dav_precondition_response(
            StatusCode::CONFLICT,
            &Precondition::LockTokenMatchesRequestUri,
        );
    };
    let anc_ids: Vec<&str> = resolved.ancestor_ids.iter().map(String::as_str).collect();
    let now = now_millis();
    let covering = match ctx
        .org_app()
        .list_covering_dav_locks(&anc_ids, &target.id, now)
        .await
    {
        Ok(locks) => locks,
        Err(err) => return err.into_response(),
    };
    if let Some(lock) = covering.iter().find(|l| l.token == lock_token.id())
        && !may_end(ctx, lock)
    {
        return StatusCode::FORBIDDEN.into_response();
    }
    match ctx
        .org_app()
        .unlock_dav_lock(lock_token.id(), &anc_ids, &target.id, now)
        .await
    {
        Ok(true) => StatusCode::NO_CONTENT.into_response(),
        Ok(false) => dav_precondition_response(
            StatusCode::CONFLICT,
            &Precondition::LockTokenMatchesRequestUri,
        ),
        Err(err) => err.into_response(),
    }
}

/// Whether the caller may end or refresh `lock`: their own, or any of a root they
/// administer (RFC 4918 §6.4). The owner of a lock never changes.
fn may_end(ctx: &DavContext, lock: &DavLockRecord) -> bool {
    lock.owner_user_id == ctx.verified.user_id || ctx.root_access.lock_override == LockOverride::Any
}

async fn handle_lock_create(
    ctx: &DavContext,
    req_headers: &HeaderMap,
    resolved: &ResolvedDavNode,
    info: &LockInfo,
    timeout_secs: i32,
) -> Response {
    let depth_hdr = req_headers.get("depth").map(HeaderValue::as_bytes);
    let target_kind = resolved
        .node
        .as_ref()
        .map_or(ResourceKind::Resource, node_resource_kind);
    let depth = match Depth::for_method(Method::Lock, target_kind, depth_hdr) {
        Ok(d) => d,
        Err(err) => return header_error_response(&err),
    };
    let now = now_millis();
    let submitted = match evaluate_if_header(ctx, req_headers, resolved, now).await {
        Ok(s) => s,
        Err(resp) => return resp.into_response(),
    };
    if let Some(target) = &resolved.node {
        return acquire_on_existing(ctx, resolved, target, info, depth, timeout_secs, now).await;
    }
    acquire_on_unmapped(ctx, resolved, info, depth, timeout_secs, &submitted, now).await
}

async fn acquire_on_existing(
    ctx: &DavContext,
    resolved: &ResolvedDavNode,
    target: &DavNode,
    info: &LockInfo,
    depth: Depth,
    timeout_secs: i32,
    now: i64,
) -> Response {
    let target_href = match href_for_node(ctx, &ctx.segments, target.kind) {
        Ok(h) => h,
        Err(resp) => return resp.into_response(),
    };
    let href_map = ancestor_href_map(ctx, &resolved.ancestor_ids, Some((target, &target_href)));
    let owner_xml = info.owner().map(Property::as_xml);
    // A lock writes nothing of the node it is taken on, which must still be where the
    // request found it, in the tree it was let lock.
    let targets = [DavGuardTarget {
        root_id: resolved.ancestor_ids.first().unwrap_or(&target.id),
        node_id: Some(&target.id),
        parent_id: resolved.ancestor_ids.last().map(String::as_str),
        name: &target.name,
        membership: false,
        reach: DavGuardReach::Presence,
        seen_etag: None,
    }];
    let guard = DavWriteGuard {
        user_id: &ctx.verified.user_id,
        tokens: &[],
        targets: &targets,
        now,
    };
    let grant = match ctx
        .org_app()
        .create_dav_lock(DavCreateLock {
            at: DavLockAt::Node(&target.id),
            owner_user_id: &ctx.verified.user_id,
            scope: info.scope(),
            depth,
            owner_xml,
            timeout_secs,
            now,
            guard,
        })
        .await
    {
        Ok(g) => g,
        Err(err) => return ctx.write_failed(err),
    };
    lock_grant_response(StatusCode::OK, grant, &target_href, &href_map, now)
}

/// Locks an unmapped URL (RFC 4918 §7.3): the store checks the locks of its parent with
/// the request's tokens, makes the empty resource and records the lock in one
/// transaction, or does nothing. A resource made there since the request looked is
/// locked as it is, never emptied.
async fn acquire_on_unmapped(
    ctx: &DavContext,
    resolved: &ResolvedDavNode,
    info: &LockInfo,
    depth: Depth,
    timeout_secs: i32,
    submitted: &BTreeSet<String>,
    now: i64,
) -> Response {
    let (Some(parent), Some(name), Some(root_id)) = (
        &resolved.parent,
        ctx.segments.last(),
        resolved.ancestor_ids.first(),
    ) else {
        return StatusCode::CONFLICT.into_response();
    };
    let target_href = match href_for_node(ctx, &ctx.segments, DavNodeKind::Resource) {
        Ok(h) => h,
        Err(resp) => return resp.into_response(),
    };
    let href_map = ancestor_href_map(ctx, &resolved.ancestor_ids, None);
    let tokens: Vec<String> = submitted.iter().cloned().collect();
    let targets = [DavGuardTarget {
        root_id,
        node_id: None,
        parent_id: Some(&parent.id),
        name,
        membership: true,
        reach: DavGuardReach::Place,
        seen_etag: None,
    }];
    let guard = DavWriteGuard {
        user_id: &ctx.verified.user_id,
        tokens: &tokens,
        targets: &targets,
        now,
    };
    let grant = match ctx
        .org_app()
        .create_dav_lock(DavCreateLock {
            at: DavLockAt::Unmapped {
                parent_id: &parent.id,
                name,
            },
            owner_user_id: &ctx.verified.user_id,
            scope: info.scope(),
            depth,
            owner_xml: info.owner().map(Property::as_xml),
            timeout_secs,
            now,
            guard,
        })
        .await
    {
        Ok(g) => g,
        Err(DavWriteError::Refused(DavRefusal::Locked { node_id })) => {
            let href = href_map.get(&node_id).cloned().unwrap_or(target_href);
            return dav_precondition_response(
                StatusCode::LOCKED,
                &Precondition::LockTokenSubmitted(href),
            );
        }
        Err(err) => return ctx.write_failed(err),
    };
    let (status, full_map) = match &grant {
        DavLockGrant::Acquired { node, made, .. } => (
            if *made {
                StatusCode::CREATED
            } else {
                StatusCode::OK
            },
            ancestor_href_map(ctx, &resolved.ancestor_ids, Some((node, &target_href))),
        ),
        _ => (StatusCode::OK, href_map),
    };
    lock_grant_response(status, grant, &target_href, &full_map, now)
}

async fn handle_lock_refresh(
    ctx: &DavContext,
    req_headers: &HeaderMap,
    resolved: &ResolvedDavNode,
    timeout_secs: i32,
) -> Response {
    let Some(target) = &resolved.node else {
        return StatusCode::NOT_FOUND.into_response();
    };
    if req_headers.get("if").is_none() {
        return header_error_response(&HeaderError::Malformed(Header::If));
    }
    let now = now_millis();
    let submitted = match evaluate_if_header(ctx, req_headers, resolved, now).await {
        Ok(s) => s,
        Err(resp) => return resp.into_response(),
    };
    let anc_ids: Vec<&str> = resolved.ancestor_ids.iter().map(String::as_str).collect();
    let covering = match ctx
        .org_app()
        .list_covering_dav_locks(&anc_ids, &target.id, now)
        .await
    {
        Ok(l) => l,
        Err(err) => return err.into_response(),
    };
    let Some(matching) = covering.iter().find(|l| submitted.contains(&l.token)) else {
        return StatusCode::PRECONDITION_FAILED.into_response();
    };
    if !may_end(ctx, matching) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let refreshed = match ctx
        .org_app()
        .refresh_dav_lock(&matching.token, &anc_ids, &target.id, timeout_secs, now)
        .await
    {
        Ok(Some(r)) => r,
        Ok(None) => return StatusCode::PRECONDITION_FAILED.into_response(),
        Err(err) => return err.into_response(),
    };
    let updated_active: Vec<DavLockRecord> = covering
        .into_iter()
        .map(|l| {
            if l.token == refreshed.token {
                refreshed.clone()
            } else {
                l
            }
        })
        .collect();
    let target_href = match href_for_node(ctx, &ctx.segments, target.kind) {
        Ok(h) => h,
        Err(resp) => return resp.into_response(),
    };
    let href_map = ancestor_href_map(ctx, &resolved.ancestor_ids, Some((target, &target_href)));
    encode_lock_discovery_response(
        StatusCode::OK,
        None,
        &updated_active,
        &target_href,
        &href_map,
        now,
    )
}

fn lock_grant_response(
    status: StatusCode,
    grant: DavLockGrant,
    target_href: &Href,
    href_map: &BTreeMap<String, Href>,
    now: i64,
) -> Response {
    match grant {
        DavLockGrant::Acquired {
            created,
            active_on_target,
            ..
        } => {
            let token_hdr = LockToken::from_id(&created.token).map(|t| format!("<{t}>"));
            encode_lock_discovery_response(
                status,
                token_hdr.as_deref(),
                &active_on_target,
                target_href,
                href_map,
                now,
            )
        }
        DavLockGrant::Conflict {
            conflicting_node_id,
        } => {
            let href = href_map.get(&conflicting_node_id).cloned();
            dav_precondition_response(StatusCode::LOCKED, &Precondition::NoConflictingLock(href))
        }
        DavLockGrant::TooManySharedLocks => dav_precondition_response(
            StatusCode::INSUFFICIENT_STORAGE,
            &Precondition::SufficientDiskSpace,
        ),
    }
}

fn encode_lock_discovery_response(
    status: StatusCode,
    lock_token_header: Option<&str>,
    records: &[DavLockRecord],
    fallback_href: &Href,
    href_map: &BTreeMap<String, Href>,
    now: i64,
) -> Response {
    let parts: Vec<ParsedLockParts<'_>> = records
        .iter()
        .filter_map(|rec| parse_lock_parts(rec, now))
        .collect();
    let active: Vec<ActiveLock<'_>> = parts
        .iter()
        .map(|part| ActiveLock {
            scope: part.scope,
            depth: part.depth,
            owner: part.owner.as_ref(),
            timeout: part.timeout,
            token: &part.token,
            root: href_map.get(part.node_id).unwrap_or(fallback_href),
        })
        .collect();
    let Ok(body) = lock_response(&active) else {
        return dav_precondition_response(
            StatusCode::INSUFFICIENT_STORAGE,
            &Precondition::SufficientDiskSpace,
        );
    };
    let mut resp = xml_response(status, body);
    if let Some(tok) = lock_token_header
        && let Ok(val) = HeaderValue::from_str(tok)
    {
        resp.headers_mut().insert(HDR_LOCK_TOKEN, val);
    }
    resp.headers_mut().insert(
        CONTENT_TYPE,
        HeaderValue::from_static("application/xml; charset=utf-8"),
    );
    resp
}

fn grant_timeout_secs(headers: &HeaderMap) -> Result<i32, DavReject> {
    let raw = headers.get("timeout").map(HeaderValue::as_bytes);
    let parsed = Timeout::from_header(raw).map_err(|err| reject(header_error_response(&err)))?;
    let secs = match parsed {
        Timeout::Infinite => DEFAULT_LOCK_TIMEOUT_SECS,
        Timeout::Seconds(n) => u64::from(n).clamp(1, MAX_LOCK_TIMEOUT_SECS),
    };
    Ok(i32::try_from(secs).unwrap_or(1_800))
}
