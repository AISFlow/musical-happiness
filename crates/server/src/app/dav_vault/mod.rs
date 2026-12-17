//! Two-way WebDAV Markdown Vault application layer (`/dav/vault/personal/…` and
//! `/dav/vault/w/{workspaceId}/…`).
//!
//! Projects accessible non-`Diary` containers (`Wiki`, `Trip`, `Journal`, `Board`,
//! `Course`) as live read-write UTF-8 Markdown files and `attachments/` subcollections
//! while enforcing 5-layer Diary isolation (`VAULT_KINDS`) at the [`App`] scope.

pub(crate) mod locks_scratch;
mod mutate;
pub(crate) mod parse;
mod project;
pub(crate) mod render;
pub(crate) mod scratch;
pub(crate) mod tree;
pub(crate) mod write;
mod write_items;

use fvoci_model::{ContainerKinds, FileRecord, OrgKind, WorkspaceRole};
use sha2::{Digest as _, Sha256};

pub(crate) use self::locks_scratch::{
    DEFAULT_VAULT_LOCK_TTL, LockAuthError, MAX_VAULT_LOCK_TTL, VaultKey, VaultLock, VaultRuntime,
    WriteLockScope,
};
pub(crate) use self::scratch::{
    ScratchClass, ScratchEntry, ScratchError, ScratchKind, classify_scratch,
};
pub(crate) use self::tree::CollabFlush;
use super::App;
use super::body_markdown::MarkdownReader;
use super::dav::{VerifiedDavToken, dav_member_role};
pub(crate) use crate::app::body_markdown::ATTACHMENTS_FOLDER;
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
    use fvoci_model::ContainerKind;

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
}
