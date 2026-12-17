//! `MKCOL`, `PUT`, and attachment streaming operations for `/dav/vault/**`.

use std::ops::Range;

use fvoci_model::{
    CleanFilename, Container, ContainerKind, ContainerVisibility, FileRecord, JsonMap, NewPage,
    NewUnit, UnitKind,
};
use fvoci_store::DeleteFileOutcome;
use tokio::io::AsyncRead;

use super::parse::parse_markdown;
use super::tree::{
    CollabFlush, ContainerTree, VaultAttachmentEntry, VaultContainerEntry, VaultNoteEntry,
};
use super::write_items::{
    upsert_board_card, upsert_course_unit, upsert_journal_entry, upsert_trip_note, upsert_wiki_note,
};
use super::{VaultWorkspace, attachment_etag};
use crate::app::body_markdown::ATTACHMENTS_FOLDER;
use crate::app::export_markdown::names::name_of;
use crate::error::{AppError, ErrorKind};
use crate::permissions::ContainerPermission;
use crate::storage::{FileStream, StorageError};

/// Whether the HTTP request carried an `ETag` precondition (`If-Match` or tagged/untagged
/// `If` entity-tag check) so a stale-version `409` maps to `412 Precondition Failed`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PreconditionMode {
    Unconditional,
    Conditional,
}

/// Outcome of a vault `PUT` operation (note or attachment).
#[derive(Debug, Clone)]
pub(crate) struct VaultPutOutcome {
    /// `true` when a new item was created (`201 Created`), `false` when updated (`204`).
    pub(crate) created: bool,
    /// Unquoted strong entity tag of the resulting resource.
    pub(crate) etag: String,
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
    /// Underlying application error.
    App,
}

impl VaultWorkspace {
    /// Opens a byte stream (optional byte range) for a stored container attachment.
    ///
    /// # Errors
    ///
    /// Returns `404` when the blob is missing or a server error on storage failure.
    pub(crate) async fn open_attachment_stream(
        &self,
        record: &FileRecord,
        range: Option<Range<u64>>,
    ) -> Result<FileStream, AppError> {
        self.app
            .files()
            .read(&record.path, range)
            .await
            .map_err(|err| match err {
                StorageError::NotFound(_) => AppError::not_found("file"),
                other => AppError::internal(format_args!("attachment read failed: {other}")),
            })
    }

    /// Creates a new `Wiki` container at the vault root (`MKCOL /<Title>`).
    ///
    /// # Errors
    ///
    /// Returns `403` on read-only tokens, `409` on name conflict (mapped to `405` by caller),
    /// or store errors.
    pub(crate) async fn mkcol_container(
        &self,
        folder_name: &str,
    ) -> Result<VaultContainerEntry, AppError> {
        self.require_write()?;
        let existing = self.list_containers().await?;
        if existing
            .iter()
            .any(|e| e.folder_name.eq_ignore_ascii_case(folder_name))
        {
            return Err(AppError::conflict("container folder already exists"));
        }
        let title = folder_name.trim();
        if title.is_empty() {
            return Err(AppError::bad_request("container title cannot be empty"));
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
        let projected = name_of(&created.title, "wiki");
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
        if tree.find_folder(rel_segments).is_some() {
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
        ) {
            self.runtime().mark_empty_wiki_dir(
                &self.org_id,
                &self.workspace_id,
                &self.user_id,
                &existing_page.block.id,
            );
            return Ok(());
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
        self.runtime().mark_empty_wiki_dir(
            &self.org_id,
            &self.workspace_id,
            &self.user_id,
            &created.id,
        );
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
    /// `400`/`413` on invalid Markdown or missing attachments, or store errors.
    pub(crate) async fn put_markdown_note(
        &self,
        tree: &ContainerTree,
        rel_segments: &[String],
        existing: Option<&VaultNoteEntry>,
        raw_markdown: &str,
        precondition: PreconditionMode,
        board_properties: Option<JsonMap>,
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
        let parsed = parse_markdown(tree.container.kind, raw_markdown);
        let created = existing.is_none();
        let upsert_res = match tree.container.kind {
            ContainerKind::Wiki => {
                upsert_wiki_note(self, &on, tree, existing, parent_id, file_name, parsed).await
            }
            ContainerKind::Trip => upsert_trip_note(self, tree, existing, file_name, parsed).await,
            ContainerKind::Journal => {
                upsert_journal_entry(self, &on, tree, existing, file_name, parsed).await
            }
            ContainerKind::Board => {
                upsert_board_card(
                    self,
                    &on,
                    tree,
                    existing,
                    file_name,
                    parsed,
                    board_properties,
                )
                .await
            }
            ContainerKind::Course => {
                upsert_course_unit(self, &on, tree, existing, parent_id, file_name, parsed).await
            }
            ContainerKind::Diary => return Err(AppError::not_found("board")),
        };
        let block_id = upsert_res.map_err(|err| {
            if precondition == PreconditionMode::Conditional
                && err.kind() == ErrorKind::Conflict
                && err.reason().is_none()
            {
                AppError::precondition_failed("resource changed since precondition check")
            } else {
                err
            }
        })?;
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
        if note.rel_path != rel_segments {
            self.runtime().record_put_alias(
                &self.org_id,
                &self.workspace_id,
                &tree.container.id,
                &self.user_id,
                &rel_segments.join("/"),
                &block_id,
            );
        }
        let render_ctx = self.prepare_render_context(&refreshed, &[note]).await?;
        let rendered = self.render_note(&refreshed, note, &render_ctx);
        Ok(VaultPutOutcome {
            created,
            etag: rendered.etag,
        })
    }

    /// Streams an attachment upload into `tree`'s `attachments/` folder (`O(1)` memory).
    /// If `existing` is `Some`, promotes the upload in-place via `App::add_file_version` so
    /// every `.md` referencing `attachments/<filename>` keeps working seamlessly.
    ///
    /// # Errors
    ///
    /// Returns `400` on invalid/Windows-unsafe filename, `403` on read-only/unpermitted
    /// writes, `413`/`507` on size/quota limits, or store/storage errors.
    pub(crate) async fn put_attachment(
        &self,
        tree: &ContainerTree,
        filename: &str,
        existing: Option<&VaultAttachmentEntry>,
        reader: &mut (dyn AsyncRead + Send + Unpin),
    ) -> Result<VaultPutOutcome, AppError> {
        self.require_write()?;
        let on = self.app.reach(&self.user_id, &tree.container.id).await?;
        on.require(
            ContainerPermission::ManageCards,
            "access denied to upload attachment",
        )?;
        let clean = CleanFilename::parse_exact_segment(filename)
            .map_err(|unfit| AppError::bad_request(format_args!("invalid filename: {unfit}")))?;
        if !clean.is_windows_safe() {
            return Err(AppError::bad_request(
                "attachment filename is not portable across operating systems",
            ));
        }
        let upload_id = self
            .app
            .save_file_by(reader, &tree.container.id, &clean, &self.user_id)
            .await?;
        if let Some(att) = existing {
            let promoted = self
                .app
                .add_file_version(
                    &tree.container.id,
                    &att.record.stored_name,
                    att.record.version,
                    &upload_id,
                    &self.user_id,
                )
                .await;
            if let Err(err) = promoted {
                self.cleanup_orphan_upload(&tree.container.id, &upload_id)
                    .await;
                return Err(err);
            }
            let updated = self
                .app
                .file_record(&tree.container.id, &att.record.stored_name)
                .await?
                .ok_or_else(|| AppError::not_found("file"))?;
            return Ok(VaultPutOutcome {
                created: false,
                etag: attachment_etag(&updated),
            });
        }
        let record = self
            .app
            .file_record(&tree.container.id, &upload_id)
            .await?
            .ok_or_else(|| AppError::internal("uploaded file record missing"))?;
        Ok(VaultPutOutcome {
            created: true,
            etag: attachment_etag(&record),
        })
    }

    async fn cleanup_orphan_upload(&self, container_id: &str, stored_name: &str) {
        match self
            .app
            .store()
            .delete_unreferenced_file(container_id, stored_name)
            .await
        {
            Ok(DeleteFileOutcome::Deleted {
                file,
                zeroed_blob_paths,
            }) => {
                self.app.remove_files(&[*file]).await;
                self.app.remove_zeroed_blobs(&zeroed_blob_paths).await;
            }
            Ok(DeleteFileOutcome::NotFound | DeleteFileOutcome::Referenced) => {}
            Err(err) => {
                tracing::warn!(
                    container_id,
                    stored_name,
                    error = %err,
                    "failed to clean up orphan attachment upload after version promotion error"
                );
            }
        }
    }

    pub(super) fn require_write(&self) -> Result<(), AppError> {
        if self.can_write {
            Ok(())
        } else {
            Err(AppError::forbidden("WebDAV token is read-only"))
        }
    }
}
