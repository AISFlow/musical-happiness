//! Two-way WebDAV Markdown Vault application layer (`/dav/vault/personal/…` and
//! `/dav/vault/w/{workspaceId}/…`).
//!
//! Projects accessible non-`Diary` containers (`Wiki`, `Trip`, `Journal`, `Board`,
//! `Course`) as live read-write UTF-8 Markdown files and `attachments/` subcollections
//! while enforcing 5-layer Diary isolation (`VAULT_KINDS`) at the [`App`] scope.

mod aliases;
mod copy;
mod destination;
pub(crate) mod lock_path;
pub(crate) mod locks_scratch;
pub(crate) mod mkcol;
mod mutate;
pub(crate) mod parse;
mod project;
pub(crate) mod render;
pub(crate) mod scratch;
mod scratch_transfer;
#[cfg(test)]
mod tests_aliases;
#[cfg(test)]
mod tests_r2;
pub(crate) mod tree;
mod wikilinks;
pub(crate) mod write;
mod write_attachments;
mod write_items;

use fvoci_model::{ContainerKinds, FileRecord, OrgKind, WorkspaceRole};
use sha2::{Digest as _, Sha256};

pub(crate) use self::copy::compatible_board_properties;
pub(crate) use self::destination::NoteDestination;
pub(crate) use self::locks_scratch::{
    AcquireLockError, DEFAULT_VAULT_LOCK_TTL, LockAuthError, LockSpec, LockVisibility,
    MAX_VAULT_LOCK_TTL, ScratchKey, VaultKey, VaultLock, VaultRuntime, WriteLockScope,
};
pub(crate) use self::scratch::{
    EtagMatchSpec, ExpectedGeneration, ScratchClass, ScratchEntry, ScratchError, ScratchKind,
    ScratchPutGuard, classify_scratch,
};
pub(crate) use self::scratch_transfer::{ScratchTransfer, TransferKind};
pub(crate) use self::tree::CollabFlush;
pub(crate) use self::write::PreconditionMode;
use super::App;
use super::body_markdown::MarkdownReader;
use super::dav::{VerifiedDavToken, dav_member_role};
pub(crate) use crate::app::body_markdown::{ATTACHMENTS_FOLDER, ensure_no_complex_blocks};
use crate::error::AppError;

/// The five container kinds exposed in `/dav/vault/**`: `ContainerKind::Diary` is strictly
/// excluded at the [`App`] scope.
pub(crate) const VAULT_KINDS: ContainerKinds = ContainerKinds::WIKIS
    .union(ContainerKinds::JOURNALS)
    .union(ContainerKinds::TRIPS)
    .union(ContainerKinds::BOARDS)
    .union(ContainerKinds::COURSES);

/// Authorized workspace handle for a `/dav/vault/**` request, capped to [`VAULT_KINDS`].
#[derive(Debug, Clone)]
pub(crate) struct VaultWorkspace {
    /// Organization-scoped, workspace-narrowed, Diary-excluded [`App`] handle.
    pub(crate) app: App,
    /// Owning organization UUID.
    pub(crate) org_id: String,
    /// Target workspace UUID.
    pub(crate) workspace_id: String,
    /// Authenticated device-token owner UUID.
    pub(crate) user_id: String,
    /// Non-guest membership role in `workspace_id`.
    pub(crate) role: WorkspaceRole,
    /// Whether the WebDAV token permits write methods.
    pub(crate) can_write: bool,
}

impl VaultWorkspace {
    /// Reader context for rendering Markdown bodies in this workspace.
    #[must_use]
    pub(crate) fn markdown_reader(&self) -> MarkdownReader<'_> {
        MarkdownReader {
            user_id: &self.user_id,
            workspace_id: &self.workspace_id,
            role: self.role,
        }
    }

    /// Process-wide in-memory runtime for vault locks, scratch quarantine, and aliases.
    #[must_use]
    pub(crate) fn runtime(&self) -> &VaultRuntime {
        self.app.dav_vault_runtime()
    }
}

impl App {
    /// Resolves `/dav/vault/personal/…` for `verified`: requires an unpinned token bound
    /// to the user's personal space (`OrgKind::Personal`), then caps the resolved personal
    /// workspace handle to [`VAULT_KINDS`] (excluding `ContainerKind::Diary`).
    ///
    /// # Errors
    ///
    /// Returns `403` when the token is workspace-pinned or belongs to a shared organization,
    /// `404` if no personal workspace exists, or store errors.
    pub(crate) async fn resolve_personal_vault(
        &self,
        verified: &VerifiedDavToken,
    ) -> Result<VaultWorkspace, AppError> {
        if verified.workspace_id.is_some() || verified.org_kind != OrgKind::Personal {
            return Err(AppError::forbidden(
                "personal WebDAV vault requires an unpinned personal-space token",
            ));
        }
        let workspace = verified
            .app
            .workspaces()
            .await?
            .into_iter()
            .next()
            .ok_or_else(|| AppError::not_found("workspace"))?;
        let role = dav_member_role(verified, &workspace.id).await?;
        let app = verified
            .app
            .in_workspace(&workspace.id)
            .capped_to(VAULT_KINDS);
        Ok(VaultWorkspace {
            app,
            org_id: verified.org_id.clone(),
            workspace_id: workspace.id,
            user_id: verified.user_id.clone(),
            role,
            can_write: verified.access.allows_write(),
        })
    }

    /// Resolves `/dav/vault/w/{workspace_id}/…` for `verified`, requiring non-guest
    /// membership and capping the handle to [`VAULT_KINDS`] (excluding `Diary`).
    ///
    /// # Errors
    ///
    /// Returns `403` if pinned to another workspace, `404` if absent/trashed/guest/wrong
    /// org, or store errors.
    pub(crate) async fn resolve_workspace_vault(
        &self,
        verified: &VerifiedDavToken,
        workspace_id: &str,
    ) -> Result<VaultWorkspace, AppError> {
        let role = dav_member_role(verified, workspace_id).await?;
        let app = verified
            .app
            .in_workspace(workspace_id)
            .capped_to(VAULT_KINDS);
        Ok(VaultWorkspace {
            app,
            org_id: verified.org_id.clone(),
            workspace_id: workspace_id.to_owned(),
            user_id: verified.user_id.clone(),
            role,
            can_write: verified.access.allows_write(),
        })
    }
}

/// Computes lowercase hexadecimal SHA-256 of `bytes` for strong WebDAV entity tags.
#[must_use]
pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// Computes a deterministic strong entity tag value for a stored container file record
/// (changes whenever `version`, `path`, or `size` changes).
#[must_use]
pub(crate) fn attachment_etag(record: &FileRecord) -> String {
    let material = format!(
        "{}:{}:{}:{}",
        record.id, record.version, record.path, record.size
    );
    sha256_hex(material.as_bytes())
}

/// Returns `true` if `filename` has an ASCII case-insensitive `.md` extension.
#[must_use]
pub(crate) fn is_markdown_filename(filename: &str) -> bool {
    std::path::Path::new(filename)
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("md"))
}

/// Infers a safe MIME type for a container attachment based on its filename extension.
#[must_use]
pub(crate) fn guess_attachment_content_type(filename: &str) -> &'static str {
    let ext = filename
        .rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase());
    match ext.as_deref() {
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("png") => "image/png",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("svg") => "image/svg+xml",
        Some("pdf") => "application/pdf",
        Some("txt") => "text/plain; charset=utf-8",
        Some("md" | "markdown") => "text/markdown; charset=utf-8",
        Some("json") => "application/json",
        Some("csv") => "text/csv; charset=utf-8",
        Some("zip") => "application/zip",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use fvoci_model::ContainerKind;
    use fvoci_model::dav::DavNodeKind;
    use fvoci_webdav::Depth;

    use super::*;

    #[test]
    fn vault_kinds_exclude_diary_strictly() {
        assert!(!VAULT_KINDS.holds(ContainerKind::Diary));
        assert!(VAULT_KINDS.intersection(ContainerKinds::DIARIES).is_empty());
        for kind in [
            ContainerKind::Wiki,
            ContainerKind::Journal,
            ContainerKind::Trip,
            ContainerKind::Board,
            ContainerKind::Course,
        ] {
            assert!(VAULT_KINDS.holds(kind), "{kind} must be included");
        }
        assert_eq!(
            VAULT_KINDS.union(ContainerKinds::DIARIES),
            ContainerKinds::EVERY
        );
    }

    #[test]
    fn scratch_enforces_global_per_user_cap_and_depth_limit() {
        let rt = VaultRuntime::default();
        let no_guard = ScratchPutGuard::default();
        // Fill User A's global per-user scratch entry cap (64) across two orgs and verify
        // the 65th fails in a third org while User B stays untouched.
        let victim = ScratchKey::new("org-victim", "ws-v", "user-v", ".DS_Store");
        assert!(
            rt.put_scratch(
                victim,
                ScratchClass::Metadata,
                b"keep".to_vec(),
                1,
                &no_guard
            )
            .is_ok()
        );
        for i in 0..64 {
            let org = if i < 32 { "org-a1" } else { "org-a2" };
            let p = format!(".f{i}.tmp");
            let k = ScratchKey::new(org, "ws-a", "user-a", &p);
            assert!(
                rt.put_scratch(k, ScratchClass::AtomicTemp, b"x".to_vec(), 1, &no_guard)
                    .is_ok()
            );
        }
        let over = ScratchKey::new("org-a3", "ws-a", "user-a", ".overflow.tmp");
        assert_eq!(
            rt.put_scratch(over, ScratchClass::AtomicTemp, b"x".to_vec(), 1, &no_guard),
            Err(ScratchError::StorageFull)
        );
        assert!(
            rt.get_scratch(victim).is_some(),
            "another org's active scratch entry must never be evicted"
        );
        // Deep ancestor path exceeding MAX_SCRATCH_DEPTH is rejected before creating ancestors.
        let deep_path = format!(
            ".obsidian/{}",
            (0..20)
                .map(|i| format!("d{i}"))
                .collect::<Vec<_>>()
                .join("/")
        );
        let deep_key = ScratchKey::new("org-victim", "ws-v", "user-v", &deep_path);
        assert_eq!(
            rt.put_scratch(
                deep_key,
                ScratchClass::Metadata,
                b"x".to_vec(),
                1,
                &no_guard
            ),
            Err(ScratchError::StorageFull)
        );
    }

    #[test]
    fn locks_enforce_global_per_user_cap_without_cross_tenant_eviction() {
        let rt = VaultRuntime::default();
        let mk_spec = |owner_user_id| LockSpec {
            owner_user_id,
            kind: DavNodeKind::Resource,
            visibility: LockVisibility::Shared,
            depth: Depth::Zero,
            owner_xml: None,
            ttl: Duration::from_secs(60),
        };
        // Fill User A's global per-user lock cap (64) across two orgs; 65th in a third org fails.
        let v_lock = VaultKey::new("org-victim", "ws-v", "Wiki/A.md");
        assert!(rt.acquire_lock(v_lock, mk_spec("user-v")).is_ok());
        for i in 0..64 {
            let org = if i < 32 { "org-a1" } else { "org-a2" };
            let p = format!("Wiki/N{i}.md");
            let k = VaultKey::new(org, "ws-a", &p);
            assert!(rt.acquire_lock(k, mk_spec("user-a")).is_ok());
        }
        let over_lock = VaultKey::new("org-a3", "ws-a", "Wiki/Overflow.md");
        assert_eq!(
            rt.acquire_lock(over_lock, mk_spec("user-a")).unwrap_err(),
            AcquireLockError::StorageFull
        );
        assert_eq!(
            rt.covering_locks(v_lock, "u1").len(),
            1,
            "another org's unexpired lock must never be evicted"
        );
    }
}
