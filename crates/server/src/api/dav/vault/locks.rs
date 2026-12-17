//! RFC 4918 Class 2 in-memory exclusive `LOCK` and `UNLOCK` handlers for `/dav/vault/**`.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use axum::body::Body;
use axum::http::header::CONTENT_TYPE;
use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use fvoci_model::dav::DavNodeKind;
use fvoci_webdav::{
    ActiveLock, Depth, EntityTag, Header, HeaderError, HttpTime, LiveName, LiveProperty,
    LockRequest, LockScope, LockToken, Method, Precondition, Prop, PropResult, Propfind,
    ResourceKind, StateToken, Status, Timeout, encode_properties_response, lock_response,
};

use super::guard::{has_etag_precondition, resolve_vault_etag};
use super::propfind::VaultPropItem;
use super::{
    VaultContext, build_lock_parts, container_lock_path, evaluate_vault_if, root_scratch_lock_path,
};
use crate::api::dav::propfind::millis_to_http_time;
use crate::api::dav::{
    DavReject, body_error_response, dav_error_response, dav_precondition_response,
    dav_status_to_http, header_error_response, read_bounded_xml, reject, xml_response,
};
use crate::app::dav::DavQuota;
use crate::app::dav_vault::{
    ATTACHMENTS_FOLDER, AcquireLockError, CollabFlush, DEFAULT_VAULT_LOCK_TTL, LockAuthError,
    LockSpec, LockVisibility, MAX_VAULT_LOCK_TTL, ScratchKind, VaultLock, classify_scratch,
};
use crate::permissions::ContainerPermission;

const HDR_LOCK_TOKEN: HeaderName = HeaderName::from_static("lock-token");

/// Handles RFC 4918 exclusive write `LOCK` (new lock or empty-body refresh) in memory.
pub(super) async fn handle_lock(
    ctx: &VaultContext,
    req_headers: &HeaderMap,
    body: Body,
) -> Response {
    if !ctx.vault.can_write || (!ctx.is_personal && ctx.segments.is_empty()) {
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
    let ttl = match parse_lock_ttl(req_headers) {
        Ok(d) => d,
        Err(resp) => return resp.into_response(),
    };
    let path = ctx.vault_path();
    let target = match resolve_lock_target(ctx, &path).await {
        Ok(k) => k,
        Err(resp) => return resp.into_response(),
    };
    match parsed {
        LockRequest::Refresh => handle_refresh(ctx, req_headers, &target, ttl).await,
        LockRequest::New(info) => {
            if info.scope() != LockScope::Exclusive {
                return StatusCode::PRECONDITION_FAILED.into_response();
            }
            let depth_hdr = req_headers.get("depth").map(HeaderValue::as_bytes);
            let res_kind = match target.kind {
                DavNodeKind::Collection => ResourceKind::Collection,
                DavNodeKind::Resource => ResourceKind::Resource,
            };
            let depth = match Depth::for_method(Method::Lock, res_kind, depth_hdr) {
                Ok(d) => d,
                Err(err) => return header_error_response(&err),
            };
            let target_etag = if has_etag_precondition(req_headers) {
                match resolve_vault_etag(ctx, &ctx.segments, CollabFlush::Flush).await {
                    Ok(e) => e,
                    Err(resp) => return resp.into_response(),
                }
            } else {
                None
            };
            if let Err(resp) = evaluate_vault_if(
                ctx,
                req_headers,
                &target.lock_path,
                target_etag.as_deref(),
                CollabFlush::Flush,
            )
            .await
            {
                return resp.into_response();
            }
            let owner_xml = info.owner().map(|p| p.as_xml().to_owned());
            let spec = LockSpec {
                owner_user_id: &ctx.vault.user_id,
                kind: target.kind,
                visibility: target.visibility,
                depth,
                owner_xml,
                ttl,
            };
            match ctx
                .vault
                .runtime()
                .acquire_lock(ctx.key(&target.lock_path), spec)
            {
                Ok(lock) => {
                    let token_hdr = LockToken::from_id(&lock.token).map(|t| format!("<{t}>"));
                    encode_lock_reply(
                        ctx,
                        StatusCode::OK,
                        token_hdr.as_deref(),
                        &target.containers,
                        &[lock],
                    )
                }
                Err(AcquireLockError::Conflict { path, kind }) => {
                    let href = ctx.href_for_lock_path(&path, kind).await.ok().flatten();
                    dav_precondition_response(
                        StatusCode::LOCKED,
                        &Precondition::NoConflictingLock(href),
                    )
                }
                Err(AcquireLockError::StorageFull) => dav_precondition_response(
                    StatusCode::INSUFFICIENT_STORAGE,
                    &Precondition::SufficientDiskSpace,
                ),
            }
        }
    }
}

struct LockTarget {
    kind: DavNodeKind,
    visibility: LockVisibility,
    lock_path: String,
    containers: HashMap<String, String>,
}

/// Validates container existence (`404` on missing/Diary/inaccessible) and `ManageCards`
/// RBAC (`403` for `Viewer`/`Commenter`) before acquiring or refreshing any lock, and
/// determines node kind, visibility, and canonical lock key (`c:<container_id>...` / `s:<raw>`).
///
/// Always checks whether `segments[0]` resolves to a real container BEFORE treating a path
/// as root-level scratch so containers named like `Draft.tmp` never bypass container RBAC.
async fn resolve_lock_target(ctx: &VaultContext, path: &str) -> Result<LockTarget, DavReject> {
    if ctx.segments.is_empty() {
        return Ok(LockTarget {
            kind: DavNodeKind::Collection,
            visibility: LockVisibility::Shared,
            lock_path: String::new(),
            containers: HashMap::new(),
        });
    }
    if ctx.segments[0].starts_with('.') && classify_scratch(&ctx.segments[..1]).is_some() {
        return Ok(LockTarget {
            kind: scratch_node_kind(ctx, path),
            visibility: LockVisibility::ScratchPrivate,
            lock_path: root_scratch_lock_path(path),
            containers: HashMap::new(),
        });
    }
    let Some(entry) = ctx
        .vault
        .find_container(&ctx.segments[0])
        .await
        .map_err(|e| reject(e.into_response()))?
    else {
        if classify_scratch(&ctx.segments[..1]).is_some() {
            return Ok(LockTarget {
                kind: scratch_node_kind(ctx, path),
                visibility: LockVisibility::ScratchPrivate,
                lock_path: root_scratch_lock_path(path),
                containers: HashMap::new(),
            });
        }
        return Err(reject(StatusCode::NOT_FOUND.into_response()));
    };
    let on = ctx
        .vault
        .app
        .reach(&ctx.vault.user_id, &entry.container.id)
        .await
        .map_err(|e| reject(e.into_response()))?;
    on.require(
        ContainerPermission::ManageCards,
        "access denied to lock vault resource",
    )
    .map_err(|e| reject(e.into_response()))?;
    let lock_path = container_lock_path(&entry.container.id, &ctx.segments[1..]);
    let containers = HashMap::from([(entry.container.id.clone(), entry.folder_name.clone())]);
    if ctx.segments.len() == 1 {
        return Ok(LockTarget {
            kind: DavNodeKind::Collection,
            visibility: LockVisibility::Shared,
            lock_path,
            containers,
        });
    }
    let rest = &ctx.segments[1..];
    if classify_scratch(rest).is_some() {
        return Ok(LockTarget {
            kind: scratch_node_kind(ctx, path),
            visibility: LockVisibility::ScratchPrivate,
            lock_path,
            containers,
        });
    }
    let kind = if rest.len() == 1 && rest[0] == ATTACHMENTS_FOLDER {
        DavNodeKind::Collection
    } else if rest[0] == ATTACHMENTS_FOLDER {
        DavNodeKind::Resource
    } else {
        let tree = ctx
            .vault
            .load_container_tree(entry, CollabFlush::Skip)
            .await
            .map_err(|e| reject(e.into_response()))?;
        if tree.find_folder(rest).is_some() {
            DavNodeKind::Collection
        } else {
            DavNodeKind::Resource
        }
    };
    Ok(LockTarget {
        kind,
        visibility: LockVisibility::Shared,
        lock_path,
        containers,
    })
}

fn scratch_node_kind(ctx: &VaultContext, path: &str) -> DavNodeKind {
    match ctx.vault.runtime().get_scratch(ctx.scratch_key(path)) {
        Some(entry) if matches!(entry.kind, ScratchKind::Collection) => DavNodeKind::Collection,
        _ => DavNodeKind::Resource,
    }
}

/// Handles RFC 4918 `UNLOCK` (`204 No Content`, `403`, `404`, or `409`).
pub(super) async fn handle_unlock(ctx: &VaultContext, req_headers: &HeaderMap) -> Response {
    if !ctx.vault.can_write || (!ctx.is_personal && ctx.segments.is_empty()) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let Some(raw_token) = req_headers.get(&HDR_LOCK_TOKEN) else {
        return header_error_response(&HeaderError::Malformed(Header::LockToken));
    };
    let state_token = match StateToken::try_from(raw_token.as_bytes()) {
        Ok(tok) => tok,
        Err(err) => return header_error_response(&err),
    };
    let raw_path = ctx.vault_path();
    let lock_path = if let Some(first) = ctx.segments.first() {
        let dot_scratch = first.starts_with('.') && classify_scratch(&ctx.segments[..1]).is_some();
        if dot_scratch {
            root_scratch_lock_path(&raw_path)
        } else {
            match ctx.vault.find_container(first).await {
                Ok(Some(entry)) => container_lock_path(&entry.container.id, &ctx.segments[1..]),
                Ok(None) if classify_scratch(&ctx.segments[..1]).is_some() => {
                    root_scratch_lock_path(&raw_path)
                }
                Ok(None) => return StatusCode::NOT_FOUND.into_response(),
                Err(err) => return err.into_response(),
            }
        }
    } else {
        String::new()
    };
    if let Err(resp) =
        evaluate_vault_if(ctx, req_headers, &lock_path, None, CollabFlush::Flush).await
    {
        return resp.into_response();
    }
    let StateToken::Lock(lock_token) = state_token else {
        return dav_precondition_response(
            StatusCode::CONFLICT,
            &Precondition::LockTokenMatchesRequestUri,
        );
    };
    match ctx.vault.runtime().unlock(
        ctx.key(&lock_path),
        &ctx.vault.user_id,
        ctx.vault.role,
        lock_token.id(),
    ) {
        Ok(true) => StatusCode::NO_CONTENT.into_response(),
        Ok(false) => dav_precondition_response(
            StatusCode::CONFLICT,
            &Precondition::LockTokenMatchesRequestUri,
        ),
        Err(LockAuthError::Forbidden) => StatusCode::FORBIDDEN.into_response(),
    }
}

async fn handle_refresh(
    ctx: &VaultContext,
    req_headers: &HeaderMap,
    target: &LockTarget,
    ttl: Duration,
) -> Response {
    if req_headers.get("if").is_none() {
        return header_error_response(&HeaderError::Malformed(Header::If));
    }
    let submitted = match evaluate_vault_if(
        ctx,
        req_headers,
        &target.lock_path,
        None,
        CollabFlush::Flush,
    )
    .await
    {
        Ok(t) => t,
        Err(resp) => return resp.into_response(),
    };
    match ctx.vault.runtime().refresh_lock(
        ctx.key(&target.lock_path),
        &ctx.vault.user_id,
        ctx.vault.role,
        &submitted,
        ttl,
    ) {
        Ok(Some(lock)) => encode_lock_reply(ctx, StatusCode::OK, None, &target.containers, &[lock]),
        Ok(None) => StatusCode::PRECONDITION_FAILED.into_response(),
        Err(LockAuthError::Forbidden) => StatusCode::FORBIDDEN.into_response(),
    }
}

fn encode_lock_reply(
    ctx: &VaultContext,
    status: StatusCode,
    lock_token_header: Option<&str>,
    containers: &HashMap<String, String>,
    locks: &[VaultLock],
) -> Response {
    let parts = build_lock_parts(ctx, containers, locks, Instant::now());
    let active: Vec<ActiveLock<'_>> = parts.iter().map(super::VaultLockParts::as_active).collect();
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

fn parse_lock_ttl(headers: &HeaderMap) -> Result<Duration, DavReject> {
    let raw = headers.get("timeout").map(HeaderValue::as_bytes);
    let parsed = Timeout::from_header(raw).map_err(|err| reject(header_error_response(&err)))?;
    let ttl = match parsed {
        Timeout::Infinite => DEFAULT_VAULT_LOCK_TTL,
        Timeout::Seconds(n) => {
            Duration::from_secs(u64::from(n)).clamp(Duration::from_secs(1), MAX_VAULT_LOCK_TTL)
        }
    };
    Ok(ttl)
}

/// Encodes one vault `PROPFIND` `<D:response>` item including active lock discovery.
pub(super) fn encode_vault_item(
    ctx: &VaultContext,
    containers: &HashMap<String, String>,
    item: &VaultPropItem,
    asked: &Propfind,
    quota: DavQuota,
    now: Instant,
) -> Result<Vec<u8>, DavReject> {
    let etag = item.etag.as_deref().and_then(|e| EntityTag::strong(e).ok());
    let locks = ctx
        .vault
        .runtime()
        .covering_locks(ctx.key(&item.lock_path), &ctx.vault.user_id);
    let parts = build_lock_parts(ctx, containers, &locks, now);
    let active_locks: Vec<ActiveLock<'_>> =
        parts.iter().map(super::VaultLockParts::as_active).collect();
    let live = VaultLive {
        item,
        etag: etag.as_ref(),
        created: millis_to_http_time(item.created_at),
        modified: millis_to_http_time(item.updated_at),
        locks: &active_locks,
        quota,
    };
    let results = build_results(asked, &live);
    encode_properties_response(&item.href, &results).map_err(|err| {
        reject(dav_error_response(
            dav_status_to_http(err.status()),
            &err.to_string(),
        ))
    })
}

struct VaultLive<'a> {
    item: &'a VaultPropItem,
    etag: Option<&'a EntityTag>,
    created: HttpTime,
    modified: HttpTime,
    locks: &'a [ActiveLock<'a>],
    quota: DavQuota,
}

impl<'a> VaultLive<'a> {
    fn get(&self, name: LiveName) -> Option<LiveProperty<'a>> {
        let kind = if self.item.is_collection {
            ResourceKind::Collection
        } else {
            ResourceKind::Resource
        };
        match name {
            LiveName::CreationDate => Some(LiveProperty::CreationDate(self.created)),
            LiveName::DisplayName => Some(LiveProperty::DisplayName(&self.item.display_name)),
            LiveName::GetContentLength => {
                (!self.item.is_collection).then_some(LiveProperty::GetContentLength(self.item.size))
            }
            LiveName::GetContentType => (!self.item.is_collection)
                .then_some(LiveProperty::GetContentType(&self.item.content_type)),
            LiveName::GetEtag => self.etag.map(LiveProperty::GetEtag),
            LiveName::GetLastModified => Some(LiveProperty::GetLastModified(self.modified)),
            LiveName::LockDiscovery => Some(LiveProperty::LockDiscovery(self.locks)),
            LiveName::ResourceType => Some(LiveProperty::ResourceType(kind)),
            LiveName::SupportedLock => Some(LiveProperty::SupportedLock),
            LiveName::QuotaUsedBytes => Some(LiveProperty::QuotaUsedBytes(self.quota.used_bytes)),
            LiveName::QuotaAvailableBytes => self
                .quota
                .available_bytes
                .map(LiveProperty::QuotaAvailableBytes),
        }
    }
}

fn build_results<'a>(asked: &'a Propfind, live: &VaultLive<'a>) -> Vec<PropResult<'a>> {
    let ok = |prop| PropResult {
        prop,
        status: Status::Ok,
        error: None,
    };
    let missing = |name| PropResult {
        prop: Prop::Name(name),
        status: Status::NotFound,
        error: None,
    };
    match asked {
        Propfind::PropName => LiveName::ALL
            .into_iter()
            .filter(|&ln| live.get(ln).is_some())
            .map(|ln| ok(Prop::Name(ln.name())))
            .collect(),
        Propfind::AllProp { include } => LiveName::ALL
            .into_iter()
            .filter(|ln| ln.is_in_allprop())
            .chain(
                include
                    .iter()
                    .filter_map(|e| e.live().filter(|ln| !ln.is_in_allprop())),
            )
            .filter_map(|ln| live.get(ln))
            .map(|val| ok(Prop::Live(val)))
            .collect(),
        Propfind::Prop(names) => names
            .iter()
            .map(|name| {
                name.live()
                    .and_then(|ln| live.get(ln))
                    .map_or_else(|| missing(name), |val| ok(Prop::Live(val)))
            })
            .collect(),
    }
}
