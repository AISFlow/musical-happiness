//! What a `/dav/vault/**` request's paths are locked under, and by which path the caller
//! sees a lock ([`LockPath`] has the rule).

use std::collections::HashMap;
use std::time::Instant;

use axum::response::IntoResponse;
use fvoci_model::dav::DavNodeKind;
use fvoci_webdav::Href;

use super::VaultContext;
use crate::api::dav::{DavReject, reject};
use crate::app::dav_vault::CollabFlush;
use crate::app::dav_vault::lock_path::{CONTAINER_PREFIX, LockPath, is_root_metadata};
use crate::app::dav_vault::tree::VaultContainerEntry;

impl VaultContext {
    /// The container `segments` lie in, by the name the caller sees it under: `None` for
    /// the root, for root-level dot metadata, and for a name no container has.
    pub(super) async fn container_of(
        &self,
        segments: &[String],
    ) -> Result<Option<VaultContainerEntry>, DavReject> {
        match segments.first() {
            Some(folder) if !is_root_metadata(segments) => self
                .vault
                .find_container(folder)
                .await
                .map_err(|e| reject(e.into_response())),
            _ => Ok(None),
        }
    }

    /// The lock key of `segments` for a request that has not loaded their container. That
    /// is done here only for a path the caller's own `PUT` gave a note, whose key is that
    /// of the path it is listed at.
    pub(super) async fn resolve_lock_path(
        &self,
        segments: &[String],
    ) -> Result<LockPath, DavReject> {
        let Some(entry) = self.container_of(segments).await? else {
            return Ok(LockPath::resolve(segments, None));
        };
        let rest = &segments[1..];
        if !self.vault.is_put_alias(&entry.container.id, rest) {
            return Ok(LockPath::resolve(segments, Some(&entry)));
        }
        let tree = self
            .vault
            .load_container_tree(entry, CollabFlush::Skip)
            .await
            .map_err(|e| reject(e.into_response()))?;
        Ok(self.vault.lock_path_of(&tree, rest))
    }

    /// Lets the request's own path name its target until `lock_ends`, if that is by an
    /// alias, which would end sooner than the lock: the holder refreshes the lock and gives
    /// it back by the path they took it at.
    pub(super) fn keep_alias(&self, target: &LockPath, lock_ends: Instant) {
        if let LockPath::Container { id, rest } = target
            && let Some(named) = self.segments.get(1..)
            && named != rest
        {
            self.vault.keep_put_alias(id, named, lock_ends);
        }
    }

    /// Puts the caller's lock on a note that is gone from `listed` back on the path the
    /// request named it by, which means that note no more: the holder still gives it back.
    pub(super) fn return_lock(&self, listed: &LockPath) {
        if let LockPath::Container { id, .. } = listed
            && let Some(named) = self.segments.get(1..)
        {
            let named = LockPath::inside(id, named);
            self.vault.move_lock(listed, &named);
        }
    }

    /// The `<D:href>` of a lock's key, as the caller sees it; `None` for a container that
    /// is not among `containers` (folder names by identifier).
    pub(super) fn href_for_lock_key_with(
        &self,
        key: &str,
        kind: DavNodeKind,
        containers: &HashMap<String, String>,
    ) -> Result<Option<Href>, DavReject> {
        let segments: Vec<String> = match LockPath::from_key(key) {
            None => return Ok(None),
            Some(LockPath::Root) => Vec::new(),
            Some(LockPath::Unowned(path)) => path.split('/').map(str::to_owned).collect(),
            Some(LockPath::Container { id, rest }) => {
                let Some(folder_name) = containers.get(&id) else {
                    return Ok(None);
                };
                std::iter::once(folder_name.clone()).chain(rest).collect()
            }
        };
        self.href(&segments, kind).map(Some)
    }

    /// [`Self::href_for_lock_key_with`] among all the containers the caller sees, which are
    /// asked for only when the key is inside one.
    pub(super) async fn href_for_lock_key(
        &self,
        key: &str,
        kind: DavNodeKind,
    ) -> Result<Option<Href>, DavReject> {
        let containers = if key.starts_with(CONTAINER_PREFIX) {
            self.vault
                .list_containers()
                .await
                .map_err(|e| reject(e.into_response()))?
                .into_iter()
                .map(|c| (c.container.id, c.folder_name))
                .collect()
        } else {
            HashMap::new()
        };
        self.href_for_lock_key_with(key, kind, &containers)
    }

    /// The `<D:href>` a `423 Locked` names for a lock's key: the request's own target if the
    /// caller no longer sees the container.
    pub(super) async fn lock_error_href(
        &self,
        key: &str,
        kind: DavNodeKind,
    ) -> Result<Href, DavReject> {
        match self.href_for_lock_key(key, kind).await? {
            Some(href) => Ok(href),
            None => self.href(&self.segments, kind),
        }
    }
}
