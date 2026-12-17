//! Two-way WebDAV Markdown Vault HTTP layer (`/dav/vault`, `/dav/vault/personal/…`, and
//! `/dav/vault/w/{workspaceId}/…`).

mod locks;
mod mutate;
mod propfind;
mod put;
mod read;

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use axum::body::Body;
use axum::http::header::{IF_MATCH, IF_NONE_MATCH};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use fvoci_model::dav::DavNodeKind;
use fvoci_webdav::{
    ActiveLock, Depth, EntityTag, Href, IfHeader, LockScope, LockToken, Method, MultiStatus,
    PathMode, Precondition, Prop, PropResult, Property, PropertyUpdate, ResourceState, ResourceTag,
    Status,
};

use super::options::{OptionsTarget, handle_options};
use super::origin::{DavRoute, href_for_prefix, parse_dav_uri};
use super::read_write::ReadKind;
use super::{
    DavReject, body_error_response, dav_error_response, dav_precondition_response,
    dav_status_to_http, header_error_response, method_not_allowed_response, read_bounded_xml,
    reject, xml_response,
};
use crate::api::etag::if_none_match_matches;
use crate::app::App;
use crate::app::dav::VerifiedDavToken;
use crate::app::dav_vault::{ScratchError, VaultKey, VaultLock, VaultWorkspace, WriteLockScope};
use crate::request_log::Peer;

/// Authenticated workspace-scoped context for one `/dav/vault/**` request.
#[derive(Debug, Clone)]
pub(super) struct VaultContext {
    pub(super) root_app: App,
    pub(super) verified: VerifiedDavToken,
    pub(super) vault: VaultWorkspace,
    pub(super) base_path: String,
    pub(super) namespace_prefix: Vec<String>,
    pub(super) segments: Vec<String>,
    pub(super) peer: Option<Peer>,
    pub(super) is_personal: bool,
}

impl VaultContext {
    pub(super) fn org_app(&self) -> &App {
        &self.verified.app
    }

    pub(super) fn vault_path(&self) -> String {
        self.segments.join("/")
    }

    pub(super) fn key<'a>(&'a self, path: &'a str) -> VaultKey<'a> {
        VaultKey::new(&self.vault.org_id, &self.vault.workspace_id, path)
    }

    pub(super) fn href(
        &self,
        rel_segments: &[String],
        kind: DavNodeKind,
    ) -> Result<Href, DavReject> {
        href_for_prefix(&self.base_path, &self.namespace_prefix, rel_segments, kind)
    }

    pub(super) fn href_for_path(&self, path: &str, kind: DavNodeKind) -> Result<Href, DavReject> {
        let segs: Vec<String> = path
            .split('/')
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect();
        self.href(&segs, kind)
    }
}

/// Dispatches `/dav/vault`, `/dav/vault/personal/**`, and `/dav/vault/w/{workspaceId}/**`.
pub(in crate::api::dav) async fn handle_vault(
    (app, verified, route): (App, VerifiedDavToken, DavRoute),
    (dav_method, base_path, peer): (Option<Method>, String, Option<Peer>),
    (headers, body): (HeaderMap, Body),
) -> Response {
    let (vault, namespace_prefix, segments, is_personal) = match route {
        DavRoute::VaultRoot => {
            if dav_method == Some(Method::Options) {
                verified.app.note_dav_activity(verified.org_kind).await;
                return handle_options(&verified.app, verified.access, OptionsTarget::Vault).await;
            }
            return StatusCode::NOT_FOUND.into_response();
        }
        DavRoute::VaultPersonal(segs) => match app.resolve_personal_vault(&verified).await {
            Ok(v) => (
                v,
                vec!["dav".to_owned(), "vault".to_owned(), "personal".to_owned()],
                segs,
                true,
            ),
            Err(err) => return err.into_response(),
        },
        DavRoute::VaultWorkspace {
            workspace_id,
            segments,
        } => match app.resolve_workspace_vault(&verified, &workspace_id).await {
            Ok(v) => (
                v,
                vec![
                    "dav".to_owned(),
                    "vault".to_owned(),
                    "w".to_owned(),
                    workspace_id,
                ],
                segments,
                false,
            ),
            Err(err) => return err.into_response(),
        },
        _ => return StatusCode::NOT_FOUND.into_response(),
    };

    let ctx = VaultContext {
        root_app: app,
        verified,
        vault,
        base_path,
        namespace_prefix,
        segments,
        peer,
        is_personal,
    };
    ctx.org_app().note_dav_activity(ctx.verified.org_kind).await;

    match dav_method {
        Some(Method::Options) => {
            handle_options(ctx.org_app(), ctx.verified.access, OptionsTarget::Vault).await
        }
        Some(Method::Propfind) => propfind::handle_propfind(&ctx, &headers, body).await,
        Some(Method::Proppatch) => handle_proppatch(&ctx, &headers, body).await,
        Some(Method::Get) => read::handle_get_or_head(&ctx, ReadKind::Get, &headers).await,
        Some(Method::Head) => read::handle_get_or_head(&ctx, ReadKind::Head, &headers).await,
        Some(Method::Put) => put::handle_put(&ctx, &headers, body).await,
        Some(Method::Mkcol) => mutate::handle_mkcol(&ctx, &headers, body).await,
        Some(Method::Delete) => mutate::handle_delete(&ctx, &headers).await,
        Some(Method::Copy) => {
            mutate::handle_transfer(&ctx, mutate::TransferKind::Copy, &headers).await
        }
        Some(Method::Move) => {
            mutate::handle_transfer(&ctx, mutate::TransferKind::Move, &headers).await
        }
        Some(Method::Lock) => locks::handle_lock(&ctx, &headers, body).await,
        Some(Method::Unlock) => locks::handle_unlock(&ctx, &headers),
        None => method_not_allowed_response(),
    }
}

/// Evaluates an optional RFC 4918 `If` header against `target_path` (and optional `etag`)
/// plus any `<Resource-Tag>` URIs, returning all submitted lock token UUIDs or `412`.
pub(super) fn evaluate_vault_if(
    ctx: &VaultContext,
    headers: &HeaderMap,
    target_path: &str,
    target_etag: Option<&str>,
) -> Result<Vec<String>, DavReject> {
    let Some(raw) = headers.get("if") else {
        return Ok(Vec::new());
    };
    let parsed =
        IfHeader::try_from(raw.as_bytes()).map_err(|err| reject(header_error_response(&err)))?;
    let req_locks: Vec<LockToken> = ctx
        .vault
        .runtime()
        .covering_locks(ctx.key(target_path))
        .iter()
        .filter_map(|l| LockToken::from_id(&l.token))
        .collect();
    let req_etag = target_etag.and_then(|e| EntityTag::strong(e).ok());

    let mut tagged: BTreeMap<String, Vec<LockToken>> = BTreeMap::new();
    for tag in parsed.resources() {
        let locks = tagged_locks_for_uri(ctx, headers, tag);
        tagged.insert(tag.as_str().to_owned(), locks);
    }
    let holds = parsed.evaluate(|tag| match tag {
        None => ResourceState {
            etag: req_etag.as_ref(),
            locks: &req_locks,
        },
        Some(t) => match tagged.get(t.as_str()) {
            Some(locks) => ResourceState { etag: None, locks },
            None => ResourceState::default(),
        },
    });
    if !holds {
        return Err(reject(StatusCode::PRECONDITION_FAILED.into_response()));
    }
    Ok(parsed.submitted().map(|t| t.id().to_owned()).collect())
}

fn tagged_locks_for_uri(
    ctx: &VaultContext,
    headers: &HeaderMap,
    tag: &ResourceTag,
) -> Vec<LockToken> {
    let Ok(route) = parse_dav_uri(
        &ctx.root_app,
        headers,
        ctx.peer,
        tag.as_str(),
        PathMode::Lookup,
    ) else {
        return Vec::new();
    };
    let segs = match route {
        DavRoute::VaultPersonal(s) if ctx.is_personal => s,
        DavRoute::VaultWorkspace {
            workspace_id,
            segments,
        } if !ctx.is_personal && workspace_id == ctx.vault.workspace_id => segments,
        _ => return Vec::new(),
    };
    let path = segs.join("/");
    ctx.vault
        .runtime()
        .covering_locks(ctx.key(&path))
        .iter()
        .filter_map(|l| LockToken::from_id(&l.token))
        .collect()
}

/// Checks active write locks on `path`, returning `423 Locked` with `<D:lock-token-submitted>`
/// when an active lock is missing from `submitted_tokens`.
pub(super) fn check_vault_write_locks(
    ctx: &VaultContext,
    path: &str,
    scope: WriteLockScope,
    submitted_tokens: &[String],
) -> Result<(), DavReject> {
    if let Err(locked_path) =
        ctx.vault
            .runtime()
            .check_write_locks(ctx.key(path), scope, submitted_tokens)
    {
        let href = ctx.href_for_path(&locked_path, DavNodeKind::Resource)?;
        return Err(reject(dav_precondition_response(
            StatusCode::LOCKED,
            &Precondition::LockTokenSubmitted(href),
        )));
    }
    Ok(())
}

/// Enforces `If-Match` and `If-None-Match` preconditions for write requests (`412`).
pub(super) fn check_write_preconditions(
    headers: &HeaderMap,
    current_unquoted_etag: Option<&str>,
) -> Result<(), DavReject> {
    let current_quoted = current_unquoted_etag
        .and_then(|e| EntityTag::strong(e).ok())
        .map(|t| t.to_string());
    if headers.contains_key(IF_MATCH) {
        let Some(ref quoted) = current_quoted else {
            return Err(reject(StatusCode::PRECONDITION_FAILED.into_response()));
        };
        if !if_match_matches(headers, quoted) {
            return Err(reject(StatusCode::PRECONDITION_FAILED.into_response()));
        }
    }
    if headers.contains_key(IF_NONE_MATCH)
        && let Some(ref quoted) = current_quoted
        && if_none_match_matches(headers, quoted)
    {
        return Err(reject(StatusCode::PRECONDITION_FAILED.into_response()));
    }
    Ok(())
}

/// Evaluates HTTP `If-Match` against `current_quoted_etag` (already surrounded in `"`).
pub(super) fn if_match_matches(headers: &HeaderMap, current_quoted_etag: &str) -> bool {
    let mut vals = headers.get_all(IF_MATCH).iter();
    let Some(first) = vals.next() else {
        return true;
    };
    std::iter::once(first)
        .chain(vals)
        .filter_map(|v| v.to_str().ok())
        .any(|list| {
            let trimmed = list.trim();
            trimmed == "*"
                || trimmed
                    .split(',')
                    .map(str::trim)
                    .any(|t| t == current_quoted_etag)
        })
}

/// Owned parts for serializing active in-memory vault locks into `<D:activelock>`.
pub(super) struct VaultLockParts {
    pub(super) depth: Depth,
    pub(super) owner: Option<Property>,
    pub(super) timeout: Duration,
    pub(super) token: LockToken,
    pub(super) root: Href,
}

impl VaultLockParts {
    pub(super) fn as_active(&self) -> ActiveLock<'_> {
        ActiveLock {
            scope: LockScope::Exclusive,
            depth: self.depth,
            owner: self.owner.as_ref(),
            timeout: self.timeout,
            token: &self.token,
            root: &self.root,
        }
    }
}

/// Converts active [`VaultLock`] records covering `path` into protocol-level parts.
pub(super) fn build_lock_parts(
    ctx: &VaultContext,
    locks: &[VaultLock],
    now: Instant,
) -> Vec<VaultLockParts> {
    locks
        .iter()
        .filter_map(|lock| {
            let token = LockToken::from_id(&lock.token)?;
            let owner = lock
                .owner_xml
                .as_deref()
                .and_then(|xml| Property::from_xml(xml).ok());
            let root = ctx.href_for_path(&lock.path, DavNodeKind::Resource).ok()?;
            Some(VaultLockParts {
                depth: lock.depth,
                owner,
                timeout: lock.remaining(now),
                token,
                root,
            })
        })
        .collect()
}

/// Maps a [`ScratchError`] into its RFC 4918 HTTP status response.
pub(super) fn scratch_err_response(err: ScratchError) -> Response {
    match err {
        ScratchError::TooLarge => dav_error_response(
            StatusCode::PAYLOAD_TOO_LARGE,
            "scratch payload exceeds in-memory quarantine limit",
        ),
        ScratchError::AlreadyExistsOrCollection => StatusCode::METHOD_NOT_ALLOWED.into_response(),
        ScratchError::PreconditionFailed => StatusCode::PRECONDITION_FAILED.into_response(),
        ScratchError::NotFound => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn handle_proppatch(ctx: &VaultContext, headers: &HeaderMap, body: Body) -> Response {
    if !ctx.vault.can_write {
        return StatusCode::FORBIDDEN.into_response();
    }
    let raw = match read_bounded_xml(body).await {
        Ok(b) => b,
        Err(resp) => return resp.into_response(),
    };
    let update = match PropertyUpdate::parse(&raw) {
        Ok(u) => u,
        Err(err) => return body_error_response(&err),
    };
    let path = ctx.vault_path();
    let tokens = match evaluate_vault_if(ctx, headers, &path, None) {
        Ok(t) => t,
        Err(resp) => return resp.into_response(),
    };
    if let Err(resp) = check_vault_write_locks(ctx, &path, WriteLockScope::TargetOnly, &tokens) {
        return resp.into_response();
    }
    let kind = if ctx.segments.is_empty() {
        DavNodeKind::Collection
    } else {
        DavNodeKind::Resource
    };
    let href = match ctx.href(&ctx.segments, kind) {
        Ok(h) => h,
        Err(resp) => return resp.into_response(),
    };
    // Vault properties are live projections of FVOCI items; report 403 on protected live
    // properties and accept no-op dead-property probes from OS clients (Finder/Cyberduck).
    let mut results = Vec::with_capacity(update.changes().len());
    for change in update.changes() {
        let (status, error) = if change.name().live().is_some() {
            (
                Status::Forbidden,
                Some(Precondition::CannotModifyProtectedProperty),
            )
        } else {
            (Status::Ok, None)
        };
        results.push(PropResult {
            prop: Prop::Name(change.name()),
            status,
            error,
        });
    }
    let mut ms = MultiStatus::new();
    let _ = ms.properties(&href, &results);
    match ms.finish() {
        Ok(xml) => xml_response(StatusCode::MULTI_STATUS, xml),
        Err(err) => dav_error_response(dav_status_to_http(err.status()), &err.to_string()),
    }
}
