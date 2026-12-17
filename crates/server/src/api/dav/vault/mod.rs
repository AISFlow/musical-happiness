//! Two-way WebDAV Markdown Vault HTTP layer (`/dav/vault`, `/dav/vault/personal/…`, and
//! `/dav/vault/w/{workspaceId}/…`).

mod guard;
mod guard_if;
mod locks;
mod mutate;
mod propfind;
mod put;
mod read;
mod read_headers;
mod transfer;
mod transfer_cross;

use std::collections::HashMap;

use axum::body::Body;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use fvoci_model::dav::DavNodeKind;
use fvoci_webdav::{
    Href, Method, MultiStatus, Precondition, Prop, PropResult, PropertyUpdate, Status,
};

use self::guard::{
    ScratchAccess, TargetState, VaultLockParts, build_lock_parts, check_scratch_container_access,
    check_vault_write_locks, check_write_preconditions, classify_vault_scratch, evaluate_vault_if,
    has_bracketed_if_etag, has_etag_precondition, header_has_wildcard, needs_target_etag,
    parse_etag_match_spec, scratch_err_response, scratch_lock_path,
};
use super::options::{OptionsTarget, handle_options};
use super::origin::{DavRoute, href_for_prefix};
use super::read_write::ReadKind;
use super::{
    DavReject, body_error_response, dav_error_response, dav_status_to_http,
    method_not_allowed_response, read_bounded_xml, reject, xml_response,
};
use crate::app::App;
use crate::app::dav::VerifiedDavToken;
use crate::app::dav_vault::{
    ATTACHMENTS_FOLDER, CollabFlush, ScratchKey, ScratchKind, VaultKey, VaultWorkspace,
    WriteLockScope, classify_scratch,
};
use crate::permissions::ContainerPermission;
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

/// Canonical lock key for a container root (`c:<id>`) or item inside it (`c:<id>/<rest>`).
pub(super) fn container_lock_path(container_id: &str, rest: &[String]) -> String {
    if rest.is_empty() {
        format!("c:{container_id}")
    } else {
        format!("c:{container_id}/{}", rest.join("/"))
    }
}

/// Canonical lock key for a root-level scratch or non-container path (`s:<raw>`).
pub(super) fn root_scratch_lock_path(raw: &str) -> String {
    if raw.is_empty() {
        String::new()
    } else {
        format!("s:{raw}")
    }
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

    pub(super) fn scratch_key<'a>(&'a self, path: &'a str) -> ScratchKey<'a> {
        ScratchKey::new(
            &self.vault.org_id,
            &self.vault.workspace_id,
            &self.vault.user_id,
            path,
        )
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

    /// Resolves `segments` to its canonical lock key (`""`, `c:<container_id>...`, or `s:<raw>`).
    pub(super) async fn resolve_lock_path(&self, segments: &[String]) -> Result<String, DavReject> {
        if segments.is_empty() {
            return Ok(String::new());
        }
        if segments[0].starts_with('.') && classify_scratch(&segments[..1]).is_some() {
            return Ok(root_scratch_lock_path(&segments.join("/")));
        }
        if let Some(entry) = self
            .vault
            .find_container(&segments[0])
            .await
            .map_err(|e| reject(e.into_response()))?
        {
            return Ok(container_lock_path(&entry.container.id, &segments[1..]));
        }
        Ok(root_scratch_lock_path(&segments.join("/")))
    }

    /// Projects a canonical lock key back to the caller's visible `<D:href>`, returning `None`
    /// if the locked container is not visible in `containers`.
    pub(super) fn href_for_lock_path_with(
        &self,
        lock_path: &str,
        kind: DavNodeKind,
        containers: &HashMap<String, String>,
    ) -> Result<Option<Href>, DavReject> {
        if lock_path.is_empty() {
            return self.href(&[], kind).map(Some);
        }
        if let Some(raw) = lock_path.strip_prefix("s:") {
            return self.href_for_path(raw, kind).map(Some);
        }
        if let Some(cid_rest) = lock_path.strip_prefix("c:") {
            let (cid, rest) = cid_rest
                .split_once('/')
                .map_or((cid_rest, None), |(c, r)| (c, Some(r)));
            let Some(folder_name) = containers.get(cid) else {
                return Ok(None);
            };
            let mut segs = vec![folder_name.clone()];
            if let Some(tail) = rest {
                segs.extend(tail.split('/').filter(|s| !s.is_empty()).map(str::to_owned));
            }
            return self.href(&segs, kind).map(Some);
        }
        self.href_for_path(lock_path, kind).map(Some)
    }

    /// Projects a canonical lock key back to the caller's visible `<D:href>`, loading the
    /// caller's container map only when `lock_path` is container-scoped (`c:...`).
    pub(super) async fn href_for_lock_path(
        &self,
        lock_path: &str,
        kind: DavNodeKind,
    ) -> Result<Option<Href>, DavReject> {
        if !lock_path.starts_with("c:") {
            return self.href_for_lock_path_with(lock_path, kind, &HashMap::new());
        }
        let list = self
            .vault
            .list_containers()
            .await
            .map_err(|e| reject(e.into_response()))?;
        let map: HashMap<String, String> = list
            .into_iter()
            .map(|c| (c.container.id, c.folder_name))
            .collect();
        self.href_for_lock_path_with(lock_path, kind, &map)
    }

    /// Formats a `423 Locked` precondition `<D:href>` for `lock_path`, falling back safely to
    /// the request target if the container disappeared concurrently.
    pub(super) async fn lock_error_href(
        &self,
        lock_path: &str,
        kind: DavNodeKind,
    ) -> Result<Href, DavReject> {
        match self.href_for_lock_path(lock_path, kind).await? {
            Some(href) => Ok(href),
            None => self.href(&self.segments, kind),
        }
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
            transfer::handle_transfer(&ctx, transfer::TransferKind::Copy, &headers).await
        }
        Some(Method::Move) => {
            transfer::handle_transfer(&ctx, transfer::TransferKind::Move, &headers).await
        }
        Some(Method::Lock) => locks::handle_lock(&ctx, &headers, body).await,
        Some(Method::Unlock) => locks::handle_unlock(&ctx, &headers).await,
        None => method_not_allowed_response(),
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
    let (kind, target_etag, lock_path) = match resolve_proppatch_target(ctx, headers, &path).await {
        Ok(target) => target,
        Err(resp) => return resp.into_response(),
    };
    let tokens = match evaluate_vault_if(
        ctx,
        headers,
        &lock_path,
        target_etag.as_deref(),
        CollabFlush::Flush,
    )
    .await
    {
        Ok(t) => t,
        Err(resp) => return resp.into_response(),
    };
    if let Err(resp) =
        check_vault_write_locks(ctx, &lock_path, WriteLockScope::TargetOnly, &tokens).await
    {
        return resp.into_response();
    }
    let target_state = match kind {
        DavNodeKind::Collection => TargetState::Collection,
        DavNodeKind::Resource => TargetState::Resource(target_etag.as_deref()),
    };
    if let Err(resp) = check_write_preconditions(headers, target_state) {
        return resp.into_response();
    }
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
    if let Err(err) = ms.properties(&href, &results) {
        return dav_error_response(dav_status_to_http(err.status()), &err.to_string());
    }
    match ms.finish() {
        Ok(xml) => xml_response(StatusCode::MULTI_STATUS, xml),
        Err(err) => dav_error_response(dav_status_to_http(err.status()), &err.to_string()),
    }
}

async fn resolve_proppatch_target(
    ctx: &VaultContext,
    headers: &HeaderMap,
    path: &str,
) -> Result<(DavNodeKind, Option<String>, String), DavReject> {
    if ctx.segments.is_empty() {
        return Ok((DavNodeKind::Collection, None, String::new()));
    }
    if classify_vault_scratch(ctx, &ctx.segments).await?.is_some() {
        let container =
            check_scratch_container_access(ctx, &ctx.segments, ScratchAccess::Write).await?;
        let lock_path = scratch_lock_path(container.as_ref(), &ctx.segments, path);
        let entry = ctx
            .vault
            .runtime()
            .get_scratch(ctx.scratch_key(path))
            .ok_or_else(|| reject(StatusCode::NOT_FOUND.into_response()))?;
        return Ok(match entry.kind {
            ScratchKind::Collection => (DavNodeKind::Collection, None, lock_path),
            ScratchKind::Resource { etag, .. } => (DavNodeKind::Resource, Some(etag), lock_path),
        });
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
        "access denied to modify vault properties",
    )
    .map_err(|e| reject(e.into_response()))?;
    let lock_path = container_lock_path(&entry.container.id, &ctx.segments[1..]);
    if ctx.segments.len() == 1 {
        return Ok((DavNodeKind::Collection, None, lock_path));
    }
    let rest = &ctx.segments[1..];
    let need_etag = needs_target_etag(headers);
    let flush = if need_etag && rest[0] != ATTACHMENTS_FOLDER {
        CollabFlush::Flush
    } else {
        CollabFlush::Skip
    };
    let tree = ctx
        .vault
        .load_container_tree(entry, flush)
        .await
        .map_err(|e| reject(e.into_response()))?;
    if rest[0] == ATTACHMENTS_FOLDER {
        return match rest.len() {
            1 => Ok((DavNodeKind::Collection, None, lock_path)),
            2 => tree
                .find_attachment(&rest[1])
                .map(|a| (DavNodeKind::Resource, Some(a.etag.clone()), lock_path))
                .ok_or_else(|| reject(StatusCode::NOT_FOUND.into_response())),
            _ => Err(reject(StatusCode::NOT_FOUND.into_response())),
        };
    }
    if tree.find_folder(rest).is_some() {
        return Ok((DavNodeKind::Collection, None, lock_path));
    }
    let note = tree
        .find_note(
            rest,
            ctx.vault.runtime(),
            &ctx.vault.org_id,
            &ctx.vault.workspace_id,
            &ctx.vault.user_id,
        )
        .ok_or_else(|| reject(StatusCode::NOT_FOUND.into_response()))?;
    let etag = if need_etag {
        let render_ctx = ctx
            .vault
            .prepare_render_context(&tree, &[note])
            .await
            .map_err(|e| reject(e.into_response()))?;
        Some(ctx.vault.render_note(&tree, note, &render_ctx).etag)
    } else {
        None
    };
    Ok((DavNodeKind::Resource, etag, lock_path))
}
