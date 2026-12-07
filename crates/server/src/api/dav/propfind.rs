//! `OPTIONS` and streaming chunked `PROPFIND` (RFC 4918 + RFC 4331 quota, constant
//! memory across 100k+ members).

use std::collections::BTreeMap;
use std::time::Duration;

use axum::body::Body;
use axum::http::header::{ALLOW, CONTENT_TYPE};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use bytes::Bytes;
use fvoci_model::dav::{DavLockRecord, DavNode, DavNodeKind, DavProp};
use fvoci_webdav::{
    ActiveLock, Depth, EntityTag, Href, HttpTime, LiveName, LiveProperty, LockScope, LockToken,
    MULTISTATUS_CLOSE, MULTISTATUS_OPEN, Method, Prop, PropResult, Property, Propfind,
    ResourceKind, Status, encode_properties_response,
};

use super::{
    DavContext, DavReject, body_error_response, dav_error_response, dav_status_to_http,
    header_error_response, href_for_node, read_bounded_xml, reject, xml_response,
};
use crate::app::dav::DavQuota;
use crate::auth::now_millis;

/// Batch size for keyset-paginated `PROPFIND Depth: 1` streaming.
const PROPFIND_PAGE_SIZE: i64 = 256;

/// Channel capacity for streaming `<D:response>` chunks (keeps peak RAM O(1)).
const PROPFIND_STREAM_BUFFER: usize = 32;

/// Answers `OPTIONS` on `/dav`, any valid root, or any existing/unmapped path beneath a
/// valid root (Zotero `10.0.10` sends `OPTIONS` to its collection URL before `MKCOL`).
pub(super) fn handle_options() -> Response {
    let allow = Method::ALL
        .into_iter()
        .map(Method::as_str)
        .collect::<Vec<_>>()
        .join(", ");
    let mut headers = HeaderMap::new();
    headers.insert("dav", HeaderValue::from_static("1, 2, 3, extended-mkcol"));
    headers.insert("ms-author-via", HeaderValue::from_static("DAV"));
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
    let first_chunk =
        match encode_target_chunk(ctx, &target, &ancestor_refs, &asked, quota, now).await {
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
        target.id,
        child_ancestors,
        first_chunk,
        asked,
        quota,
        now,
    )
}

async fn encode_target_chunk(
    ctx: &DavContext,
    target: &DavNode,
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
    let target_href = href_for_node(ctx, &ctx.segments, target.kind)?;
    encode_node_response(&NodeResponseInput {
        href: &target_href,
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
    parent_id: String,
    ancestor_ids: Vec<String>,
    first_chunk: Vec<u8>,
    asked: Propfind,
    quota: DavQuota,
    now: i64,
) -> Response {
    let (tx, rx) =
        tokio::sync::mpsc::channel::<Result<Bytes, std::io::Error>>(PROPFIND_STREAM_BUFFER);
    let stream_ctx = ctx.clone();
    tokio::spawn(async move {
        let _ = tx.send(Ok(Bytes::from_static(MULTISTATUS_OPEN))).await;
        if tx.send(Ok(Bytes::from(first_chunk))).await.is_err() {
            return;
        }
        stream_children(
            &stream_ctx,
            &parent_id,
            &ancestor_ids,
            &asked,
            quota,
            now,
            &tx,
        )
        .await;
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
    parent_id: &str,
    ancestor_ids: &[String],
    asked: &Propfind,
    quota: DavQuota,
    now: i64,
    tx: &tokio::sync::mpsc::Sender<Result<Bytes, std::io::Error>>,
) {
    let ancestor_refs: Vec<&str> = ancestor_ids.iter().map(String::as_str).collect();
    let mut cursor: Option<String> = None;
    loop {
        let page = match ctx
            .org_app()
            .list_dav_children_page(parent_id, cursor.as_deref(), PROPFIND_PAGE_SIZE)
            .await
        {
            Ok(rows) => rows,
            Err(error) => {
                tracing::warn!(%error, parent_id, "PROPFIND child page query failed mid-stream");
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
                .list_dav_locks_for_nodes(&ancestor_refs, &ids, now)
                .await,
        ) else {
            let _ = tx
                .send(Err(std::io::Error::other("database error during PROPFIND")))
                .await;
            return;
        };
        if !emit_child_page(ctx, &page, &props_map, &locks_map, asked, quota, now, tx).await {
            return;
        }
        if i64::try_from(page.len()).unwrap_or(i64::MAX) < PROPFIND_PAGE_SIZE {
            break;
        }
        cursor = page.last().map(|n| n.name.clone());
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "streaming helper avoids cloning batch maps"
)]
async fn emit_child_page(
    ctx: &DavContext,
    page: &[DavNode],
    props_map: &BTreeMap<String, Vec<DavProp>>,
    locks_map: &BTreeMap<String, Vec<DavLockRecord>>,
    asked: &Propfind,
    quota: DavQuota,
    now: i64,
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
            node: child,
            stored_props: c_props,
            stored_locks: c_locks,
            asked,
            quota,
            now,
        }) {
            if tx.send(Ok(Bytes::from(chunk))).await.is_err() {
                return false;
            }
        } else {
            let _ = tx
                .send(Err(std::io::Error::other(
                    "PROPFIND response entry too large",
                )))
                .await;
            return false;
        }
    }
    true
}

struct NodeResponseInput<'a> {
    href: &'a Href,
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

    let lock_parts: Vec<(LockScope, Depth, Option<Property>, Duration, LockToken)> = input
        .stored_locks
        .iter()
        .filter_map(|rec| parse_lock_parts(rec, input.now))
        .collect();
    let active_locks: Vec<ActiveLock<'_>> = lock_parts
        .iter()
        .map(|(scope, depth, owner, timeout, token)| ActiveLock {
            scope: *scope,
            depth: *depth,
            owner: owner.as_ref(),
            timeout: *timeout,
            token,
            root: input.href,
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

pub(super) fn parse_lock_parts(
    rec: &DavLockRecord,
    now: i64,
) -> Option<(LockScope, Depth, Option<Property>, Duration, LockToken)> {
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
    Some((scope, depth, owner, timeout, token))
}
