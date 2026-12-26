//! The one rule by which a path of the vault becomes the key its write locks are kept
//! under ([`LockPath`]), and by which a key becomes the path the caller sees.
//!
//! Two users may see one container under different folder names, and one name may be two
//! containers', so a lock is kept under the container's identifier. The runtime compares
//! keys as text (`<key>/…` is inside `<key>`), and [`LockPath::key`] spells them.

use std::collections::HashMap;

use axum::response::IntoResponse;
use fvoci_model::dav::DavNodeKind;
use fvoci_webdav::Href;

use super::VaultContext;
use crate::api::dav::{DavReject, reject};
use crate::app::dav_vault::classify_scratch;
use crate::app::dav_vault::tree::VaultContainerEntry;

const CONTAINER_PREFIX: &str = "c:";
const UNOWNED_PREFIX: &str = "s:";

/// What a write lock is kept under, whoever asks and by whatever name they see it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum LockPath {
    /// The root of the vault (key: empty).
    Root,
    /// A path inside no container the caller sees: root-level scratch, or a name that
    /// nothing has yet, such as the target of `MKCOL /New` (key: `s:<path>`).
    Unowned(String),
    /// A container, or with `rest` what is inside it (key: `c:<id>` or `c:<id>/<rest>`).
    Container { id: String, rest: Vec<String> },
}

/// Whether `segments` lie under dot metadata at the root of the vault (`.obsidian/…`),
/// which is the caller's own scratch and is never looked for among the containers.
#[must_use]
pub(super) fn is_root_metadata(segments: &[String]) -> bool {
    segments
        .first()
        .is_some_and(|first| first.starts_with('.') && classify_scratch(&segments[..1]).is_some())
}

impl LockPath {
    /// The key of `segments`, whose first names `container` for the caller, if it names
    /// one: what [`VaultContext::container_of`] finds.
    pub(super) fn resolve(segments: &[String], container: Option<&VaultContainerEntry>) -> Self {
        let Some((_, rest)) = segments.split_first() else {
            return Self::Root;
        };
        match container {
            Some(entry) if !is_root_metadata(segments) => Self::inside(&entry.container.id, rest),
            _ => Self::Unowned(segments.join("/")),
        }
    }

    /// The key of `rest` inside the container `container_id`, or of the container itself.
    pub(super) fn inside(container_id: &str, rest: &[String]) -> Self {
        Self::Container {
            id: container_id.to_owned(),
            rest: rest.to_vec(),
        }
    }

    /// The text the runtime keeps and compares.
    pub(super) fn key(&self) -> String {
        match self {
            Self::Root => String::new(),
            Self::Unowned(path) => format!("{UNOWNED_PREFIX}{path}"),
            Self::Container { id, rest } => std::iter::once(format!("{CONTAINER_PREFIX}{id}"))
                .chain(rest.iter().cloned())
                .collect::<Vec<_>>()
                .join("/"),
        }
    }

    /// The path a key of [`LockPath::key`] was made from; `None` for any other text.
    fn from_key(key: &str) -> Option<Self> {
        if key.is_empty() {
            return Some(Self::Root);
        }
        if let Some(path) = key.strip_prefix(UNOWNED_PREFIX) {
            return Some(Self::Unowned(path.to_owned()));
        }
        let mut parts = key.strip_prefix(CONTAINER_PREFIX)?.split('/');
        Some(Self::Container {
            id: parts.next()?.to_owned(),
            rest: parts.map(str::to_owned).collect(),
        })
    }
}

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

    /// The lock key of `segments` (see [`LockPath::resolve`]).
    pub(super) async fn resolve_lock_path(
        &self,
        segments: &[String],
    ) -> Result<LockPath, DavReject> {
        let container = self.container_of(segments).await?;
        Ok(LockPath::resolve(segments, container.as_ref()))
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

#[cfg(test)]
mod tests {
    use fvoci_model::Container;

    use super::*;

    fn segments(path: &str) -> Vec<String> {
        path.split('/')
            .filter(|segment| !segment.is_empty())
            .map(str::to_owned)
            .collect()
    }

    fn container(id: &str, folder_name: &str) -> VaultContainerEntry {
        VaultContainerEntry {
            container: Container {
                id: id.to_owned(),
                ..Container::default()
            },
            folder_name: folder_name.to_owned(),
        }
    }

    #[test]
    fn a_path_has_one_key_whatever_container_the_caller_found() {
        let wiki = container("w1", "Projects (2)");
        for (path, found, key) in [
            ("", None, ""),
            (".obsidian/app.json", None, "s:.obsidian/app.json"),
            // Dot metadata at the root is scratch even beside a container of its name.
            (".obsidian/app.json", Some(&wiki), "s:.obsidian/app.json"),
            ("draft.tmp", None, "s:draft.tmp"),
            ("New", None, "s:New"),
            ("Projects (2)", Some(&wiki), "c:w1"),
            ("Projects (2)/Guide/A.md", Some(&wiki), "c:w1/Guide/A.md"),
            ("Projects (2)/.A.md.tmp", Some(&wiki), "c:w1/.A.md.tmp"),
        ] {
            let resolved = LockPath::resolve(&segments(path), found);
            assert_eq!(resolved.key(), key, "{path}");
            assert_eq!(LockPath::from_key(key), Some(resolved), "{path} back");
        }
        assert_eq!(LockPath::from_key("Wiki/A.md"), None, "no key of ours");
    }
}
