//! What a `MOVE` or `COPY` within `/dav/vault/**` may be written to: a name that the
//! projection gives to nothing else, neither as it is asked for nor as it is listed.

use fvoci_model::ContainerKind;
use fvoci_webdav::Overwrite;

use super::VaultWorkspace;
use super::lock_path::PageHalf;
use super::parse::title_from_filename;
use super::project::{folder_name, note_name};
use super::tree::{ContainerTree, VaultFolderEntry, VaultNoteEntry};
use crate::error::AppError;

/// Where a `MOVE` or `COPY` writes its note ([`VaultWorkspace::note_destination`]).
pub(crate) struct NoteDestination<'a> {
    /// The title the note has there.
    pub(crate) title: String,
    /// The page or chapter whose folder that is in, empty at the root of the container.
    pub(crate) parent_id: String,
    /// The note that is there and is replaced.
    pub(crate) replaced: Option<&'a VaultNoteEntry>,
}

impl VaultWorkspace {
    /// Where a `MOVE` of `moved`, or a `COPY` if that is `None`, writes its note in `tree`.
    ///
    /// # Errors
    ///
    /// Returns `400` without a filename, `405` if `dst_rel` is a folder, `409` if its parent
    /// is missing or another item has the name, but for its case too, or has the one the note
    /// would be listed by (`A#1.md` is listed as `A_1.md`), and `412` if it exists and must
    /// not be overwritten.
    pub(crate) fn note_destination<'a>(
        &self,
        tree: &'a ContainerTree,
        moved: Option<&VaultNoteEntry>,
        dst_rel: &'a [String],
        overwrite: Overwrite,
    ) -> Result<NoteDestination<'a>, AppError> {
        if tree.find_folder(dst_rel).is_some() {
            return Err(AppError::method_not_allowed());
        }
        let (file, parent_rel) = dst_rel
            .split_last()
            .ok_or_else(|| AppError::bad_request("missing destination filename"))?;
        let parent_id = tree
            .parent_id_for_folder(parent_rel)
            .ok_or_else(|| AppError::conflict("destination parent does not exist"))?;
        let moved_id = moved.map(|note| note.block.id.as_str());
        let replaced = self
            .find_note(tree, dst_rel)
            .filter(|note| Some(note.block.id.as_str()) != moved_id);
        if replaced.is_some() && overwrite != Overwrite::Allowed {
            return Err(AppError::precondition_failed("destination already exists"));
        }
        if let (None, Some(over)) = (moved, replaced) {
            // A `COPY` over a note leaves that its name.
            return Ok(NoteDestination {
                title: over.block.title.clone(),
                parent_id,
                replaced,
            });
        }
        let title = title_at(tree.container.kind, moved, file);
        let ignoring: Vec<&str> = moved_id
            .into_iter()
            .chain(replaced.map(|note| note.block.id.as_str()))
            .collect();
        // A note that keeps its name goes last in its new folder, so it takes no other's.
        let listed = if moved.is_some_and(|note| note.name == *file) {
            None
        } else {
            note_name(tree.container.kind, &title, moved.map(|note| &note.block))
        };
        for name in std::iter::once(file).chain(&listed) {
            self.check_name_is_free(tree, (parent_rel, name), PageHalf::Note, &ignoring)?;
        }
        Ok(NoteDestination {
            title,
            parent_id,
            replaced,
        })
    }

    /// Checks that a `MOVE` of `moved` to `dst_rel` gives it that name.
    ///
    /// # Errors
    ///
    /// Returns `409` if another item has the name, but for its case too, or has the one the
    /// folder would be listed by, or for a Wiki page that of the note beside the folder:
    /// `Guide/` moved to `Handbook/` would else be listed as `Handbook (2)/`, or take
    /// `Handbook.md` from the page that is there.
    pub(super) fn check_folder_destination(
        &self,
        tree: &ContainerTree,
        moved: &VaultFolderEntry,
        dst_rel: &[String],
    ) -> Result<(), AppError> {
        let Some((leaf, parent_rel)) = dst_rel.split_last() else {
            return Ok(());
        };
        let moved_id = moved.kind.block_id().unwrap_or_default();
        // As for a note: a folder that keeps its name takes no other's.
        let listed = (moved.name != *leaf).then(|| folder_name(&moved.kind, leaf));
        for name in std::iter::once(leaf).chain(&listed) {
            self.check_name_is_free(tree, (parent_rel, name), PageHalf::Folder, &[moved_id])?;
        }
        Ok(())
    }

    /// Checks that no item but the blocks `ignoring` has the name `leaf` in `parent_rel`,
    /// which is to be that of a page's half `named`, or for a Wiki page that of the other.
    ///
    /// Also not a note that only the caller sees there, by the name their own `PUT` gave it:
    /// their next save by that name would be of the note that has taken it.
    ///
    /// # Errors
    ///
    /// Returns `409` if one has.
    pub(super) fn check_name_is_free(
        &self,
        tree: &ContainerTree,
        (parent_rel, leaf): (&[String], &str),
        named: PageHalf,
        ignoring: &[&str],
    ) -> Result<(), AppError> {
        let other = (tree.container.kind == ContainerKind::Wiki).then(|| named.other_name(leaf));
        let is_taken = std::iter::once(leaf).chain(other.as_deref()).any(|name| {
            let seen = self.find_note(tree, &[parent_rel, &[name.to_owned()]].concat());
            tree.is_name_taken(parent_rel, name, ignoring)
                || seen.is_some_and(|note| !ignoring.contains(&note.block.id.as_str()))
        });
        if is_taken {
            return Err(AppError::conflict(
                "another item already has the destination name",
            ));
        }
        Ok(())
    }
}

/// The title a `MOVE` of `moved`, or a `COPY`, gives its note at the file name `file`. The
/// name a note is listed by may have a number its title has not (`Guide (2).md`), so a note
/// moved by that name keeps its title.
fn title_at(kind: ContainerKind, moved: Option<&VaultNoteEntry>, file: &str) -> String {
    let number = moved.and_then(|note| note.block.shown_number());
    let asked = title_from_filename(kind, file, number);
    match moved {
        Some(note) if note.name == file || asked.is_empty() => note.block.title.clone(),
        _ => asked,
    }
}
