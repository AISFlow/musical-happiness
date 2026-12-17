//! RFC 4918 Class 2 in-memory exclusive `LOCK` and `UNLOCK` handlers for `/dav/vault/**`.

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
use super::{VaultContext, build_lock_parts, evaluate_vault_if};
use crate::api::dav::propfind::millis_to_http_time;
use crate::api::dav::{
    DavReject, body_error_response, dav_error_response, dav_precondition_response,
    dav_status_to_http, header_error_response, read_bounded_xml, reject, xml_response,
};
use crate::app::dav::DavQuota;
use crate::app::dav_vault::{
    ATTACHMENTS_FOLDER, AcquireLockError, CollabFlush, DEFAULT_VAULT_LOCK_TTL, LockAuthError,
    MAX_VAULT_LOCK_TTL, ScratchKind, VaultLock, classify_scratch,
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
    let node_kind = match resolve_lock_target(ctx, &path).await {
        Ok(k) => k,
        Err(resp) => return resp.into_response(),
    };
    match parsed {
        LockRequest::Refresh => handle_refresh(ctx, req_headers, &path, ttl).await,
        LockRequest::New(info) => {
            if info.scope() != LockScope::Exclusive {
                return StatusCode::PRECONDITION_FAILED.into_response();
            }
            let depth_hdr = req_headers.get("depth").map(HeaderValue::as_bytes);
            let res_kind = match node_kind {
                DavNodeKind::Collection => ResourceKind::Collection,
                DavNodeKind::Resource => ResourceKind::Resource,
            };
            let depth = match Depth::for_method(Method::Lock, res_kind, depth_hdr) {
                Ok(d) => d,
                Err(err) => return header_error_response(&err),
            };
            let target_etag = if has_etag_precondition(req_headers) {
                match resolve_vault_etag(ctx, &ctx.segments).await {
                    Ok(e) => e,
                    Err(resp) => return resp.into_response(),
                }
            } else {
                None
            };
            if let Err(resp) =
                evaluate_vault_if(ctx, req_headers, &path, target_etag.as_deref()).await
            {
                return resp.into_response();
            }
            let owner_xml = info.owner().map(|p| p.as_xml().to_owned());
            match ctx.vault.runtime().acquire_lock(
                ctx.key(&path),
                &ctx.vault.user_id,
                node_kind,
                depth,
                owner_xml,
                ttl,
            ) {
                Ok(lock) => {
                    let token_hdr = LockToken::from_id(&lock.token).map(|t| format!("<{t}>"));
                    encode_lock_reply(ctx, StatusCode::OK, token_hdr.as_deref(), &[lock])
                }
                Err(AcquireLockError::Conflict { path, kind }) => {
                    let href = ctx.href_for_path(&path, kind).ok();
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

/// Validates container existence (`404` on missing/Diary/inaccessible) and `ManageCards`
/// RBAC (`403` for `Viewer`/`Commenter`) before acquiring or refreshing any lock, and
/// determines whether the lock root is a collection (for trailing `/` in `<D:lockroot>`).
async fn resolve_lock_target(ctx: &VaultContext, path: &str) -> Result<DavNodeKind, DavReject> {
    if ctx.segments.is_empty() {
        return Ok(DavNodeKind::Collection);
    }
    if classify_scratch(&ctx.segments[..1]).is_some() {
        return Ok(
            match ctx.vault.runtime().get_scratch(ctx.scratch_key(path)) {
                Some(entry) if matches!(entry.kind, ScratchKind::Collection) => {
                    DavNodeKind::Collection
                }
                _ => DavNodeKind::Resource,
            },
        );
    }
    let entry = ctx
        .vault
        .find_container(&ctx.segments[0])
        .await
        .map_err(|e| reject(e.into_response()))?
        .ok_or_else(|| reject(StatusCode::NOT_FOUND.into_response()))?;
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
    if ctx.segments.len() == 1 {
        return Ok(DavNodeKind::Collection);
    }
    if classify_scratch(&ctx.segments).is_some() {
        return Ok(
            match ctx.vault.runtime().get_scratch(ctx.scratch_key(path)) {
                Some(entry) if matches!(entry.kind, ScratchKind::Collection) => {
                    DavNodeKind::Collection
                }
                _ => DavNodeKind::Resource,
            },
        );
    }
    let rest = &ctx.segments[1..];
    if rest.len() == 1 && rest[0] == ATTACHMENTS_FOLDER {
        return Ok(DavNodeKind::Collection);
    }
    if rest[0] == ATTACHMENTS_FOLDER {
        return Ok(DavNodeKind::Resource);
    }
    let tree = ctx
        .vault
        .load_container_tree(entry, CollabFlush::Skip)
        .await
        .map_err(|e| reject(e.into_response()))?;
    if tree.find_folder(rest).is_some() {
        Ok(DavNodeKind::Collection)
    } else {
        Ok(DavNodeKind::Resource)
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
    if !ctx.segments.is_empty() && classify_scratch(&ctx.segments[..1]).is_none() {
        match ctx.vault.find_container(&ctx.segments[0]).await {
            Ok(Some(_)) => {}
            Ok(None) => return StatusCode::NOT_FOUND.into_response(),
            Err(err) => return err.into_response(),
        }
    }
    let path = ctx.vault_path();
    if let Err(resp) = evaluate_vault_if(ctx, req_headers, &path, None).await {
        return resp.into_response();
    }
    let StateToken::Lock(lock_token) = state_token else {
        return dav_precondition_response(
            StatusCode::CONFLICT,
            &Precondition::LockTokenMatchesRequestUri,
        );
    };
    match ctx.vault.runtime().unlock(
        ctx.key(&path),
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
    path: &str,
    ttl: Duration,
) -> Response {
    if req_headers.get("if").is_none() {
        return header_error_response(&HeaderError::Malformed(Header::If));
    }
    let submitted = match evaluate_vault_if(ctx, req_headers, path, None).await {
        Ok(t) => t,
        Err(resp) => return resp.into_response(),
    };
    match ctx.vault.runtime().refresh_lock(
        ctx.key(path),
        &ctx.vault.user_id,
        ctx.vault.role,
        &submitted,
        ttl,
    ) {
        Ok(Some(lock)) => encode_lock_reply(ctx, StatusCode::OK, None, &[lock]),
        Ok(None) => StatusCode::PRECONDITION_FAILED.into_response(),
        Err(LockAuthError::Forbidden) => StatusCode::FORBIDDEN.into_response(),
    }
}

fn encode_lock_reply(
    ctx: &VaultContext,
    status: StatusCode,
    lock_token_header: Option<&str>,
    locks: &[VaultLock],
) -> Response {
    let parts = build_lock_parts(ctx, locks, Instant::now());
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
    item: &VaultPropItem,
    asked: &Propfind,
    quota: DavQuota,
    now: Instant,
) -> Result<Vec<u8>, DavReject> {
    let etag = item.etag.as_deref().and_then(|e| EntityTag::strong(e).ok());
    let locks = ctx
        .vault
        .runtime()
        .covering_locks(ctx.key(&item.path), &ctx.vault.user_id);
    let parts = build_lock_parts(ctx, &locks, now);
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
