//! `OPTIONS` and streaming chunked `PROPFIND` (RFC 4918 + RFC 4331 quota, constant
//! memory across 100k+ members).

use std::collections::BTreeMap;

use axum::body::Body;
use axum::http::header::{ALLOW, CONTENT_TYPE};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use bytes::Bytes;
use fvoci_model::dav::{DavLockRecord, DavNode, DavNodeKind, DavProp, DavTokenAccess};
use fvoci_webdav::{
    ActiveLock, Depth, EntityTag, Href, HttpTime, LiveName, LiveProperty, MULTISTATUS_CLOSE,
    MULTISTATUS_OPEN, Method, MethodAccess, Prop, PropResult, Property, Propfind, ResourceKind,
    Status, encode_properties_response,
};

use super::if_guard::{ParsedLockParts, parse_lock_parts};
use super::{
    DAV_CLASSES, DavContext, DavReject, allowed_methods, ancestor_href_map, body_error_response,
    dav_error_response, dav_status_to_http, header_error_response, href_for_node, read_bounded_xml,
    reject, xml_response,
};
use crate::api::uploads::headers::{
    HDR_TUS_CHECKSUM_ALGO, HDR_TUS_EXTENSION, HDR_TUS_MAX_SIZE, HDR_TUS_RESUMABLE, HDR_TUS_VERSION,
};
use crate::app::dav::DavQuota;
use crate::app::{App, TUS_CHECKSUM_ALGORITHM, TUS_EXTENSIONS, TUS_RESUMABLE};
use crate::auth::now_millis;

/// Batch size for keyset-paginated `PROPFIND Depth: 1` streaming.
const PROPFIND_PAGE_SIZE: i64 = 256;

/// Channel capacity for streaming `<D:response>` chunks (keeps peak RAM O(1)).
const PROPFIND_STREAM_BUFFER: usize = 32;

/// Answers `OPTIONS` on `/dav`, any valid root, or any existing/unmapped path beneath a
/// valid root (Zotero `10.0.10` sends `OPTIONS` before `MKCOL`; `rclone` inspects `Tus-*`
/// headers on `OPTIONS` for oCIS resumable upload discovery).
pub(super) async fn handle_options(org_app: &App, access: DavTokenAccess) -> Response {
    let mut headers = HeaderMap::new();
    headers.insert("dav", HeaderValue::from_static(DAV_CLASSES));
    headers.insert("ms-author-via", HeaderValue::from_static("DAV"));
    let allow = if access.allows_write() {
        headers.insert(HDR_TUS_RESUMABLE, HeaderValue::from_static(TUS_RESUMABLE));
        headers.insert(HDR_TUS_VERSION, HeaderValue::from_static(TUS_RESUMABLE));
        headers.insert(HDR_TUS_EXTENSION, HeaderValue::from_static(TUS_EXTENSIONS));
        headers.insert(
            HDR_TUS_CHECKSUM_ALGO,
            HeaderValue::from_static(TUS_CHECKSUM_ALGORITHM),
        );
        if let Ok(limits) = org_app.file_limits().await {
            headers.insert(HDR_TUS_MAX_SIZE, HeaderValue::from(limits.largest_file));
        }
        // TUS creates with `POST` and appends with `PATCH`.
        format!("{}, POST, PATCH", allowed_methods())
    } else {
        Method::ALL
            .into_iter()
            .filter(|m| m.access() == MethodAccess::Read)
            .map(Method::as_str)
            .collect::<Vec<_>>()
            .join(", ")
    };
    if let Ok(val) = HeaderValue::from_str(&allow) {
        headers.insert(ALLOW, val);
    }
    (StatusCode::OK, headers, Body::empty()).into_response()
}

/// Handles `PROPFIND` by streaming `<D:response>` chunks in keyset-paginated batches of
/// 256 nodes so even a 100k-member collection runs in constant memory.
pub(super) async fn handle_propfind(ctx: &DavContext, headers: &HeaderMap, body: Body) -> Response {
    let raw = match read_bounded_xml(body).await {
        Ok(bytes) => bytes,
        Err(resp) => return resp.into_response(),
    };
    let asked = match Propfind::parse(&raw) {
        Ok(propfind) => propfind,
        Err(err) => return body_error_response(&err),
    };
    let resolved = match ctx.resolve_target().await {
        Ok(r) => r,
        Err(resp) => return resp.into_response(),
    };
    let Some(target) = resolved.node else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let depth_hdr = headers.get("depth").map(HeaderValue::as_bytes);
    let depth = match Depth::for_method(Method::Propfind, node_resource_kind(&target), depth_hdr) {
        Ok(d) => d,
        Err(err) => return header_error_response(&err),
    };
    let quota = match ctx.org_app().dav_quota().await {
        Ok(q) => q,
        Err(err) => return err.into_response(),
    };
    let now = now_millis();
    let ancestor_refs: Vec<&str> = resolved.ancestor_ids.iter().map(String::as_str).collect();
    let target_href = match href_for_node(ctx, &ctx.segments, target.kind) {
        Ok(h) => h,
        Err(resp) => return resp.into_response(),
    };
    let href_map = ancestor_href_map(ctx, &resolved.ancestor_ids, Some((&target, &target_href)));
    let first_chunk = match encode_target_chunk(
        ctx,
        &target,
        &target_href,
        &href_map,
        &ancestor_refs,
        &asked,
        quota,
        now,
    )
    .await
    {
        Ok(bytes) => bytes,
        Err(resp) => return resp.into_response(),
    };
    if depth == Depth::Zero || target.kind != DavNodeKind::Collection {
        let mut full = Vec::with_capacity(
            MULTISTATUS_OPEN.len() + first_chunk.len() + MULTISTATUS_CLOSE.len(),
        );
        full.extend_from_slice(MULTISTATUS_OPEN);
        full.extend_from_slice(&first_chunk);
        full.extend_from_slice(MULTISTATUS_CLOSE);
        return xml_response(StatusCode::MULTI_STATUS, full);
    }
    let mut child_ancestors = resolved.ancestor_ids;
    child_ancestors.push(target.id.clone());
    spawn_propfind_stream(
        ctx,
        PropfindStreamState {
            parent_id: target.id,
            ancestor_ids: child_ancestors,
            href_map,
            asked,
            quota,
            now,
        },
        first_chunk,
    )
}

struct PropfindStreamState {
    parent_id: String,
    ancestor_ids: Vec<String>,
    href_map: BTreeMap<String, Href>,
    asked: Propfind,
    quota: DavQuota,
    now: i64,
}

#[expect(clippy::too_many_arguments, reason = "internal target response helper")]
async fn encode_target_chunk(
    ctx: &DavContext,
    target: &DavNode,
    target_href: &Href,
    href_map: &BTreeMap<String, Href>,
    ancestor_ids: &[&str],
    asked: &Propfind,
    quota: DavQuota,
    now: i64,
) -> Result<Vec<u8>, DavReject> {
    let target_props = ctx
        .org_app()
        .list_dav_props_for_nodes(&[&target.id])
        .await
        .map_err(|err| reject(err.into_response()))?
        .remove(&target.id)
        .unwrap_or_default();
    let target_locks = ctx
        .org_app()
        .list_dav_locks_for_nodes(ancestor_ids, &[&target.id], now)
        .await
        .map_err(|err| reject(err.into_response()))?
        .remove(&target.id)
        .unwrap_or_default();
    encode_node_response(&NodeResponseInput {
        href: target_href,
        href_map,
        node: target,
        stored_props: &target_props,
        stored_locks: &target_locks,
        asked,
        quota,
        now,
    })
}

fn spawn_propfind_stream(
    ctx: &DavContext,
    state: PropfindStreamState,
    first_chunk: Vec<u8>,
) -> Response {
    let (tx, rx) =
        tokio::sync::mpsc::channel::<Result<Bytes, std::io::Error>>(PROPFIND_STREAM_BUFFER);
    let stream_ctx = ctx.clone();
    tokio::spawn(async move {
        let _ = tx.send(Ok(Bytes::from_static(MULTISTATUS_OPEN))).await;
        if tx.send(Ok(Bytes::from(first_chunk))).await.is_err() {
            return;
        }
        stream_children(&stream_ctx, &state, &tx).await;
        let _ = tx.send(Ok(Bytes::from_static(MULTISTATUS_CLOSE))).await;
    });
    let stream = futures_util::stream::unfold(rx, |mut rx| async move {
        rx.recv().await.map(|item| (item, rx))
    });
    let mut resp_headers = HeaderMap::new();
    resp_headers.insert(
        CONTENT_TYPE,
        HeaderValue::from_static("application/xml; charset=utf-8"),
    );
    (
        StatusCode::MULTI_STATUS,
        resp_headers,
        Body::from_stream(stream),
    )
        .into_response()
}

async fn stream_children(
    ctx: &DavContext,
    state: &PropfindStreamState,
    tx: &tokio::sync::mpsc::Sender<Result<Bytes, std::io::Error>>,
) {
    let ancestor_refs: Vec<&str> = state.ancestor_ids.iter().map(String::as_str).collect();
    let mut cursor: Option<String> = None;
    loop {
        let page = match ctx
            .org_app()
            .list_dav_children_page(&state.parent_id, cursor.as_deref(), PROPFIND_PAGE_SIZE)
            .await
        {
            Ok(rows) => rows,
            Err(error) => {
                tracing::warn!(%error, parent_id = %state.parent_id, "PROPFIND child page query failed");
                let _ = tx
                    .send(Err(std::io::Error::other("database error during PROPFIND")))
                    .await;
                return;
            }
        };
        if page.is_empty() {
            break;
        }
        let ids: Vec<&str> = page.iter().map(|n| n.id.as_str()).collect();
        let (Ok(props_map), Ok(locks_map)) = (
            ctx.org_app().list_dav_props_for_nodes(&ids).await,
            ctx.org_app()
                .list_dav_locks_for_nodes(&ancestor_refs, &ids, state.now)
                .await,
        ) else {
            let _ = tx
                .send(Err(std::io::Error::other("database error during PROPFIND")))
                .await;
            return;
        };
        if !emit_child_page(ctx, state, &page, &props_map, &locks_map, tx).await {
            return;
        }
        if i64::try_from(page.len()).unwrap_or(i64::MAX) < PROPFIND_PAGE_SIZE {
            break;
        }
        cursor = page.last().map(|n| n.name.clone());
    }
}

async fn emit_child_page(
    ctx: &DavContext,
    state: &PropfindStreamState,
    page: &[DavNode],
    props_map: &BTreeMap<String, Vec<DavProp>>,
    locks_map: &BTreeMap<String, Vec<DavLockRecord>>,
    tx: &tokio::sync::mpsc::Sender<Result<Bytes, std::io::Error>>,
) -> bool {
    let mut child_segments = Vec::with_capacity(ctx.segments.len() + 1);
    child_segments.extend(ctx.segments.iter().cloned());
    for child in page {
        child_segments.push(child.name.clone());
        let Ok(href) = href_for_node(ctx, &child_segments, child.kind) else {
            child_segments.pop();
            continue;
        };
        child_segments.pop();
        let c_props = props_map.get(&child.id).map_or(&[][..], Vec::as_slice);
        let c_locks = locks_map.get(&child.id).map_or(&[][..], Vec::as_slice);
        if let Ok(chunk) = encode_node_response(&NodeResponseInput {
            href: &href,
            href_map: &state.href_map,
            node: child,
            stored_props: c_props,
            stored_locks: c_locks,
            asked: &state.asked,
            quota: state.quota,
            now: state.now,
        }) {
            if tx.send(Ok(Bytes::from(chunk))).await.is_err() {
                return false;
            }
        } else {
            let _ = tx
                .send(Err(std::io::Error::other("PROPFIND response too large")))
                .await;
            return false;
        }
    }
    true
}

struct NodeResponseInput<'a> {
    href: &'a Href,
    href_map: &'a BTreeMap<String, Href>,
    node: &'a DavNode,
    stored_props: &'a [DavProp],
    stored_locks: &'a [DavLockRecord],
    asked: &'a Propfind,
    quota: DavQuota,
    now: i64,
}

fn encode_node_response(input: &NodeResponseInput<'_>) -> Result<Vec<u8>, DavReject> {
    let parsed_dead: Vec<Property> = input
        .stored_props
        .iter()
        .filter_map(|p| Property::from_xml(&p.value_xml).ok())
        .collect();
    let dead_map: BTreeMap<(&str, &str), &Property> = parsed_dead
        .iter()
        .map(|p| ((p.name().namespace(), p.name().local_name()), p))
        .collect();

    let lock_parts: Vec<ParsedLockParts<'_>> = input
        .stored_locks
        .iter()
        .filter_map(|rec| parse_lock_parts(rec, input.now))
        .collect();
    let active_locks: Vec<ActiveLock<'_>> = lock_parts
        .iter()
        .map(|part| ActiveLock {
            scope: part.scope,
            depth: part.depth,
            owner: part.owner.as_ref(),
            timeout: part.timeout,
            token: &part.token,
            root: input.href_map.get(part.node_id).unwrap_or(input.href),
        })
        .collect();

    let etag = EntityTag::strong(&input.node.etag).ok();
    let created = millis_to_http_time(input.node.created_at);
    let modified = millis_to_http_time(input.node.updated_at);
    let display = input
        .node
        .display_name
        .as_deref()
        .unwrap_or(input.node.name.as_str());
    let ctx = LiveValues {
        node: input.node,
        etag: etag.as_ref(),
        created,
        modified,
        display,
        locks: &active_locks,
        quota: input.quota,
    };

    let results = build_prop_results(input.asked, &ctx, &parsed_dead, &dead_map);
    encode_properties_response(input.href, &results).map_err(|err| {
        reject(dav_error_response(
            dav_status_to_http(err.status()),
            &err.to_string(),
        ))
    })
}

struct LiveValues<'a> {
    node: &'a DavNode,
    etag: Option<&'a EntityTag>,
    created: HttpTime,
    modified: HttpTime,
    display: &'a str,
    locks: &'a [ActiveLock<'a>],
    quota: DavQuota,
}

impl<'a> LiveValues<'a> {
    fn get(&self, name: LiveName) -> Option<LiveProperty<'a>> {
        match name {
            LiveName::CreationDate => Some(LiveProperty::CreationDate(self.created)),
            LiveName::DisplayName => Some(LiveProperty::DisplayName(self.display)),
            LiveName::GetContentLength => (self.node.kind == DavNodeKind::Resource).then(|| {
                LiveProperty::GetContentLength(u64::try_from(self.node.size.max(0)).unwrap_or(0))
            }),
            LiveName::GetContentType => (self.node.kind == DavNodeKind::Resource)
                .then_some(LiveProperty::GetContentType(&self.node.content_type)),
            LiveName::GetEtag => self.etag.map(LiveProperty::GetEtag),
            LiveName::GetLastModified => Some(LiveProperty::GetLastModified(self.modified)),
            LiveName::LockDiscovery => Some(LiveProperty::LockDiscovery(self.locks)),
            LiveName::ResourceType => {
                Some(LiveProperty::ResourceType(node_resource_kind(self.node)))
            }
            LiveName::SupportedLock => Some(LiveProperty::SupportedLock),
            LiveName::QuotaUsedBytes => Some(LiveProperty::QuotaUsedBytes(self.quota.used_bytes)),
            LiveName::QuotaAvailableBytes => self
                .quota
                .available_bytes
                .map(LiveProperty::QuotaAvailableBytes),
        }
    }
}

fn ok_prop(prop: Prop<'_>) -> PropResult<'_> {
    PropResult {
        prop,
        status: Status::Ok,
        error: None,
    }
}

fn missing_prop(name: &fvoci_webdav::PropertyName) -> PropResult<'_> {
    PropResult {
        prop: Prop::Name(name),
        status: Status::NotFound,
        error: None,
    }
}

fn build_prop_results<'a>(
    asked: &'a Propfind,
    live: &LiveValues<'a>,
    parsed_dead: &'a [Property],
    dead_map: &BTreeMap<(&str, &str), &'a Property>,
) -> Vec<PropResult<'a>> {
    let mut results = Vec::new();
    match asked {
        Propfind::PropName => {
            results.extend(
                LiveName::ALL
                    .into_iter()
                    .filter(|&ln| live.get(ln).is_some())
                    .map(|ln| ok_prop(Prop::Name(ln.name()))),
            );
            results.extend(parsed_dead.iter().map(|p| ok_prop(Prop::Name(p.name()))));
        }
        Propfind::AllProp { include } => {
            results.extend(
                LiveName::ALL
                    .into_iter()
                    .filter(|ln| ln.is_in_allprop())
                    .filter_map(|ln| live.get(ln))
                    .map(|val| ok_prop(Prop::Live(val))),
            );
            results.extend(parsed_dead.iter().map(|p| ok_prop(Prop::Dead(p))));
            results.extend(
                include
                    .iter()
                    .filter_map(|extra| extra.live().filter(|ln| !ln.is_in_allprop()))
                    .filter_map(|ln| live.get(ln))
                    .map(|val| ok_prop(Prop::Live(val))),
            );
        }
        Propfind::Prop(names) => {
            for name in names {
                let res = if let Some(ln) = name.live() {
                    live.get(ln)
                        .map_or_else(|| missing_prop(name), |val| ok_prop(Prop::Live(val)))
                } else if let Some(dead) = dead_map.get(&(name.namespace(), name.local_name())) {
                    ok_prop(Prop::Dead(dead))
                } else {
                    missing_prop(name)
                };
                results.push(res);
            }
        }
    }
    results
}

pub(super) fn node_resource_kind(node: &DavNode) -> ResourceKind {
    match node.kind {
        DavNodeKind::Collection => ResourceKind::Collection,
        DavNodeKind::Resource => ResourceKind::Resource,
    }
}

pub(super) fn millis_to_http_time(millis: i64) -> HttpTime {
    let ts = jiff::Timestamp::from_millisecond(millis).unwrap_or(jiff::Timestamp::UNIX_EPOCH);
    HttpTime::try_from(ts)
        .unwrap_or_else(|_| HttpTime::try_from(jiff::Timestamp::UNIX_EPOCH).expect("unix epoch"))
}
