//! `PROPFIND` handler (`Depth: 0` & `Depth: 1`; `Depth: infinity -> 403`) for
//! `/dav/vault/**`.
//!
//! Renders exact UTF-8 Markdown bytes for every projected `.md` note so `getcontentlength`
//! and strong SHA-256 `getetag` match `HEAD` and `GET` byte-for-byte.

use std::collections::HashMap;
use std::time::Instant;

use axum::body::Body;
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use fvoci_model::dav::DavNodeKind;
use fvoci_webdav::{
    Depth, Href, MULTISTATUS_CLOSE, MULTISTATUS_OPEN, Method, Propfind, ResourceKind,
};

use super::locks::encode_vault_item;
use super::{
    ScratchAccess, VaultContext, check_scratch_container_access, classify_vault_scratch,
    container_lock_path, root_scratch_lock_path,
};
use crate::api::dav::{
    DavReject, body_error_response, header_error_response, read_bounded_xml, reject, xml_response,
};
use crate::app::dav_vault::tree::{
    ContainerTree, VaultAttachmentEntry, VaultFolderEntry, VaultNoteEntry, VaultRenderContext,
};
use crate::app::dav_vault::{ATTACHMENTS_FOLDER, CollabFlush, ScratchEntry, ScratchKind};
use crate::auth::now_millis;

/// Metadata for one `<D:response>` entry emitted by vault `PROPFIND`.
pub(super) struct VaultPropItem {
    pub(super) href: Href,
    pub(super) lock_path: String,
    pub(super) is_collection: bool,
    pub(super) display_name: String,
    pub(super) content_type: String,
    pub(super) size: u64,
    pub(super) etag: Option<String>,
    pub(super) created_at: i64,
    pub(super) updated_at: i64,
}

impl VaultPropItem {
    fn collection(
        ctx: &VaultContext,
        segs: &[String],
        lock_path: String,
        display: String,
        created_at: i64,
        updated_at: i64,
    ) -> Result<Self, DavReject> {
        Ok(Self {
            href: ctx.href(segs, DavNodeKind::Collection)?,
            lock_path,
            is_collection: true,
            display_name: display,
            content_type: String::new(),
            size: 0,
            etag: None,
            created_at,
            updated_at,
        })
    }

    #[expect(clippy::too_many_arguments, reason = "internal propfind item builder")]
    fn resource(
        ctx: &VaultContext,
        segs: &[String],
        lock_path: String,
        display: String,
        content_type: String,
        size: u64,
        etag: String,
        times: (i64, i64),
    ) -> Result<Self, DavReject> {
        Ok(Self {
            href: ctx.href(segs, DavNodeKind::Resource)?,
            lock_path,
            is_collection: false,
            display_name: display,
            content_type,
            size,
            etag: Some(etag),
            created_at: times.0,
            updated_at: times.1,
        })
    }
}

/// Handles `PROPFIND` (`Depth: 0`, `Depth: 1`, rejecting `Depth: infinity` with `403`).
pub(super) async fn handle_propfind(
    ctx: &VaultContext,
    headers: &HeaderMap,
    body: Body,
) -> Response {
    let raw = match read_bounded_xml(body).await {
        Ok(b) => b,
        Err(resp) => return resp.into_response(),
    };
    let asked = match Propfind::parse(&raw) {
        Ok(p) => p,
        Err(err) => return body_error_response(&err),
    };
    let (items, containers) = match collect_propfind_items(ctx, headers).await {
        Ok(found) => found,
        Err(resp) => return resp.into_response(),
    };
    let quota = match ctx.org_app().dav_quota().await {
        Ok(q) => q,
        Err(err) => return err.into_response(),
    };
    let now_inst = Instant::now();
    let mut out = Vec::with_capacity(items.len() * 512 + MULTISTATUS_OPEN.len() + 32);
    out.extend_from_slice(MULTISTATUS_OPEN);
    for item in &items {
        let chunk = match encode_vault_item(ctx, &containers, item, &asked, quota, now_inst) {
            Ok(bytes) => bytes,
            Err(resp) => return resp.into_response(),
        };
        out.extend_from_slice(&chunk);
    }
    out.extend_from_slice(MULTISTATUS_CLOSE);
    xml_response(StatusCode::MULTI_STATUS, out)
}

async fn collect_propfind_items(
    ctx: &VaultContext,
    headers: &HeaderMap,
) -> Result<(Vec<VaultPropItem>, HashMap<String, String>), DavReject> {
    let depth_hdr = headers.get("depth").map(HeaderValue::as_bytes);
    if classify_vault_scratch(ctx, &ctx.segments).await?.is_some() {
        return collect_scratch_items(ctx, depth_hdr).await;
    }
    if ctx.segments.is_empty() {
        let depth = parse_depth(ResourceKind::Collection, depth_hdr)?;
        return collect_root_items(ctx, depth).await;
    }
    let entry = ctx
        .vault
        .find_container(&ctx.segments[0])
        .await
        .map_err(|e| reject(e.into_response()))?
        .ok_or_else(|| reject(StatusCode::NOT_FOUND.into_response()))?;
    let tree = ctx
        .vault
        .load_container_tree(entry, CollabFlush::Flush)
        .await
        .map_err(|e| reject(e.into_response()))?;
    let containers = HashMap::from([(tree.container.id.clone(), tree.folder_name.clone())]);
    let rest = &ctx.segments[1..];
    if rest.is_empty() {
        let depth = parse_depth(ResourceKind::Collection, depth_hdr)?;
        let items = collect_folder_items(ctx, &tree, &[], depth, None).await?;
        return Ok((items, containers));
    }
    if rest[0] == ATTACHMENTS_FOLDER {
        let items = collect_attachment_items(ctx, &tree, &rest[1..], depth_hdr)?;
        return Ok((items, containers));
    }
    if let Some(folder) = tree.find_folder(rest) {
        let depth = parse_depth(ResourceKind::Collection, depth_hdr)?;
        let items = collect_folder_items(ctx, &tree, rest, depth, Some(folder)).await?;
        return Ok((items, containers));
    }
    if let Some(note) = tree.find_note(
        rest,
        ctx.vault.runtime(),
        &ctx.vault.org_id,
        &ctx.vault.workspace_id,
        &ctx.vault.user_id,
    ) {
        let _ = parse_depth(ResourceKind::Resource, depth_hdr)?;
        let render_ctx = ctx
            .vault
            .prepare_render_context(&tree, &[note])
            .await
            .map_err(|e| reject(e.into_response()))?;
        let items = vec![note_prop_item(
            ctx,
            &tree,
            note,
            &render_ctx,
            Some(&ctx.segments),
        )?];
        return Ok((items, containers));
    }
    Err(reject(StatusCode::NOT_FOUND.into_response()))
}

fn parse_depth(kind: ResourceKind, header: Option<&[u8]>) -> Result<Depth, DavReject> {
    Depth::for_method(Method::Propfind, kind, header)
        .map_err(|err| reject(header_error_response(&err)))
}

async fn collect_scratch_items(
    ctx: &VaultContext,
    depth_hdr: Option<&[u8]>,
) -> Result<(Vec<VaultPropItem>, HashMap<String, String>), DavReject> {
    let container = check_scratch_container_access(ctx, &ctx.segments, ScratchAccess::Read).await?;
    let containers = container
        .as_ref()
        .map_or_default(|e| HashMap::from([(e.container.id.clone(), e.folder_name.clone())]));
    let container_id = container.as_ref().map(|e| e.container.id.as_str());
    let path = ctx.vault_path();
    let entry = ctx
        .vault
        .runtime()
        .get_scratch(ctx.scratch_key(&path))
        .ok_or_else(|| reject(StatusCode::NOT_FOUND.into_response()))?;
    let is_col = matches!(entry.kind, ScratchKind::Collection);
    let kind = if is_col {
        ResourceKind::Collection
    } else {
        ResourceKind::Resource
    };
    let depth = parse_depth(kind, depth_hdr)?;
    let name = ctx.segments.last().cloned().unwrap_or_default();
    let mut items = vec![scratch_prop_item(
        ctx,
        &ctx.segments,
        container_id,
        &name,
        &entry,
    )?];
    if is_col && depth == Depth::One {
        append_scratch_children(ctx, &ctx.segments, container_id, &mut items)?;
    }
    Ok((items, containers))
}

async fn collect_root_items(
    ctx: &VaultContext,
    depth: Depth,
) -> Result<(Vec<VaultPropItem>, HashMap<String, String>), DavReject> {
    let now = now_millis();
    let containers = ctx
        .vault
        .list_containers()
        .await
        .map_err(|e| reject(e.into_response()))?;
    let container_map: HashMap<String, String> = containers
        .iter()
        .map(|c| (c.container.id.clone(), c.folder_name.clone()))
        .collect();
    let latest = containers
        .iter()
        .map(|c| c.container.updated_at)
        .max()
        .unwrap_or(now);
    let mut items = vec![VaultPropItem::collection(
        ctx,
        &[],
        String::new(),
        "vault".to_owned(),
        latest,
        latest,
    )?];
    if depth == Depth::One {
        for c in containers {
            let segs = vec![c.folder_name.clone()];
            items.push(VaultPropItem::collection(
                ctx,
                &segs,
                container_lock_path(&c.container.id, &[]),
                c.folder_name,
                c.container.created_at,
                c.container.updated_at,
            )?);
        }
        append_scratch_children(ctx, &[], None, &mut items)?;
    }
    Ok((items, container_map))
}

async fn collect_folder_items(
    ctx: &VaultContext,
    tree: &ContainerTree,
    rel_dir: &[String],
    depth: Depth,
    folder: Option<&VaultFolderEntry>,
) -> Result<Vec<VaultPropItem>, DavReject> {
    let mut self_segs = vec![tree.folder_name.clone()];
    self_segs.extend(rel_dir.iter().cloned());
    let (display, created_at, updated_at) = match folder {
        Some(f) => (f.name.clone(), f.created_at, f.updated_at),
        None => (
            tree.folder_name.clone(),
            tree.container.created_at,
            tree.container.updated_at,
        ),
    };
    let mut items = vec![VaultPropItem::collection(
        ctx,
        &self_segs,
        container_lock_path(&tree.container.id, rel_dir),
        display,
        created_at,
        updated_at,
    )?];
    if depth == Depth::One {
        let (child_folders, child_notes) = tree.direct_children(rel_dir);
        for sub in child_folders {
            let mut segs = vec![tree.folder_name.clone()];
            segs.extend(sub.rel_path.iter().cloned());
            items.push(VaultPropItem::collection(
                ctx,
                &segs,
                container_lock_path(&tree.container.id, &sub.rel_path),
                sub.name.clone(),
                sub.created_at,
                sub.updated_at,
            )?);
        }
        if !child_notes.is_empty() {
            let render_ctx = ctx
                .vault
                .prepare_render_context(tree, &child_notes)
                .await
                .map_err(|e| reject(e.into_response()))?;
            for note in child_notes {
                items.push(note_prop_item(ctx, tree, note, &render_ctx, None)?);
            }
        }
        append_scratch_children(ctx, &self_segs, Some(&tree.container.id), &mut items)?;
    }
    Ok(items)
}

fn collect_attachment_items(
    ctx: &VaultContext,
    tree: &ContainerTree,
    after_attachments: &[String],
    depth_hdr: Option<&[u8]>,
) -> Result<Vec<VaultPropItem>, DavReject> {
    if after_attachments.is_empty() {
        let depth = parse_depth(ResourceKind::Collection, depth_hdr)?;
        let dir_segs = vec![tree.folder_name.clone(), ATTACHMENTS_FOLDER.to_owned()];
        let mut items = vec![VaultPropItem::collection(
            ctx,
            &dir_segs,
            container_lock_path(&tree.container.id, &dir_segs[1..]),
            ATTACHMENTS_FOLDER.to_owned(),
            tree.container.created_at,
            tree.container.updated_at,
        )?];
        if depth == Depth::One {
            for att in &tree.attachment_files {
                items.push(attachment_prop_item(ctx, tree, att)?);
            }
            append_scratch_children(ctx, &dir_segs, Some(&tree.container.id), &mut items)?;
        }
        return Ok(items);
    }
    if after_attachments.len() > 1 {
        return Err(reject(StatusCode::NOT_FOUND.into_response()));
    }
    let att = tree
        .find_attachment(&after_attachments[0])
        .ok_or_else(|| reject(StatusCode::NOT_FOUND.into_response()))?;
    let _ = parse_depth(ResourceKind::Resource, depth_hdr)?;
    Ok(vec![attachment_prop_item(ctx, tree, att)?])
}

fn note_prop_item(
    ctx: &VaultContext,
    tree: &ContainerTree,
    note: &VaultNoteEntry,
    render_ctx: &VaultRenderContext,
    requested_segs: Option<&[String]>,
) -> Result<VaultPropItem, DavReject> {
    let rendered = ctx.vault.render_note(tree, note, render_ctx);
    let canonical_segs;
    let segs: &[String] = if let Some(requested) = requested_segs {
        requested
    } else {
        canonical_segs = std::iter::once(tree.folder_name.clone())
            .chain(note.rel_path.iter().cloned())
            .collect::<Vec<_>>();
        &canonical_segs
    };
    let display = segs.last().cloned().unwrap_or_else(|| note.name.clone());
    let lock_path = container_lock_path(&tree.container.id, segs.get(1..).unwrap_or(&[]));
    VaultPropItem::resource(
        ctx,
        segs,
        lock_path,
        display,
        "text/markdown; charset=utf-8".to_owned(),
        rendered.size,
        rendered.etag,
        (rendered.created_at, rendered.updated_at),
    )
}

fn attachment_prop_item(
    ctx: &VaultContext,
    tree: &ContainerTree,
    att: &VaultAttachmentEntry,
) -> Result<VaultPropItem, DavReject> {
    let segs = [
        tree.folder_name.clone(),
        ATTACHMENTS_FOLDER.to_owned(),
        att.display_name.clone(),
    ];
    let updated_at = att.record.updated_at.unwrap_or(att.record.created_at);
    VaultPropItem::resource(
        ctx,
        &segs,
        container_lock_path(&tree.container.id, &segs[1..]),
        att.display_name.clone(),
        att.content_type.to_owned(),
        u64::try_from(att.record.size.max(0)).unwrap_or(0),
        att.etag.clone(),
        (att.record.created_at, updated_at),
    )
}

fn append_scratch_children(
    ctx: &VaultContext,
    parent_segs: &[String],
    container_id: Option<&str>,
    out: &mut Vec<VaultPropItem>,
) -> Result<(), DavReject> {
    let parent_path = parent_segs.join("/");
    for (name, entry) in ctx
        .vault
        .runtime()
        .list_scratch_children(ctx.scratch_key(&parent_path))
    {
        let mut segs = parent_segs.to_vec();
        segs.push(name.clone());
        out.push(scratch_prop_item(ctx, &segs, container_id, &name, &entry)?);
    }
    Ok(())
}

fn scratch_prop_item(
    ctx: &VaultContext,
    segs: &[String],
    container_id: Option<&str>,
    name: &str,
    entry: &ScratchEntry,
) -> Result<VaultPropItem, DavReject> {
    let lock_path = match container_id {
        Some(cid) => container_lock_path(cid, segs.get(1..).unwrap_or(&[])),
        None => root_scratch_lock_path(&segs.join("/")),
    };
    match &entry.kind {
        ScratchKind::Collection => VaultPropItem::collection(
            ctx,
            segs,
            lock_path,
            name.to_owned(),
            entry.created_at,
            entry.updated_at,
        ),
        ScratchKind::Resource { bytes, etag } => VaultPropItem::resource(
            ctx,
            segs,
            lock_path,
            name.to_owned(),
            "application/octet-stream".to_owned(),
            u64::try_from(bytes.len()).unwrap_or(u64::MAX),
            etag.clone(),
            (entry.created_at, entry.updated_at),
        ),
    }
}
