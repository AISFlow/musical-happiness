//! Application-layer WebDAV engine logic: device token verification/management, root
//! resolution, authorization, storage quota calculation, and post-commit blob cleanup.

pub(crate) mod library_sync;
mod locks;
mod tokens;
mod types;

use std::collections::BTreeMap;

use fvoci_model::dav::{DavNode, DavProp, DavWriteGuard};
use fvoci_model::{OrgKind, WorkspaceRole};
use fvoci_store::StoreError;
use fvoci_store::dav::{CopyDavParams, DavPropOp, MoveDavParams, PutEmptyDav};
use fvoci_webdav::{Depth, Overwrite};

pub(crate) use self::locks::{DavCreateLock, DavLockAt, DavLockGrant};
pub use self::tokens::VerifiedDavToken;
pub(crate) use self::types::{
    DavDeadPropOp, DavEmptyResource, DavLiveUpdate, DavProppatchOutcome, DavPutResult,
    DavTransferOutcome, DavTransferParams, DavWriteError, DisplayNameChange,
};
use super::App;
use crate::error::AppError;

/// Resolved WebDAV root and permission level for an authenticated request.
#[derive(Debug, Clone)]
pub(crate) struct DavRootAccess {
    /// Root collection node in `dav_nodes`.
    pub(crate) root: DavNode,
    /// `true` if the caller may mutate resources under this root (`false` for workspace guests).
    pub(crate) can_write: bool,
    /// Whose locks the caller may end or refresh besides their own.
    pub(crate) lock_override: LockOverride,
}

/// Whose WebDAV locks a caller may end (`UNLOCK`) or refresh besides their own (RFC 4918
/// §6.4: a server may let a privileged principal do so).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LockOverride {
    /// Their own alone.
    None,
    /// Every lock of the root: an administrator of its workspace.
    Any,
}

/// Organization quota snapshot for RFC 4331 (`quota-used-bytes` / `quota-available-bytes`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DavQuota {
    /// Logical bytes currently used across the organization.
    pub(crate) used_bytes: u64,
    /// Remaining bytes available under the organization's cap, or `None` if unlimited.
    pub(crate) available_bytes: Option<u64>,
}

/// Resolved path target along with its ancestor chain (root first, excluding target).
#[derive(Debug, Clone)]
pub(crate) struct ResolvedDavNode {
    /// Target node if it exists.
    pub(crate) node: Option<DavNode>,
    /// Parent collection if the parent path exists and is a collection.
    pub(crate) parent: Option<DavNode>,
    /// Strict ancestor node IDs from root down to `parent` (inclusive).
    pub(crate) ancestor_ids: Vec<String>,
}

impl App {
    /// Authorizes access to `/dav/personal/…` for `verified` and ensures the member's
    /// private root collection exists in `verified.app`'s organization.
    ///
    /// # Errors
    ///
    /// Returns `403` when the token is pinned to a specific workspace, or store errors.
    pub(crate) async fn resolve_personal_dav_root(
        &self,
        verified: &VerifiedDavToken,
    ) -> Result<DavRootAccess, AppError> {
        if verified.workspace_id.is_some() {
            return Err(AppError::forbidden(
                "this WebDAV token is restricted to a single workspace",
            ));
        }
        let root = verified
            .app
            .store()
            .ensure_personal_root(&verified.user_id)
            .await?;
        Ok(DavRootAccess {
            root,
            can_write: verified.access.allows_write(),
            lock_override: LockOverride::None,
        })
    }

    /// Authorizes access to `/dav/w/{workspace_id}/…` for `verified` inside `verified.org_id`
    /// and ensures the workspace's root collection exists.
    ///
    /// # Errors
    ///
    /// Returns `403` if pinned to another workspace, `404` if workspace is absent, in the
    /// trash or not in `verified.org_id`, or the user is no member of it or a guest, or
    /// store errors.
    pub(crate) async fn resolve_workspace_dav_root(
        &self,
        verified: &VerifiedDavToken,
        workspace_id: &str,
    ) -> Result<DavRootAccess, AppError> {
        let role = dav_member_role(verified, workspace_id).await?;
        let root = verified
            .app
            .store()
            .ensure_workspace_root(workspace_id, &verified.user_id)
            .await?;
        Ok(DavRootAccess {
            root,
            can_write: verified.access.allows_write(),
            lock_override: if role == WorkspaceRole::Admin {
                LockOverride::Any
            } else {
                LockOverride::None
            },
        })
    }

    /// Resolves `segments` beneath `root`, returning the target node (if present), its
    /// parent collection (if present), and the ancestor ID chain from `root` to parent.
    ///
    /// # Errors
    ///
    /// Returns store errors on DB failure.
    pub(crate) async fn resolve_dav_path(
        &self,
        root: &DavNode,
        segments: &[String],
    ) -> Result<ResolvedDavNode, AppError> {
        let seg_refs: Vec<&str> = segments.iter().map(String::as_str).collect();
        let lookup = self.store().resolve_dav_path(&root.id, &seg_refs).await?;
        let ancestor_ids: Vec<String> = lookup.ancestors.iter().map(|n| n.id.clone()).collect();
        let parent = if lookup.missing_parent {
            None
        } else {
            lookup.ancestors.last().cloned()
        };
        Ok(ResolvedDavNode {
            node: lookup.target,
            parent,
            ancestor_ids,
        })
    }

    /// Computes RFC 4331 `quota-used-bytes` and optional `quota-available-bytes` (omitted
    /// when the organization has no finite storage ceiling).
    ///
    /// # Errors
    ///
    /// Returns store errors on failure.
    pub(crate) async fn dav_quota(&self) -> Result<DavQuota, AppError> {
        let counters = self.store().org_storage_counters().await?;
        let used_bytes = u64::try_from(counters.used_bytes.max(0)).unwrap_or(0);
        let plan = self.entitlements().await?;
        let server_cap = self.config().max_org_storage_bytes;
        let effective_cap = match plan.max_storage_bytes {
            fvoci_model::Limit::AtMost(plan_bytes) if server_cap > 0 => {
                Some(plan_bytes.min(server_cap))
            }
            fvoci_model::Limit::AtMost(plan_bytes) => Some(plan_bytes),
            fvoci_model::Limit::Unlimited if server_cap > 0 && server_cap < u64::MAX => {
                Some(server_cap)
            }
            fvoci_model::Limit::Unlimited => None,
        };
        let available_bytes = effective_cap.map(|cap| cap.saturating_sub(used_bytes));
        Ok(DavQuota {
            used_bytes,
            available_bytes,
        })
    }

    /// Lists one keyset page of direct children under `parent_id`.
    ///
    /// # Errors
    ///
    /// Returns store errors on failure.
    pub(crate) async fn list_dav_children_page(
        &self,
        parent_id: &str,
        after_name: Option<&str>,
        limit: i64,
    ) -> Result<Vec<DavNode>, AppError> {
        Ok(self
            .store()
            .list_dav_children_page(parent_id, after_name, limit)
            .await?)
    }

    /// Batch-loads stored dead properties for `node_ids`.
    ///
    /// # Errors
    ///
    /// Returns store errors on failure.
    pub(crate) async fn list_dav_props_for_nodes(
        &self,
        node_ids: &[&str],
    ) -> Result<BTreeMap<String, Vec<DavProp>>, AppError> {
        Ok(self.store().list_dav_props_for_nodes(node_ids).await?)
    }

    /// Batch-loads active (unexpired) locks on `node_ids` plus inherited `Depth: infinity`
    /// ancestor locks, grouped by node id.
    ///
    /// # Errors
    ///
    /// Returns store errors on failure.
    pub(crate) async fn list_dav_locks_for_nodes(
        &self,
        ancestor_ids: &[&str],
        node_ids: &[&str],
        now: i64,
    ) -> Result<BTreeMap<String, Vec<fvoci_model::dav::DavLockRecord>>, AppError> {
        let rows = self
            .store()
            .list_active_locks_for_page(ancestor_ids, node_ids, now)
            .await?;
        let mut by_node: BTreeMap<String, Vec<fvoci_model::dav::DavLockRecord>> = BTreeMap::new();
        let mut inherited = Vec::new();
        for lock in rows {
            if node_ids.contains(&lock.node_id.as_str()) {
                by_node
                    .entry(lock.node_id.clone())
                    .or_default()
                    .push(lock.clone());
            }
            if ancestor_ids.contains(&lock.node_id.as_str()) && lock.depth == "infinity" {
                inherited.push(lock);
            }
        }
        if !inherited.is_empty() {
            for &id in node_ids {
                let entry = by_node.entry(id.to_owned()).or_default();
                for lock in &inherited {
                    if !entry.iter().any(|l| l.token == lock.token) {
                        entry.push(lock.clone());
                    }
                }
            }
        }
        Ok(by_node)
    }

    /// Creates a collection (plain or RFC 5689 extended `MKCOL`) atomically with initial
    /// dead properties.
    ///
    /// # Errors
    ///
    /// Returns `405` if already exists, `409` if parent missing, or store errors.
    pub(crate) async fn create_dav_collection(
        &self,
        parent_id: &str,
        name: &str,
        actor_id: &str,
        display_name: Option<&str>,
        initial_props: &[(&str, &str, &str)],
        guard: &DavWriteGuard<'_>,
    ) -> Result<DavNode, DavWriteError> {
        Ok(self
            .store()
            .create_dav_collection(
                parent_id,
                name,
                actor_id,
                display_name,
                initial_props,
                guard,
            )
            .await?)
    }

    /// Creates or replaces a 0-byte WebDAV resource without writing to S3, then deletes
    /// any replaced blob whose `ref_count` dropped to `0`.
    ///
    /// # Errors
    ///
    /// Returns store errors on failure.
    pub(crate) async fn put_dav_empty_resource(
        &self,
        params: DavEmptyResource<'_>,
    ) -> Result<DavPutResult, DavWriteError> {
        let outcome = self
            .store()
            .put_dav_empty_resource(PutEmptyDav {
                parent_id: params.parent_id,
                name: params.name,
                content_type: params.content_type,
                actor_id: params.actor_id,
                mtime: params.mtime,
                reservation: None,
                complete_upload: None,
                guard: params.guard,
            })
            .await?;
        self.remove_zeroed_blobs(&outcome.zeroed_blob_paths).await;
        Ok(DavPutResult::from(outcome))
    }

    /// Atomically applies `PROPPATCH` dead- and live-property changes.
    ///
    /// # Errors
    ///
    /// Returns application/database errors; dead-property ceiling breaches are returned
    /// as [`DavProppatchOutcome::PropsTooLarge`].
    pub(crate) async fn proppatch_dav_node(
        &self,
        node_id: &str,
        ops: &[DavDeadPropOp<'_>],
        live: DavLiveUpdate<'_>,
        guard: &DavWriteGuard<'_>,
    ) -> Result<DavProppatchOutcome, DavWriteError> {
        let store_ops: Vec<DavPropOp<'_>> =
            ops.iter().copied().map(DavDeadPropOp::into_store).collect();
        match self
            .store()
            .proppatch_dav_node(node_id, &store_ops, live.into_store(), guard)
            .await
        {
            Ok(_) => Ok(DavProppatchOutcome::Applied),
            Err(StoreError::DavPropsTooLarge { .. }) => Ok(DavProppatchOutcome::PropsTooLarge),
            Err(err) => Err(err.into()),
        }
    }

    /// Soft-deletes a node and its live subtree into Trash (storage quota and blob
    /// references stay counted until permanently purged).
    ///
    /// # Errors
    ///
    /// Returns store errors on failure.
    pub(crate) async fn delete_dav_node(
        &self,
        node_id: &str,
        deleted_by: &str,
        guard: &DavWriteGuard<'_>,
    ) -> Result<(), DavWriteError> {
        let outcome = self
            .store()
            .delete_dav_node(node_id, deleted_by, guard)
            .await?;
        self.remove_zeroed_blobs(&outcome.zeroed_blob_paths).await;
        Ok(())
    }

    /// Performs an O(1) metadata `COPY`; a replaced destination goes to the Trash.
    ///
    /// # Errors
    ///
    /// Returns `507` on quota exhaustion, `404` on missing source/parent, or store errors.
    pub(crate) async fn copy_dav_subtree(
        &self,
        params: DavTransferParams<'_>,
    ) -> Result<DavTransferOutcome, DavWriteError> {
        let storage_cap = self.file_limits().await?.max_storage_bytes;
        let outcome = self
            .store()
            .copy_dav_subtree(CopyDavParams {
                source_id: params.source_id,
                dest_parent_id: params.dest_parent_id,
                dest_name: params.dest_name,
                actor_id: params.actor_id,
                depth_zero: params.depth == Depth::Zero,
                overwrite: params.overwrite == Overwrite::Allowed,
                storage_cap,
                guard: params.guard,
            })
            .await?;
        Ok(DavTransferOutcome::from(outcome))
    }

    /// Performs an O(1) metadata `MOVE`; a replaced destination goes to the Trash.
    ///
    /// # Errors
    ///
    /// Returns store errors on failure.
    pub(crate) async fn move_dav_subtree(
        &self,
        params: DavTransferParams<'_>,
    ) -> Result<DavTransferOutcome, DavWriteError> {
        let outcome = self
            .store()
            .move_dav_subtree(MoveDavParams {
                source_id: params.source_id,
                dest_parent_id: params.dest_parent_id,
                dest_name: params.dest_name,
                overwrite: params.overwrite == Overwrite::Allowed,
                actor_id: params.actor_id,
                guard: params.guard,
            })
            .await?;
        Ok(DavTransferOutcome::from(outcome))
    }

    /// The node `node_id` of the organization, if it is there.
    ///
    /// # Errors
    ///
    /// Returns store errors on failure.
    pub(crate) async fn dav_node(&self, node_id: &str) -> Result<Option<DavNode>, AppError> {
        Ok(self.store().get_dav_node(node_id).await?)
    }

    /// Opens a stored blob stream for a WebDAV `GET` (non-empty blobs only).
    ///
    /// # Errors
    ///
    /// Returns storage errors mapped to `AppError`.
    pub(crate) async fn open_dav_blob(
        &self,
        blob_id: &str,
        range: Option<std::ops::Range<u64>>,
    ) -> Result<crate::storage::OpenedFile, AppError> {
        let path = fvoci_model::BlobKey::for_id(blob_id);
        Ok(self.files().open(&path, range).await?)
    }

    /// Best-effort deletion of doomed non-blob file objects after commit.
    pub(crate) async fn remove_files(&self, files: &[fvoci_model::FileRecord]) {
        for file in files {
            if file.blob_id.is_none() && !self.remove_doomed_now(&file.path).await {
                tracing::warn!(
                    path = %file.path,
                    "post-commit delete of purged file deferred to sweep"
                );
            }
        }
    }

    /// Best-effort deletion of unreferenced blobs after commit.
    pub(crate) async fn remove_zeroed_blobs(&self, paths: &[String]) {
        for path in paths {
            if !self.remove_doomed_now(path).await {
                tracing::warn!(
                    path,
                    "post-commit delete of unreferenced DAV blob deferred to sweep"
                );
            }
        }
    }

    /// Records shared-organization daily WebDAV activity (never for personal spaces).
    pub(crate) async fn note_dav_activity(&self, org_kind: OrgKind) {
        if org_kind == OrgKind::Shared {
            self.record_webdav_daily_activity().await;
        }
    }
}

/// The role in `workspace_id` of the user `verified` is of: `403` for a token pinned to
/// another workspace, `404` for what is no workspace of theirs. A guest of the workspace
/// sees the boards it was invited to and nothing else of it: for them it is as absent as
/// for one who is no member.
pub(crate) async fn dav_member_role(
    verified: &VerifiedDavToken,
    workspace_id: &str,
) -> Result<WorkspaceRole, AppError> {
    if let Some(pinned) = verified.workspace_id.as_deref()
        && pinned != workspace_id
    {
        return Err(AppError::forbidden(
            "this WebDAV token is restricted to a different workspace",
        ));
    }
    if !fvoci_model::is_id(workspace_id) {
        return Err(AppError::not_found("workspace"));
    }
    let Some(role_text) = verified
        .app
        .store()
        .dav_workspace_member_role(workspace_id, &verified.user_id)
        .await?
    else {
        return Err(AppError::not_found("workspace"));
    };
    let role: WorkspaceRole = role_text
        .parse()
        .map_err(|_| AppError::internal("unknown workspace member role"))?;
    if role == WorkspaceRole::Guest {
        return Err(AppError::not_found("workspace"));
    }
    Ok(role)
}
