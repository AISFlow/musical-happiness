//! What a `MOVE` or `COPY` within `/dav/vault/**` may be written to: a name that the
//! projection gives to nothing else.

use fvoci_model::ContainerKind;
use fvoci_webdav::Overwrite;

use super::VaultWorkspace;
use super::lock_path::PageHalf;
use super::tree::{ContainerTree, VaultFolderEntry, VaultNoteEntry};
use crate::error::AppError;

/// Where a `MOVE` or `COPY` writes its note ([`VaultWorkspace::note_destination`]).
pub(crate) struct NoteDestination<'a> {
    /// The file name it asks for.
    pub(crate) file: &'a str,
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
    /// is missing or another item has the name but for its case, so that the note would be
    /// listed under another, and `412` if it exists and must not be overwritten.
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
        let ignoring: Vec<&str> = moved_id
            .into_iter()
            .chain(replaced.map(|note| note.block.id.as_str()))
            .collect();
        // A `COPY` over a note leaves that its name.
        let takes_name = moved.is_some() || replaced.is_none();
        if takes_name && tree.is_destination_taken(dst_rel, PageHalf::Note, &ignoring) {
            return Err(name_taken());
        }
        Ok(NoteDestination {
            file,
            parent_id,
            replaced,
        })
    }

    /// Checks that a `MOVE` of `moved` to `dst_rel` gives it that name.
    ///
    /// # Errors
    ///
    /// Returns `409` if another item has the name, but for its case too, or for a Wiki page
    /// the name of the note beside the folder: `Guide/` moved to `Handbook/` would else be
    /// listed as `Handbook (2)/`, or take `Handbook.md` from the page that is there.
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
        let note_beside = [parent_rel, &[PageHalf::Folder.other_name(leaf)]].concat();
        // Also a note that only the caller sees there, which their own `PUT` put there.
        let is_anothers_note = tree.container.kind == ContainerKind::Wiki
            && self
                .find_note(tree, &note_beside)
                .is_some_and(|note| note.block.id != moved_id);
        if is_anothers_note || tree.is_destination_taken(dst_rel, PageHalf::Folder, &[moved_id]) {
            return Err(name_taken());
        }
        Ok(())
    }
}

fn name_taken() -> AppError {
    AppError::conflict("another item already has the destination name")
}
