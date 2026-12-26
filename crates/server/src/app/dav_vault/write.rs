//! Live `.md` note `PUT` operations for `/dav/vault/**`.

use fvoci_model::dav::DavNodeKind;
use fvoci_model::{ContainerKind, JsonMap};

use super::VaultWorkspace;
use super::lock_path::{LockPath, PageHalf};
use super::locks_scratch::{VaultKey, WriteLockScope};
use super::parse::{ParsedMarkdown, parse_markdown, strip_md_ext, title_from_filename};
use super::tree::{CollabFlush, ContainerTree, VaultContainerEntry, VaultNoteEntry};
pub(crate) use super::write_attachments::AttachmentLockCheck;
use super::write_items::{
    upsert_board_card, upsert_course_unit, upsert_journal_entry, upsert_trip_note, upsert_wiki_note,
};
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
pub(crate) struct PutNoteOptions<'a> {
    pub(crate) precondition: PreconditionMode,
    pub(crate) board_properties: Option<JsonMap>,
    /// Explicit destination title override (used by `COPY` and cross-container transfers so
    /// source front matter `title:` never renames the destination file).
    pub(crate) title_override: Option<String>,
    /// The lock tokens the request submits, for a title that renames a Wiki page.
    pub(crate) submitted_tokens: &'a [String],
}

/// Why a vault `PUT` of a note or an attachment was refused.
#[derive(Debug)]
pub(crate) enum VaultPutError {
    /// A write lock the request holds no token of is in the way (`423 Locked`).
    Locked { path: String, kind: DavNodeKind },
    /// Underlying application error.
    App(AppError),
}

impl From<AppError> for VaultPutError {
    fn from(err: AppError) -> Self {
        Self::App(err)
    }
}

/// Outcome of a vault `PUT` operation (note or attachment).
#[derive(Debug, Clone)]
pub(crate) struct VaultPutOutcome {
    /// `true` when a new item was created (`201 Created`), `false` when updated (`204`).
    pub(crate) created: bool,
    /// Unquoted strong entity tag of the resulting resource.
    pub(crate) etag: String,
    /// Identifier of the written block or file record.
    pub(crate) block_id: String,
}

impl VaultWorkspace {
    /// Creates or overwrites a `.md` note inside `tree` and returns the exact strong `ETag`
    /// of the freshly rendered UTF-8 Markdown bytes.
    ///
    /// # Errors
    ///
    /// Returns [`VaultPutError::Locked`] if a new title renames a Wiki page past a write lock,
    /// `403` on read-only/unpermitted writes, `409` on missing parent or complex blocks, or if
    /// that title gives a Wiki page the name of another item,
    /// `412` on stale concurrent write when `precondition == Conditional`, `400`/`413` on
    /// invalid or oversized Markdown/front matter, `507` on alias cap, or store errors.
    pub(crate) async fn put_markdown_note(
        &self,
        tree: &ContainerTree,
        rel_segments: &[String],
        existing: Option<&VaultNoteEntry>,
        raw_markdown: &str,
        options: PutNoteOptions<'_>,
    ) -> Result<VaultPutOutcome, VaultPutError> {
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
            return Err(alias_capacity_reached().into());
        }
        if let Some(note) = existing
            && let Some(title) = &parsed.title
            && *title != note.block.title
        {
            self.check_page_rename(tree, note, title, options.submitted_tokens)?;
        }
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
        Ok(self
            .finalize_put_note(tree, rel_segments, &rel_joined, existing, block_id)
            .await?)
    }

    /// Checks that a `PUT` whose `title` renames the Wiki page `note` may do so. That is a
    /// `MOVE` of its note and its folder to the new name, so no write lock may be in the way
    /// (`423`), nor another item that has the name (`409`).
    fn check_page_rename(
        &self,
        tree: &ContainerTree,
        note: &VaultNoteEntry,
        title: &str,
        submitted_tokens: &[String],
    ) -> Result<(), VaultPutError> {
        let Some((_, parent)) = note.rel_path.split_last() else {
            return Ok(());
        };
        let kind = tree.container.kind;
        let stem = name_of(title, "page");
        let name = format!("{stem}.md");
        let renamed = [parent, std::slice::from_ref(&name)].concat();
        // The name it is listed by may have a number its title has not (`Guide (2).md`).
        let is_kept = renamed == note.rel_path || stem == name_of(&note.block.title, "page");
        if kind != ContainerKind::Wiki || is_kept {
            return Ok(());
        }
        let listed = LockPath::inside(&tree.container.id, &note.rel_path);
        let renamed = LockPath::inside(&tree.container.id, &renamed);
        let folders = [&listed, &renamed]
            .into_iter()
            .filter_map(|path| path.other_half(kind, PageHalf::Note));
        for path in folders.chain([renamed.clone()]) {
            self.runtime()
                .check_write_locks(
                    VaultKey::new(&self.org_id, &self.workspace_id, &path.key()),
                    &self.user_id,
                    WriteLockScope::SubtreeAndParent,
                    submitted_tokens,
                )
                .map_err(|(path, kind)| VaultPutError::Locked { path, kind })?;
        }
        let page = [note.block.id.as_str()];
        self.check_name_is_free(tree, (parent, &name), PageHalf::Note, &page)?;
        Ok(())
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
        existing: Option<&VaultNoteEntry>,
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
        // The caller's lock is on the path the note was at, or was to be at. It goes along
        // to the path the note is listed at now, which is where others meet it.
        let cid = &tree.container.id;
        let was_at = existing.map_or(rel_segments, |n| &n.rel_path);
        let lock_ends = self.move_lock(
            &LockPath::inside(cid, was_at),
            &LockPath::inside(cid, &note.rel_path),
        );
        if note.rel_path != rel_segments {
            self.runtime()
                .record_put_alias(
                    &self.org_id,
                    &self.workspace_id,
                    cid,
                    &self.user_id,
                    rel_joined,
                    &block_id,
                )
                .map_err(|_full| alias_capacity_reached())?;
            if let Some(lock_ends) = lock_ends {
                self.keep_put_alias(cid, rel_segments, lock_ends);
            }
        }
        let render_ctx = self.prepare_render_context(&refreshed, &[note]).await?;
        let rendered = self.render_note(&refreshed, note, &render_ctx);
        Ok(VaultPutOutcome {
            created: existing.is_none(),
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

fn alias_capacity_reached() -> AppError {
    AppError::of_kind(
        ErrorKind::InsufficientStorage,
        "vault path alias capacity reached",
    )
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
    // A page may take the name of its folder too, a unit only that of its file.
    ![file_name.as_str(), &stem]
        .into_iter()
        .any(|name| tree.is_name_taken(parent_rel, name, &[]))
}

#[cfg(test)]
mod tests {
    use fvoci_model::{Block, BlockType, Container, ContainerKind};

    use super::super::tree::{ContainerTree, VaultNoteEntry};
    use super::{is_guaranteed_canonical, parse_markdown};
    use crate::app::body_markdown::ContainerAttachments;

    fn page_note(title: &str) -> VaultNoteEntry {
        let name = format!("{title}.md");
        VaultNoteEntry {
            block: Block {
                id: format!("id of {title}"),
                block_type: BlockType::Page,
                title: title.to_owned(),
                ..Block::default()
            },
            folder: vec!["Wiki".to_owned()],
            name: name.clone(),
            title: title.to_owned(),
            rel_path: vec![name],
        }
    }

    fn wiki_with(titles: &[&str]) -> ContainerTree {
        ContainerTree {
            container: Container {
                kind: ContainerKind::Wiki,
                ..Container::default()
            },
            folder_name: "Wiki".to_owned(),
            notes: titles.iter().map(|title| page_note(title)).collect(),
            folders: Vec::new(),
            attachments: ContainerAttachments::default(),
            attachment_files: Vec::new(),
        }
    }

    /// A new `ä.md` beside `Ä.md` is listed as `ä (2).md`, so its `PUT` needs an alias. ASCII
    /// case folding tells the two apart and would call the path its own.
    #[test]
    fn a_name_that_differs_in_the_case_of_any_script_is_not_canonical() {
        let is_canonical = |listed: &str, put: &str| {
            let parsed = parse_markdown(ContainerKind::Wiki, "text").expect("plain text parses");
            let tree = wiki_with(&[listed]);
            is_guaranteed_canonical(&tree, &[format!("{put}.md")], None, &parsed)
        };
        for (listed, put) in [("Ä", "ä"), ("План", "план"), ("Guide", "guide")] {
            assert!(!is_canonical(listed, put), "{put}.md beside {listed}.md");
        }
        assert!(is_canonical("Ä", "a"), "another letter is another name");
        assert!(!is_canonical("Ä", "attachments"), "a reserved name");
    }
}
