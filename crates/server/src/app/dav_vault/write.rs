//! `MKCOL` and live `.md` note `PUT` operations for `/dav/vault/**`.

use fvoci_model::{
    Container, ContainerKind, ContainerVisibility, JsonMap, NewPage, NewUnit, UnitKind,
};

use super::VaultWorkspace;
use super::parse::{ParsedMarkdown, parse_markdown, strip_md_ext, title_from_filename};
use super::tree::{CollabFlush, ContainerTree, VaultContainerEntry, VaultNoteEntry};
pub(crate) use super::write_attachments::{AttachmentLockCheck, AttachmentPutError};
use super::write_items::{
    upsert_board_card, upsert_course_unit, upsert_journal_entry, upsert_trip_note, upsert_wiki_note,
};
use crate::app::body_markdown::ATTACHMENTS_FOLDER;
use crate::app::export_markdown::names::name_of;
use crate::error::{AppError, ErrorKind};
use crate::permissions::ContainerPermission;

/// Whether the HTTP request carried an `ETag` precondition (`If-Match` or tagged/untagged
/// `If` entity-tag check) so a stale-version `409` maps to `412 Precondition Failed`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum PreconditionMode {
    #[default]
    Unconditional,
    Conditional,
}

/// Optional parameters governing a live `.md` note `PUT` / `COPY` / cross-container write.
#[derive(Debug, Default)]
pub(crate) struct PutNoteOptions {
    pub(crate) precondition: PreconditionMode,
    pub(crate) board_properties: Option<JsonMap>,
    /// Explicit destination title override (used by `COPY` and cross-container transfers so
    /// source front matter `title:` never renames the destination file).
    pub(crate) title_override: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PutEffect {
    Created,
    Updated,
}

/// Outcome of a vault `PUT` operation (note or attachment).
#[derive(Debug, Clone)]
pub(crate) struct VaultPutOutcome {
    /// `true` when a new item was created (`201 Created`), `false` when updated (`204`).
    pub(crate) created: bool,
    /// Unquoted strong entity tag of the resulting resource.
    pub(crate) etag: String,
    /// Identifier of the written block or file record (for rollback on failed cross-MOVE).
    pub(crate) block_id: String,
}

/// Outcome of creating a subcollection via `MKCOL`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MkcolError {
    /// Target already exists (`405 Method Not Allowed`).
    AlreadyExists,
    /// Missing parent collection (`409 Conflict`).
    MissingParent,
    /// Container kind or target path forbids creating collections (`403 Forbidden`).
    Forbidden,
    /// Empty-Wiki-folder marker capacity exhausted (`507 Insufficient Storage`).
    StorageFull,
    /// Underlying application error.
    App,
}

impl VaultWorkspace {
    /// Creates a new `Wiki` container at the vault root (`MKCOL /<Title>`).
    ///
    /// # Errors
    ///
    /// Returns `400` if empty or if sanitized projection differs from `folder_name`, `403`
    /// on read-only tokens, `409` on name conflict (mapped to `405` by caller), or store errors.
    pub(crate) async fn mkcol_container(
        &self,
        folder_name: &str,
    ) -> Result<VaultContainerEntry, AppError> {
        self.require_write()?;
        let title = folder_name.trim();
        if title.is_empty() {
            return Err(AppError::bad_request("container title cannot be empty"));
        }
        let projected = name_of(title, "wiki");
        if projected != folder_name {
            return Err(AppError::bad_request(
                "container folder name contains characters that cannot be preserved verbatim",
            ));
        }
        let existing = self.list_containers().await?;
        if existing.iter().any(|e| {
            e.folder_name.eq_ignore_ascii_case(folder_name)
                || e.folder_name.eq_ignore_ascii_case(&projected)
        }) {
            return Err(AppError::conflict("container folder already exists"));
        }
        let container = Container {
            workspace_id: self.workspace_id.clone(),
            kind: ContainerKind::Wiki,
            title: title.to_owned(),
            visibility: ContainerVisibility::Private,
            ..Container::default()
        };
        let created = self
            .app
            .create_container_with_admin(container, &self.user_id)
            .await?;
        Ok(VaultContainerEntry {
            container: created,
            folder_name: projected,
        })
    }

    /// Creates a subfolder inside `tree` (`MKCOL`):
    /// - `Wiki`: exposes or creates a page directory under an existing parent.
    /// - `Course`: creates a top-level chapter (depth 1 only).
    /// - `Trip` / `Journal` / `Board`: refused (`Forbidden`).
    ///
    /// # Errors
    ///
    /// Returns `(MkcolError, Option<AppError>)` so the HTTP handler maps RFC 4918 statuses.
    pub(crate) async fn mkcol_in_container(
        &self,
        tree: &ContainerTree,
        rel_segments: &[String],
    ) -> Result<(), (MkcolError, Option<AppError>)> {
        if !self.can_write {
            return Err((MkcolError::Forbidden, None));
        }
        let Some((leaf, parent_rel)) = rel_segments.split_last() else {
            return Err((MkcolError::AlreadyExists, None));
        };
        if leaf.eq_ignore_ascii_case(ATTACHMENTS_FOLDER)
            || parent_rel
                .first()
                .is_some_and(|s| s.eq_ignore_ascii_case(ATTACHMENTS_FOLDER))
        {
            return Err((MkcolError::AlreadyExists, None));
        }
        if tree.find_folder(rel_segments).is_some()
            || tree
                .find_note(
                    rel_segments,
                    self.runtime(),
                    &self.org_id,
                    &self.workspace_id,
                    &self.user_id,
                )
                .is_some()
        {
            return Err((MkcolError::AlreadyExists, None));
        }
        let on = self
            .app
            .reach(&self.user_id, &tree.container.id)
            .await
            .map_err(|e| (MkcolError::App, Some(e)))?;
        if on
            .require(ContainerPermission::ManageCards, "access denied")
            .is_err()
        {
            return Err((MkcolError::Forbidden, None));
        }
        match tree.container.kind {
            ContainerKind::Wiki => self.mkcol_wiki(&on, tree, parent_rel, leaf).await,
            ContainerKind::Course => self.mkcol_course(&on, parent_rel, leaf).await,
            ContainerKind::Trip
            | ContainerKind::Journal
            | ContainerKind::Board
            | ContainerKind::Diary => Err((MkcolError::Forbidden, None)),
        }
    }

    async fn mkcol_wiki(
        &self,
        on: &crate::app::Reached,
        tree: &ContainerTree,
        parent_rel: &[String],
        leaf: &str,
    ) -> Result<(), (MkcolError, Option<AppError>)> {
        let Some(parent_id) = tree.parent_id_for_folder(parent_rel) else {
            return Err((MkcolError::MissingParent, None));
        };
        let mut sibling_note = parent_rel.to_vec();
        sibling_note.push(format!("{leaf}.md"));
        if let Some(existing_page) = tree.find_note(
            &sibling_note,
            self.runtime(),
            &self.org_id,
            &self.workspace_id,
            &self.user_id,
        ) {
            return self
                .runtime()
                .mark_empty_wiki_dir(
                    &self.org_id,
                    &self.workspace_id,
                    &self.user_id,
                    &existing_page.block.id,
                )
                .map_err(|_| (MkcolError::StorageFull, None));
        }
        if !self.runtime().has_empty_wiki_dir_room(
            &self.org_id,
            &self.workspace_id,
            &self.user_id,
            "",
        ) {
            return Err((MkcolError::StorageFull, None));
        }
        let new_page = NewPage {
            title: leaf.to_owned(),
            icon: String::new(),
            parent_id,
            after: None,
        };
        let created = self
            .app
            .create_page(on, &new_page)
            .await
            .map_err(|e| (MkcolError::App, Some(e)))?;
        if self
            .runtime()
            .mark_empty_wiki_dir(&self.org_id, &self.workspace_id, &self.user_id, &created.id)
            .is_err()
        {
            if let Ok(block) = self.app.page_of(&tree.container.id, &created.id).await
                && let Err(err) = self.app.delete_page(on, &block).await
            {
                tracing::warn!(
                    page_id = %created.id,
                    error = %err,
                    "failed to roll back newly created MKCOL wiki page after marker cap hit"
                );
            }
            return Err((MkcolError::StorageFull, None));
        }
        Ok(())
    }

    async fn mkcol_course(
        &self,
        on: &crate::app::Reached,
        parent_rel: &[String],
        leaf: &str,
    ) -> Result<(), (MkcolError, Option<AppError>)> {
        if !parent_rel.is_empty() {
            return Err((MkcolError::Forbidden, None));
        }
        let new_chapter = NewUnit {
            kind: UnitKind::Chapter,
            title: leaf.to_owned(),
            ..NewUnit::default()
        };
        self.app
            .create_unit(on, &new_chapter)
            .await
            .map_err(|e| (MkcolError::App, Some(e)))?;
        Ok(())
    }

    /// Creates or overwrites a `.md` note inside `tree` and returns the exact strong `ETag`
    /// of the freshly rendered UTF-8 Markdown bytes.
    ///
    /// # Errors
    ///
    /// Returns `403` on read-only/unpermitted writes, `409` on missing parent or complex
    /// blocks, `412` on stale concurrent write when `precondition == Conditional`,
    /// `400`/`413` on invalid or oversized Markdown/front matter, `507` on alias cap, or store errors.
    pub(crate) async fn put_markdown_note(
        &self,
        tree: &ContainerTree,
        rel_segments: &[String],
        existing: Option<&VaultNoteEntry>,
        raw_markdown: &str,
        options: PutNoteOptions,
    ) -> Result<VaultPutOutcome, AppError> {
        self.require_write()?;
        let (file_name, parent_rel) = rel_segments
            .split_last()
            .ok_or_else(|| AppError::bad_request("missing note filename"))?;
        let parent_id = tree
            .parent_id_for_folder(parent_rel)
            .ok_or_else(|| AppError::conflict("parent collection does not exist"))?;
        let on = self.app.reach(&self.user_id, &tree.container.id).await?;
        on.require(
            ContainerPermission::ManageCards,
            "access denied to write vault note",
        )?;
        let mut parsed = parse_markdown(tree.container.kind, raw_markdown)?;
        if let Some(title) = options.title_override {
            parsed.title = Some(title);
        }
        let rel_joined = rel_segments.join("/");
        if !is_guaranteed_canonical(tree, rel_segments, existing, &parsed)
            && !self.runtime().has_put_alias_room(
                &self.org_id,
                &self.workspace_id,
                &tree.container.id,
                &self.user_id,
                &rel_joined,
            )
        {
            return Err(AppError::of_kind(
                ErrorKind::InsufficientStorage,
                "vault path alias capacity reached",
            ));
        }
        let effect = if existing.is_none() {
            PutEffect::Created
        } else {
            PutEffect::Updated
        };
        let block_id = self
            .dispatch_upsert_note(
                &on,
                tree,
                existing,
                parent_id,
                file_name,
                parsed,
                options.board_properties,
            )
            .await
            .map_err(|err| map_stale_conflict(err, options.precondition))?;
        self.finalize_put_note(tree, rel_segments, &rel_joined, effect, block_id)
            .await
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "internal per-kind upsert dispatch"
    )]
    async fn dispatch_upsert_note(
        &self,
        on: &crate::app::Reached,
        tree: &ContainerTree,
        existing: Option<&VaultNoteEntry>,
        parent_id: String,
        file_name: &str,
        parsed: ParsedMarkdown,
        board_properties: Option<JsonMap>,
    ) -> Result<String, AppError> {
        match tree.container.kind {
            ContainerKind::Wiki => {
                upsert_wiki_note(self, on, tree, existing, parent_id, file_name, parsed).await
            }
            ContainerKind::Trip => upsert_trip_note(self, tree, existing, file_name, parsed).await,
            ContainerKind::Journal => {
                upsert_journal_entry(self, on, tree, existing, file_name, parsed).await
            }
            ContainerKind::Board => {
                upsert_board_card(
                    self,
                    on,
                    tree,
                    existing,
                    file_name,
                    parsed,
                    board_properties,
                )
                .await
            }
            ContainerKind::Course => {
                upsert_course_unit(self, on, tree, existing, parent_id, file_name, parsed).await
            }
            ContainerKind::Diary => Err(AppError::not_found("board")),
        }
    }

    async fn finalize_put_note(
        &self,
        tree: &ContainerTree,
        rel_segments: &[String],
        rel_joined: &str,
        effect: PutEffect,
        block_id: String,
    ) -> Result<VaultPutOutcome, AppError> {
        let entry = VaultContainerEntry {
            container: tree.container.clone(),
            folder_name: tree.folder_name.clone(),
        };
        let refreshed = self.load_container_tree(entry, CollabFlush::Skip).await?;
        let note = refreshed
            .notes
            .iter()
            .find(|n| n.block.id == block_id)
            .ok_or_else(|| AppError::internal("written vault note not found on reload"))?;
        if note.rel_path != rel_segments
            && self
                .runtime()
                .record_put_alias(
                    &self.org_id,
                    &self.workspace_id,
                    &tree.container.id,
                    &self.user_id,
                    rel_joined,
                    &block_id,
                )
                .is_err()
        {
            return Err(AppError::of_kind(
                ErrorKind::InsufficientStorage,
                "vault path alias capacity reached",
            ));
        }
        let render_ctx = self.prepare_render_context(&refreshed, &[note]).await?;
        let rendered = self.render_note(&refreshed, note, &render_ctx);
        Ok(VaultPutOutcome {
            created: effect == PutEffect::Created,
            etag: rendered.etag,
            block_id,
        })
    }

    pub(super) fn require_write(&self) -> Result<(), AppError> {
        if self.can_write {
            Ok(())
        } else {
            Err(AppError::forbidden("WebDAV token is read-only"))
        }
    }
}

fn map_stale_conflict(err: AppError, precondition: PreconditionMode) -> AppError {
    if precondition == PreconditionMode::Conditional
        && err.kind() == ErrorKind::Conflict
        && err.reason().is_none()
    {
        AppError::precondition_failed("resource changed since precondition check")
    } else {
        err
    }
}

/// Whether `rel_segments` is guaranteed to equal the reloaded canonical path without needing
/// a short-lived `PUT` path alias.
fn is_guaranteed_canonical(
    tree: &ContainerTree,
    rel_segments: &[String],
    existing: Option<&VaultNoteEntry>,
    parsed: &ParsedMarkdown,
) -> bool {
    let Some((file_name, parent_rel)) = rel_segments.split_last() else {
        return false;
    };
    if let Some(note) = existing {
        if note.rel_path != rel_segments {
            return false;
        }
        let title_unchanged = parsed
            .title
            .as_deref()
            .is_none_or(|t| t == note.block.title);
        return match tree.container.kind {
            ContainerKind::Wiki | ContainerKind::Course | ContainerKind::Board => title_unchanged,
            ContainerKind::Trip => {
                title_unchanged
                    && parsed.trip_section.is_none()
                    && matches!(parsed.trip_day_date, fvoci_model::FieldChange::Keep)
            }
            ContainerKind::Journal => title_unchanged && parsed.journal_recorded_at.is_none(),
            ContainerKind::Diary => false,
        };
    }
    if !matches!(
        tree.container.kind,
        ContainerKind::Wiki | ContainerKind::Course
    ) {
        return false;
    }
    let fallback = if tree.container.kind == ContainerKind::Course {
        "unit"
    } else {
        "page"
    };
    let effective_title = parsed
        .title
        .clone()
        .unwrap_or_else(|| title_from_filename(tree.container.kind, file_name, None));
    let stem = name_of(&effective_title, fallback);
    if strip_md_ext(file_name) != stem || file_name != &format!("{stem}.md") {
        return false;
    }
    if parent_rel.is_empty() && file_name.eq_ignore_ascii_case("attachments.md") {
        return false;
    }
    let (sibling_folders, sibling_notes) = tree.direct_children(parent_rel);
    !sibling_notes
        .iter()
        .any(|n| n.name.eq_ignore_ascii_case(file_name))
        && !sibling_folders
            .iter()
            .any(|f| f.name.eq_ignore_ascii_case(&stem))
}
