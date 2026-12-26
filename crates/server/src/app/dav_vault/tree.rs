//! Deterministic virtual filesystem projection for `/dav/vault/**`.
//!
//! Maps accessible non-`Diary` containers (`Wiki`, `Trip`, `Journal`, `Board`, `Course`)
//! to deterministic folders, `attachments/` subcollections, and `.md` note paths.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use fvoci_model::{Block, Container, ContainerKind, FileRecord};

use super::lock_path::PageHalf;
use super::project::{
    CONTAINER_RESERVED, project_board, project_course, project_journal, project_trip, project_wiki,
};
use super::{VaultWorkspace, attachment_etag, guess_attachment_content_type};
use crate::app::body_markdown::{
    ATTACHMENTS_FOLDER, ContainerAttachments, ExportMode, ExportPlaces, collect_named_ids,
};
use crate::app::export_markdown::kind_name;
use crate::app::export_markdown::names::{Folder, name_of};
use crate::error::AppError;

/// Whether to flush open Yjs collab rooms before reading a container tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CollabFlush {
    Flush,
    Skip,
}

/// One accessible container projected at the vault root.
#[derive(Debug, Clone)]
pub(crate) struct VaultContainerEntry {
    pub(crate) container: Container,
    pub(crate) folder_name: String,
}

/// One stored attachment exposed inside `/<ContainerFolder>/attachments/`.
#[derive(Debug, Clone)]
pub(crate) struct VaultAttachmentEntry {
    pub(crate) display_name: String,
    pub(crate) record: FileRecord,
    pub(crate) etag: String,
    pub(crate) content_type: &'static str,
}

/// Kind of virtual subfolder inside a container.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum VaultFolderKind {
    /// Built-in `<Container>/attachments/` collection.
    Attachments,
    /// Subcollection beside a Wiki page that has children or received `MKCOL`.
    WikiPageFolder { page_id: String },
    /// Chapter subcollection inside a Course container.
    CourseChapter { chapter_id: String },
}

impl VaultFolderKind {
    /// The page or chapter the folder shows; `None` for `attachments/`, which is no block.
    pub(super) fn block_id(&self) -> Option<&str> {
        match self {
            Self::Attachments => None,
            Self::WikiPageFolder { page_id: id } | Self::CourseChapter { chapter_id: id } => {
                Some(id)
            }
        }
    }
}

/// One projected subfolder inside a container.
#[derive(Debug, Clone)]
pub(crate) struct VaultFolderEntry {
    /// Path segments relative to the container root (e.g. `["attachments"]` or `["Guide"]`).
    pub(crate) rel_path: Vec<String>,
    /// Final segment name.
    pub(crate) name: String,
    pub(crate) kind: VaultFolderKind,
    pub(crate) created_at: i64,
    pub(crate) updated_at: i64,
}

/// One projected `.md` note inside a container.
#[derive(Debug, Clone)]
pub(crate) struct VaultNoteEntry {
    pub(crate) block: Block,
    /// Full folder path starting with `container_folder` (for `Exported::from` relative links).
    pub(crate) folder: Vec<String>,
    /// File name including `.md`.
    pub(crate) name: String,
    /// Human-readable title for links.
    pub(crate) title: String,
    /// Segments relative to the container root (e.g. `["Guide", "Intro.md"]`).
    pub(crate) rel_path: Vec<String>,
}

impl VaultNoteEntry {
    /// Full path starting with `container_folder` (for `ExportPlaces::blocks`).
    #[must_use]
    pub(crate) fn export_path(&self) -> Vec<String> {
        let mut path = self.folder.clone();
        path.push(self.name.clone());
        path
    }
}

/// Whether two names cannot stand side by side in one projected folder.
///
/// Folds case as [`Folder`] does when it gives the names out (Unicode lowercase, not ASCII
/// alone): a name let past here that `Folder` holds to be taken would come out under another
/// name (`план (2)`) than the client wrote.
#[must_use]
pub(super) fn is_same_folded_name(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// Complete virtual tree projection of one container.
#[derive(Debug)]
pub(crate) struct ContainerTree {
    pub(crate) container: Container,
    pub(crate) folder_name: String,
    pub(crate) notes: Vec<VaultNoteEntry>,
    pub(crate) folders: Vec<VaultFolderEntry>,
    pub(crate) attachments: ContainerAttachments,
    pub(crate) attachment_files: Vec<VaultAttachmentEntry>,
}

/// Precomputed link, attachment, user, and view lookups passed into
/// [`VaultWorkspace::render_note`] so `PROPFIND Depth: 1` avoids N+1 queries.
#[derive(Debug, Clone)]
pub(crate) struct VaultRenderContext {
    pub(super) places: Arc<ExportPlaces>,
    pub(super) users: HashMap<String, String>,
    pub(super) views: HashMap<String, String>,
}

impl ContainerTree {
    /// Resolves a note path relative to the container root by exact canonical path only,
    /// without consulting short-lived `PUT` creation aliases.
    #[must_use]
    pub(crate) fn find_canonical_note(&self, rel_segments: &[String]) -> Option<&VaultNoteEntry> {
        self.notes.iter().find(|n| n.rel_path == rel_segments)
    }

    /// Resolves a subfolder path relative to the container root.
    #[must_use]
    pub(crate) fn find_folder(&self, rel_segments: &[String]) -> Option<&VaultFolderEntry> {
        self.folders.iter().find(|f| f.rel_path == rel_segments)
    }

    /// Whether an item in the folder `parent_rel` keeps another from being called `name`,
    /// by the rule the projection gives names out by ([`is_same_folded_name`]); the blocks
    /// `ignoring` (the one renamed, the one replaced) do not.
    #[must_use]
    pub(crate) fn is_name_taken(
        &self,
        parent_rel: &[String],
        name: &str,
        ignoring: &[&str],
    ) -> bool {
        let (folders, notes) = self.direct_children(parent_rel);
        let folders = folders.iter().map(|f| (&f.name, f.kind.block_id()));
        let notes = notes.iter().map(|n| (&n.name, Some(n.block.id.as_str())));
        let is_reserved = parent_rel.is_empty()
            && CONTAINER_RESERVED
                .iter()
                .any(|reserved| is_same_folded_name(reserved, name));
        is_reserved
            || folders.chain(notes).any(|(taken, id)| {
                is_same_folded_name(taken, name) && !id.is_some_and(|id| ignoring.contains(&id))
            })
    }

    /// Whether an item other than the blocks `ignoring` keeps what is written to `rel` from
    /// being listed there. A Wiki page takes the name of its note and that of its folder,
    /// of which `rel` is the half `named`.
    #[must_use]
    pub(crate) fn is_destination_taken(
        &self,
        rel: &[String],
        named: PageHalf,
        ignoring: &[&str],
    ) -> bool {
        let Some((leaf, parent_rel)) = rel.split_last() else {
            return false;
        };
        let other = (self.container.kind == ContainerKind::Wiki).then(|| named.other_name(leaf));
        std::iter::once(leaf)
            .chain(&other)
            .any(|name| self.is_name_taken(parent_rel, name, ignoring))
    }

    /// Resolves an attachment filename inside `attachments/` by exact NFC display name.
    #[must_use]
    pub(crate) fn find_attachment(&self, filename: &str) -> Option<&VaultAttachmentEntry> {
        self.attachment_files
            .iter()
            .find(|att| att.display_name == filename)
    }

    /// Direct child folders and `.md` notes inside `parent_rel` (empty for container root).
    #[must_use]
    pub(crate) fn direct_children(
        &self,
        parent_rel: &[String],
    ) -> (Vec<&VaultFolderEntry>, Vec<&VaultNoteEntry>) {
        let depth = parent_rel.len() + 1;
        let folders = self
            .folders
            .iter()
            .filter(|f| f.rel_path.len() == depth && f.rel_path[..parent_rel.len()] == *parent_rel)
            .collect();
        let notes = self
            .notes
            .iter()
            .filter(|n| n.rel_path.len() == depth && n.rel_path[..parent_rel.len()] == *parent_rel)
            .collect();
        (folders, notes)
    }

    /// Resolves the `parent_id` for a note created inside `folder_rel`: empty `""` for the
    /// container root, the owning Wiki page or Course chapter ID for valid subfolders, or
    /// `None` if `folder_rel` does not exist or cannot hold `.md` notes.
    #[must_use]
    pub(crate) fn parent_id_for_folder(&self, folder_rel: &[String]) -> Option<String> {
        if folder_rel.is_empty() {
            return Some(String::new());
        }
        let folder = self.find_folder(folder_rel)?;
        match &folder.kind {
            VaultFolderKind::Attachments => None,
            VaultFolderKind::WikiPageFolder { page_id } => Some(page_id.clone()),
            VaultFolderKind::CourseChapter { chapter_id } => Some(chapter_id.clone()),
        }
    }

    /// Builds the live-vault [`ExportPlaces`] map for attachments and intra-container notes.
    #[must_use]
    pub(crate) fn export_places(&self) -> Arc<ExportPlaces> {
        let mut places = ExportPlaces {
            wiki_links: self.container.kind == ContainerKind::Wiki,
            mode: ExportMode::LiveVault,
            ..ExportPlaces::default()
        };
        for att in &self.attachment_files {
            places.files.insert(
                att.record.stored_name.clone(),
                vec![
                    self.folder_name.clone(),
                    ATTACHMENTS_FOLDER.to_owned(),
                    att.display_name.clone(),
                ],
            );
        }
        for note in &self.notes {
            places.blocks.insert(
                note.block.id.clone(),
                (note.export_path(), note.title.clone()),
            );
        }
        Arc::new(places)
    }
}

impl VaultWorkspace {
    /// The note `rel` names for the caller: the one listed there, else the one their own
    /// recent `PUT` to that path wrote, which is listed under a name of its own (an alias).
    #[must_use]
    pub(crate) fn find_note<'tree>(
        &self,
        tree: &'tree ContainerTree,
        rel: &[String],
    ) -> Option<&'tree VaultNoteEntry> {
        if let Some(note) = tree.find_canonical_note(rel) {
            return Some(note);
        }
        let aliased_id = self.runtime().lookup_put_alias(
            &self.org_id,
            &self.workspace_id,
            &tree.container.id,
            &self.user_id,
            &rel.join("/"),
        )?;
        tree.notes.iter().find(|n| n.block.id == aliased_id)
    }

    /// Batch-resolves workspace user names (for `@mention`) and board-view names across
    /// `notes` so rendering every note in `PROPFIND Depth: 1` executes zero per-note queries.
    ///
    /// # Errors
    ///
    /// Returns store errors if user or view lookups fail.
    pub(crate) async fn prepare_render_context(
        &self,
        tree: &ContainerTree,
        notes: &[&VaultNoteEntry],
    ) -> Result<VaultRenderContext, AppError> {
        let named = collect_named_ids(notes.iter().filter_map(|n| n.block.body.as_ref()));
        let reader = self.markdown_reader();
        let user_ids: Vec<String> = named.users.into_iter().collect();
        let view_ids: Vec<String> = named.views.into_iter().collect();
        let users = self.app.names_seen_by(reader, &user_ids).await?;
        let views = self.app.resolve_view_names(reader, &view_ids).await?;
        Ok(VaultRenderContext {
            places: tree.export_places(),
            users,
            views,
        })
    }
    /// Lists every accessible non-trashed non-`Diary` container in this workspace, ordered
    /// deterministically by `(created_at, id)` with sanitized, collision-free folder names.
    ///
    /// # Errors
    ///
    /// Returns store errors on DB failure.
    pub(crate) async fn list_containers(&self) -> Result<Vec<VaultContainerEntry>, AppError> {
        let mut containers = self
            .app
            .readable_workspace_containers(&self.user_id, &self.workspace_id, self.role)
            .await?;
        // Defense-in-depth on top of `App::capped_to(VAULT_KINDS)`.
        containers.retain(|c| c.kind != ContainerKind::Diary);
        containers
            .sort_by(|a, b| (a.created_at, a.id.as_str()).cmp(&(b.created_at, b.id.as_str())));
        let mut folder = Folder::default();
        Ok(containers
            .into_iter()
            .map(|container| {
                let stem = name_of(&container.title, kind_name(container.kind));
                let folder_name = folder.take(&stem, "");
                VaultContainerEntry {
                    container,
                    folder_name,
                }
            })
            .collect())
    }

    /// Finds an accessible container at the vault root by its projected folder name.
    ///
    /// # Errors
    ///
    /// Returns store errors on DB failure.
    pub(crate) async fn find_container(
        &self,
        folder_name: &str,
    ) -> Result<Option<VaultContainerEntry>, AppError> {
        let entries = self.list_containers().await?;
        Ok(entries.into_iter().find(|e| e.folder_name == folder_name))
    }

    /// Loads the complete virtual tree of `entry`, optionally flushing open Yjs collab
    /// rooms first so rendered `.md` bytes reflect live edits.
    ///
    /// # Errors
    ///
    /// Returns store or collab flush errors.
    pub(crate) async fn load_container_tree(
        &self,
        entry: VaultContainerEntry,
        flush: CollabFlush,
    ) -> Result<ContainerTree, AppError> {
        if entry.container.kind == ContainerKind::Diary {
            return Err(AppError::not_found("board"));
        }
        if flush == CollabFlush::Flush {
            self.app.write_container_bodies(&entry.container.id).await?;
        }
        let blocks = self.app.blocks_for_container(&entry.container.id).await?;
        let records = self
            .app
            .store()
            .get_files_of_container(&entry.container.id)
            .await?;
        let attachments = ContainerAttachments::from_records(&records);
        let attachment_files = build_attachment_entries(&records, &attachments);
        let mut folders = vec![VaultFolderEntry {
            rel_path: vec![ATTACHMENTS_FOLDER.to_owned()],
            name: ATTACHMENTS_FOLDER.to_owned(),
            kind: VaultFolderKind::Attachments,
            created_at: entry.container.created_at,
            updated_at: entry.container.updated_at,
        }];
        let root = vec![entry.folder_name.clone()];
        let (extra_folders, notes) = match entry.container.kind {
            ContainerKind::Wiki => project_wiki(&root, &blocks, self),
            ContainerKind::Course => project_course(&root, &blocks),
            ContainerKind::Trip => (Vec::new(), project_trip(&root, &blocks)),
            ContainerKind::Journal => (Vec::new(), project_journal(&root, &blocks)),
            ContainerKind::Board => (Vec::new(), project_board(&root, &blocks)),
            ContainerKind::Diary => return Err(AppError::not_found("board")),
        };
        folders.extend(extra_folders);
        Ok(ContainerTree {
            container: entry.container,
            folder_name: entry.folder_name,
            notes,
            folders,
            attachments,
            attachment_files,
        })
    }
}

fn build_attachment_entries(
    records: &[FileRecord],
    attachments: &ContainerAttachments,
) -> Vec<VaultAttachmentEntry> {
    let mut out = Vec::with_capacity(records.len());
    let mut seen = HashSet::with_capacity(records.len());
    for record in records {
        if record.stored_name.is_empty() || !seen.insert(record.stored_name.as_str()) {
            continue;
        }
        let Some(display_name) = attachments.display_name(&record.stored_name) else {
            continue;
        };
        out.push(VaultAttachmentEntry {
            display_name: display_name.to_owned(),
            etag: attachment_etag(record),
            content_type: guess_attachment_content_type(display_name),
            record: record.clone(),
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folded_names_collide_exactly_when_the_projection_renames_one() {
        for (taken, asked) in [
            ("Проект", "проект"),
            ("ÉTUDE", "étude"),
            ("Σχέδιο", "σχέδιο"),
            ("Plan", "pLAN"),
            ("Straße", "STRASSE"),
            ("일정", "일정 2"),
        ] {
            let mut folder = Folder::default();
            assert_eq!(folder.take(taken, ""), taken, "the first keeps its name");
            let renamed = folder.take(asked, "") != asked;
            assert_eq!(
                is_same_folded_name(taken, asked),
                renamed,
                "{taken} beside {asked}"
            );
        }
        assert!(is_same_folded_name("Проект", "проект"), "Cyrillic folds");
        assert!(!is_same_folded_name("Straße", "STRASSE"), "ß is no ss");
    }
}
