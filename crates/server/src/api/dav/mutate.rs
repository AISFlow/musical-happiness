//! WebDAV `MKCOL` (plain + RFC 5689 extended), `DELETE`, `COPY`, and `MOVE` handlers.

use axum::body::Body;
use axum::http::header::CONTENT_TYPE;
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use fvoci_model::dav::DavNodeKind;
use fvoci_webdav::{
    Depth, LiveName, Method, Mkcol, MkcolType, Overwrite, Precondition, Prop, PropResult, Status,
    mkcol_response,
};

use super::if_guard::{LockTarget, check_if_and_locks, evaluate_if_only};
use super::origin::{DavRoute, DestinationError, parse_destination};
use super::propfind::node_resource_kind;
use super::proppatch::validate_prop_change;
use super::{
    DavContext, DavReject, ancestor_href_map, ancestor_href_map_for_prefix, body_error_response,
    dav_error_response, dav_precondition_response, dav_status_to_http, header_error_response,
    href_for_node, href_for_prefix, read_bounded_xml, reject, xml_response,
};
use crate::app::dav::{
    DavDeadPropOp, DavTransferOutcome, DavTransferParams, DisplayNameChange, ResolvedDavNode,
};

/// Whether a transfer copies (`Copy`) or moves (`Move`) the source subtree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TransferKind {
    Copy,
    Move,
}

/// Handles plain and RFC 5689 extended `MKCOL`.
pub(super) async fn handle_mkcol(
    ctx: &DavContext,
    req_headers: &HeaderMap,
    body: Body,
) -> Response {
    if !ctx.root_access.can_write {
        return StatusCode::FORBIDDEN.into_response();
    }
    let Some(name) = ctx.segments.last() else {
        return StatusCode::METHOD_NOT_ALLOWED.into_response();
    };
    let raw = match read_bounded_xml(body).await {
        Ok(b) => b,
        Err(resp) => return resp.into_response(),
    };
    let resolved = match ctx.resolve_target().await {
        Ok(r) => r,
        Err(resp) => return resp.into_response(),
    };
    if resolved.node.is_some() {
        return StatusCode::METHOD_NOT_ALLOWED.into_response();
    }
    let Some(parent) = &resolved.parent else {
        return StatusCode::CONFLICT.into_response();
    };
    let target_href = match href_for_node(ctx, &ctx.segments, DavNodeKind::Collection) {
        Ok(h) => h,
        Err(resp) => return resp.into_response(),
    };
    let lock_target = LockTarget {
        ancestor_ids: &resolved.ancestor_ids,
        node: None,
        check_subtree: false,
        check_parent_membership: true,
        href_map: ancestor_href_map(ctx, &resolved.ancestor_ids, None),
        fallback_href: target_href,
    };
    if let Err(resp) = check_if_and_locks(ctx, req_headers, &resolved, &[lock_target]).await {
        return resp.into_response();
    }
    if raw.is_empty() {
        return match ctx
            .org_app()
            .create_dav_collection(&parent.id, name, &ctx.verified.user_id, None, &[])
            .await
        {
            Ok(_) => StatusCode::CREATED.into_response(),
            Err(err) => err.into_response(),
        };
    }
    handle_extended_mkcol(ctx, &parent.id, name, req_headers, &raw).await
}

async fn handle_extended_mkcol(
    ctx: &DavContext,
    parent_id: &str,
    name: &str,
    req_headers: &HeaderMap,
    raw: &[u8],
) -> Response {
    if !is_xml_content_type(req_headers) {
        return StatusCode::UNSUPPORTED_MEDIA_TYPE.into_response();
    }
    let parsed = match Mkcol::parse(raw) {
        Ok(m) => m,
        Err(err) => return body_error_response(&err),
    };
    if parsed.resource_type() == MkcolType::Unsupported {
        return mkcol_unsupported_response(&parsed);
    }

    let rt_name = LiveName::ResourceType.name();
    let mut ops = Vec::new();
    let mut live_display = DisplayNameChange::Keep;
    let mut live_ct: Option<String> = None;
    for (idx, change) in parsed.changes().iter().enumerate() {
        if change.name() == rt_name {
            continue;
        }
        if let Err((status, pre)) =
            validate_prop_change(change, &mut ops, &mut live_display, &mut live_ct)
        {
            let results: Vec<PropResult<'_>> = parsed
                .changes()
                .iter()
                .enumerate()
                .map(|(i, c)| PropResult {
                    prop: Prop::Name(c.name()),
                    status: if i == idx {
                        status
                    } else {
                        Status::FailedDependency
                    },
                    error: if i == idx { pre.clone() } else { None },
                })
                .collect();
            return xml_response(dav_status_to_http(status), mkcol_response(&results));
        }
    }
    let initial_props: Vec<(&str, &str, &str)> = ops
        .iter()
        .filter_map(|op| match op {
            DavDeadPropOp::Set {
                namespace,
                local_name,
                value_xml,
            } => Some((*namespace, *local_name, *value_xml)),
            DavDeadPropOp::Remove { .. } => None,
        })
        .collect();
    let display_name = live_display.as_initial();
    match ctx
        .org_app()
        .create_dav_collection(
            parent_id,
            name,
            &ctx.verified.user_id,
            display_name,
            &initial_props,
        )
        .await
    {
        Ok(_) => {
            let results: Vec<PropResult<'_>> = parsed
                .changes()
                .iter()
                .map(|c| PropResult {
                    prop: Prop::Name(c.name()),
                    status: Status::Ok,
                    error: None,
                })
                .collect();
            xml_response(StatusCode::CREATED, mkcol_response(&results))
        }
        Err(err) => err.into_response(),
    }
}

fn mkcol_unsupported_response(parsed: &Mkcol) -> Response {
    let rt_name = LiveName::ResourceType.name();
    let mut results = vec![PropResult {
        prop: Prop::Name(rt_name),
        status: Status::Forbidden,
        error: Some(Precondition::ValidResourceType),
    }];
    for change in parsed.changes() {
        if change.name() != rt_name {
            results.push(PropResult {
                prop: Prop::Name(change.name()),
                status: Status::FailedDependency,
                error: None,
            });
        }
    }
    xml_response(StatusCode::FORBIDDEN, mkcol_response(&results))
}

/// Handles `DELETE` with post-commit blob cleanup when `ref_count` hits `0`.
pub(super) async fn handle_delete(ctx: &DavContext, req_headers: &HeaderMap) -> Response {
    if !ctx.root_access.can_write || ctx.segments.is_empty() {
        return StatusCode::FORBIDDEN.into_response();
    }
    let resolved = match ctx.resolve_target().await {
        Ok(r) => r,
        Err(resp) => return resp.into_response(),
    };
    let Some(target) = &resolved.node else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let depth_hdr = req_headers.get("depth").map(HeaderValue::as_bytes);
    if let Err(err) = Depth::for_method(Method::Delete, node_resource_kind(target), depth_hdr) {
        return header_error_response(&err);
    }
    let target_href = match href_for_node(ctx, &ctx.segments, target.kind) {
        Ok(h) => h,
        Err(resp) => return resp.into_response(),
    };
    let lock_target = LockTarget {
        ancestor_ids: &resolved.ancestor_ids,
        node: Some(target),
        check_subtree: true,
        check_parent_membership: true,
        href_map: ancestor_href_map(ctx, &resolved.ancestor_ids, Some((target, &target_href))),
        fallback_href: target_href,
    };
    if let Err(resp) = check_if_and_locks(ctx, req_headers, &resolved, &[lock_target]).await {
        return resp.into_response();
    }
    match ctx.org_app().delete_dav_node(&target.id).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(err) => err.into_response(),
    }
}

/// Handles O(1) metadata `COPY` and `MOVE`.
pub(super) async fn handle_copy_or_move(
    ctx: &DavContext,
    kind: TransferKind,
    req_headers: &HeaderMap,
) -> Response {
    if !ctx.root_access.can_write || (kind == TransferKind::Move && ctx.segments.is_empty()) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let resolved_src = match ctx.resolve_target().await {
        Ok(r) => r,
        Err(resp) => return resp.into_response(),
    };
    let Some(source) = &resolved_src.node else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let method = match kind {
        TransferKind::Move => Method::Move,
        TransferKind::Copy => Method::Copy,
    };
    let depth_hdr = req_headers.get("depth").map(HeaderValue::as_bytes);
    let depth = match Depth::for_method(method, node_resource_kind(source), depth_hdr) {
        Ok(d) => d,
        Err(err) => return header_error_response(&err),
    };
    let overwrite_hdr = req_headers.get("overwrite").map(HeaderValue::as_bytes);
    let overwrite = match Overwrite::from_header(overwrite_hdr) {
        Ok(o) => o,
        Err(err) => return header_error_response(&err),
    };
    let dest = match resolve_destination(ctx, req_headers).await {
        Ok(d) => d,
        Err(resp) => return resp.into_response(),
    };
    if overwrite == Overwrite::Forbidden && dest.resolved.node.is_some() {
        if let Err(resp) = evaluate_if_only(ctx, req_headers, &resolved_src).await {
            return resp.into_response();
        }
        return StatusCode::PRECONDITION_FAILED.into_response();
    }
    if let Err(resp) = check_transfer_locks(ctx, kind, req_headers, &resolved_src, &dest).await {
        return resp.into_response();
    }
    let outcome = run_transfer(
        ctx,
        kind,
        &source.id,
        &dest.parent_id,
        &dest.dest_name,
        depth,
        overwrite,
    )
    .await;
    map_transfer_outcome(outcome)
}

struct ResolvedDestination {
    parent_id: String,
    dest_name: String,
    namespace_prefix: Vec<String>,
    segments: Vec<String>,
    resolved: ResolvedDavNode,
}

async fn check_transfer_locks(
    ctx: &DavContext,
    kind: TransferKind,
    req_headers: &HeaderMap,
    resolved_src: &ResolvedDavNode,
    dest: &ResolvedDestination,
) -> Result<(), DavReject> {
    let mut lock_targets = Vec::new();
    if kind == TransferKind::Move
        && let Some(src_node) = &resolved_src.node
    {
        let src_href = href_for_node(ctx, &ctx.segments, src_node.kind)?;
        lock_targets.push(LockTarget {
            ancestor_ids: &resolved_src.ancestor_ids,
            node: Some(src_node),
            check_subtree: true,
            check_parent_membership: true,
            href_map: ancestor_href_map(
                ctx,
                &resolved_src.ancestor_ids,
                Some((src_node, &src_href)),
            ),
            fallback_href: src_href,
        });
    }
    let dest_kind = dest
        .resolved
        .node
        .as_ref()
        .map_or(DavNodeKind::Resource, |n| n.kind);
    let dest_href = href_for_prefix(
        &ctx.base_path,
        &dest.namespace_prefix,
        &dest.segments,
        dest_kind,
    )?;
    lock_targets.push(LockTarget {
        ancestor_ids: &dest.resolved.ancestor_ids,
        node: dest.resolved.node.as_ref(),
        check_subtree: dest.resolved.node.is_some(),
        check_parent_membership: dest.resolved.node.is_none()
            || dest
                .resolved
                .node
                .as_ref()
                .is_some_and(|n| n.kind == DavNodeKind::Collection),
        href_map: ancestor_href_map_for_prefix(
            &ctx.base_path,
            &dest.namespace_prefix,
            &dest.segments,
            &dest.resolved.ancestor_ids,
            dest.resolved.node.as_ref().map(|n| (n, &dest_href)),
        ),
        fallback_href: dest_href,
    });
    let _ = check_if_and_locks(ctx, req_headers, resolved_src, &lock_targets).await?;
    Ok(())
}

async fn resolve_destination(
    ctx: &DavContext,
    req_headers: &HeaderMap,
) -> Result<ResolvedDestination, DavReject> {
    let dest_route = match parse_destination(&ctx.root_app, req_headers, ctx.peer) {
        Ok(r) => r,
        Err(DestinationError::BadRequest(msg)) => {
            return Err(reject(dav_error_response(StatusCode::BAD_REQUEST, &msg)));
        }
        Err(DestinationError::ForeignHost) => {
            return Err(reject(StatusCode::BAD_GATEWAY.into_response()));
        }
        Err(DestinationError::OutsideDav) => {
            return Err(reject(StatusCode::FORBIDDEN.into_response()));
        }
    };
    let (access, namespace_prefix, segments) = match dest_route {
        DavRoute::Personal(segs) => (
            ctx.root_app
                .resolve_personal_dav_root(&ctx.verified)
                .await
                .map_err(|err| reject(err.into_response()))?,
            vec!["dav".to_owned(), "personal".to_owned()],
            segs,
        ),
        DavRoute::Workspace {
            workspace_id,
            segments,
        } => (
            ctx.root_app
                .resolve_workspace_dav_root(&ctx.verified, &workspace_id)
                .await
                .map_err(|err| reject(err.into_response()))?,
            vec!["dav".to_owned(), "w".to_owned(), workspace_id],
            segments,
        ),
        DavRoute::ServiceRoot | DavRoute::Tus(_) => {
            return Err(reject(StatusCode::FORBIDDEN.into_response()));
        }
    };
    if !access.can_write {
        return Err(reject(StatusCode::FORBIDDEN.into_response()));
    }
    let Some(dest_name) = segments.last().cloned() else {
        return Err(reject(StatusCode::FORBIDDEN.into_response()));
    };
    let dest_resolved = ctx
        .org_app()
        .resolve_dav_path(&access.root, &segments)
        .await
        .map_err(|err| reject(err.into_response()))?;
    let Some(dest_parent) = &dest_resolved.parent else {
        return Err(reject(StatusCode::CONFLICT.into_response()));
    };
    Ok(ResolvedDestination {
        parent_id: dest_parent.id.clone(),
        dest_name,
        namespace_prefix,
        segments,
        resolved: dest_resolved,
    })
}

async fn run_transfer(
    ctx: &DavContext,
    kind: TransferKind,
    source_id: &str,
    dest_parent_id: &str,
    dest_name: &str,
    depth: Depth,
    overwrite: Overwrite,
) -> Result<DavTransferOutcome, crate::error::AppError> {
    let params = DavTransferParams {
        source_id,
        dest_parent_id,
        dest_name,
        actor_id: &ctx.verified.user_id,
        depth,
        overwrite,
    };
    match kind {
        TransferKind::Move => ctx.org_app().move_dav_subtree(params).await,
        TransferKind::Copy => ctx.org_app().copy_dav_subtree(params).await,
    }
}

fn map_transfer_outcome(outcome: Result<DavTransferOutcome, crate::error::AppError>) -> Response {
    match outcome {
        Ok(DavTransferOutcome::Created) => StatusCode::CREATED.into_response(),
        Ok(DavTransferOutcome::Replaced) => StatusCode::NO_CONTENT.into_response(),
        Ok(DavTransferOutcome::PreconditionFailed) => {
            StatusCode::PRECONDITION_FAILED.into_response()
        }
        Ok(DavTransferOutcome::Forbidden(msg)) => dav_error_response(StatusCode::FORBIDDEN, msg),
        Err(err) if err.status() == 507 => dav_precondition_response(
            StatusCode::INSUFFICIENT_STORAGE,
            &Precondition::QuotaNotExceeded,
        ),
        Err(err) => err.into_response(),
    }
}

fn is_xml_content_type(headers: &HeaderMap) -> bool {
    let Some(raw) = headers.get(CONTENT_TYPE).and_then(|v| v.to_str().ok()) else {
        return false;
    };
    let media = raw.split(';').next().unwrap_or_default().trim();
    media.eq_ignore_ascii_case("application/xml") || media.eq_ignore_ascii_case("text/xml")
}
