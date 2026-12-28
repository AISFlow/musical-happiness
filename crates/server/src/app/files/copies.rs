//! The copies of files: those of cards that are copied, and those a container is given before
//! its blocks are written.

use std::collections::{BTreeMap, HashMap, HashSet};

use fvoci_model::{
    Block, BlockFields, BlockPatch, BlockPatchBatch, Body, Container, FileKey, FileRecord, JsonMap,
    new_id,
};
use unicode_normalization::UnicodeNormalization as _;

use crate::app::App;
use crate::app::loose_objects::WrittenPlace;
use crate::app::plans::StorageReservationGuard;
use crate::auth::now_millis;
use crate::auth::secret::new_secret;
use crate::error::AppError;

impl App {
    /// Pre-copies storage objects for `file_ids` from `source_app`'s `source_container_id`
    /// into `target_container_id` of `target_org_id`. Same-org blob-backed files share
    /// `blob_id` without S3 `CopyObject`; cross-org copies duplicate into a new `FileKey`.
    pub(crate) async fn pre_copy_files_to_container(
        &self,
        source_app: &Self,
        source_container_id: &str,
        target_org_id: &str,
        target_container_id: &str,
        file_ids: &[String],
        created_by: &str,
    ) -> Result<
        (
            HashMap<String, String>,
            Vec<FileRecord>,
            Vec<WrittenPlace>,
            Option<StorageReservationGuard>,
        ),
        AppError,
    > {
        let mut unique_ids = Vec::with_capacity(file_ids.len());
        let mut seen = HashSet::with_capacity(file_ids.len());
        for file_id in file_ids {
            if !file_id.is_empty() && seen.insert(file_id.as_str()) {
                unique_ids.push(file_id.as_str());
            }
        }
        if unique_ids.is_empty() {
            return Ok((HashMap::new(), Vec::new(), Vec::new(), None));
        }
        let mut sources = Vec::with_capacity(unique_ids.len());
        let mut total_bytes = 0_u64;
        for file_id in unique_ids {
            if let Some(source) = source_app.file_record(source_container_id, file_id).await? {
                total_bytes = total_bytes.saturating_add(u64::try_from(source.size).unwrap_or(0));
                sources.push((file_id.to_owned(), source));
            }
        }
        if sources.is_empty() {
            return Ok((HashMap::new(), Vec::new(), Vec::new(), None));
        }
        let reservation = self.reserve_org_storage(total_bytes).await?;
        let same_org = source_app.store().tenant().org_id().as_deref() == Some(target_org_id);
        let mut file_map = HashMap::with_capacity(sources.len());
        let mut records = Vec::with_capacity(sources.len());
        let mut written_places: Vec<WrittenPlace> = Vec::with_capacity(sources.len());
        let now = now_millis();

        for (old_stored_name, source) in sources {
            let secret = new_secret();
            let stored_name = format!("{secret}{}", source.extension);
            let mut copy = FileRecord {
                id: new_id(),
                container_id: target_container_id.to_owned(),
                stored_name: stored_name.clone(),
                path: source.path.clone(),
                name: source.name.nfc().collect(),
                created_at: now,
                updated_at: None,
                version: 1,
                created_by: created_by.to_owned(),
                blob_id: None,
                ..source.clone()
            };
            if same_org && source.blob_id.is_some() {
                copy.blob_id = source.blob_id;
                file_map.insert(old_stored_name, stored_name);
                records.push(copy);
                continue;
            }
            copy.path = FileKey {
                org_id: target_org_id,
                container_id: target_container_id,
                secret: &secret,
            }
            .to_string();
            let size = u64::try_from(source.size).unwrap_or(0);
            let copied = match self.mark_place(&copy.path).await {
                Ok(marked) => marked.copy_from(&source.path, size).await.map_err(|e| {
                    AppError::internal(format_args!("unable to copy file in storage: {e}"))
                }),
                Err(error) => Err(error),
            };
            match copied {
                Ok(written) => {
                    file_map.insert(old_stored_name, stored_name);
                    records.push(copy);
                    written_places.push(written);
                }
                Err(error) => {
                    for place in written_places {
                        place.give_up().await;
                    }
                    reservation.release().await;
                    return Err(error);
                }
            }
        }
        Ok((file_map, records, written_places, Some(reservation)))
    }

    /// Copies files attached to or referenced in `blocks` from `container_id` and updates
    /// their stored references (copy failures are logged and cleared rather than failing).
    ///
    /// # Errors
    ///
    /// Returns the store's error if the updated blocks cannot be written.
    pub async fn copy_and_update_card_files(
        &self,
        container_id: &str,
        user_id: &str,
        blocks: &mut [Block],
    ) -> Result<(), AppError> {
        // A failure to copy does not stop the duplication: it is logged, and the copied
        // blocks end up naming no file.
        let new_file_names = match self.copy_card_files(container_id, blocks).await {
            Ok(names) => names,
            Err(error) => {
                tracing::error!(
                    container_id,
                    %error,
                    "Could not copy files while duplicating board"
                );
                HashMap::new()
            }
        };
        let not_written = |error| {
            AppError::from(error).context(format_args!(
                "could not point copies at their files, of blocks of board {container_id}"
            ))
        };

        // The names of the copies, for the stored blocks: the bodies by the boards of
        // the copies, the attachments as a patch. Caller `blocks` are updated only
        // after size validation and store writes succeed.
        let mut bodies: BTreeMap<String, Vec<(String, Option<Body>)>> = BTreeMap::new();
        let mut renamed_bodies: HashMap<String, Option<Body>> = HashMap::new();
        let mut block_ids = Vec::new();
        let mut block_patches = Vec::new();
        for block in blocks.iter() {
            if block
                .body
                .as_ref()
                .is_some_and(|body| !body.file_ids().is_empty())
            {
                let renamed = block
                    .body
                    .clone()
                    .and_then(|body| rename_body_files(body, &new_file_names));
                if let Some(body) = &renamed {
                    body.check_size()
                        .map_err(|error| AppError::from_body_error("body", error))?;
                }
                renamed_bodies.insert(block.id.clone(), renamed.clone());
                bodies
                    .entry(block.container_id.clone())
                    .or_default()
                    .push((block.id.clone(), renamed));
                continue;
            }
            let Some(file_id) = block.attachment_file() else {
                continue;
            };
            let new_name = new_file_names.get(file_id).cloned().unwrap_or_default();
            block_ids.push(block.id.clone());
            let mut updated_fields = JsonMap::new();
            updated_fields.set_attachment_file(new_name);
            block_patches.push(BlockPatch {
                updated_fields,
                ..BlockPatch::default()
            });
        }

        for (copies_container, renamed) in bodies {
            self.store()
                .replace_bodies_as_written(&copies_container, renamed)
                .await
                .map_err(not_written)?;
        }
        for block in blocks.iter_mut() {
            if let Some(renamed) = renamed_bodies.remove(&block.id) {
                block.body = renamed;
            }
        }
        if !block_ids.is_empty() {
            let batch = BlockPatchBatch {
                block_ids,
                block_patches,
            };
            self.store()
                .patch_blocks(&batch, user_id)
                .await
                .map_err(not_written)?;
            // The patch moved `updatedAt` on: the caller's copies are what is answered and
            // announced, and a client edits them with that `updatedAt` as `readAt`.
            let patched: HashSet<&str> = batch.block_ids.iter().map(String::as_str).collect();
            for block in blocks.iter_mut() {
                if patched.contains(block.id.as_str()) {
                    *block = self.store().get_block(&block.id).await?;
                }
            }
        }
        Ok(())
    }

    /// Copies the files that attachment blocks refer to, for blocks that are
    /// about to be stored as copies of blocks of `source_container_id`, and points each block
    /// at its copy. Nothing is written to the blocks' store: the caller stores them.
    ///
    /// An attachment whose file is not the source board's, or could not be copied, is
    /// left out, with its place in the `contentOrder` of the blocks that list it: no copy
    /// is an attachment of nothing. One that names no file stays as it is. Failures are
    /// logged and do not fail the call.
    pub async fn copy_card_files_into(&self, source_container_id: &str, blocks: &mut Vec<Block>) {
        let new_file_names = match self.copy_card_files(source_container_id, blocks).await {
            Ok(names) => names,
            Err(error) => {
                tracing::error!(
                    source_container_id,
                    %error,
                    "could not copy the files of new blocks"
                );
                HashMap::new()
            }
        };
        fvoci_model::drop_attachments(blocks, |file| {
            file.is_none_or(|file| new_file_names.contains_key(file))
        });
        for block in blocks.iter_mut() {
            block.body = block
                .body
                .take()
                .and_then(|body| rename_body_files(body, &new_file_names));
            let Some(new_name) = block
                .attachment_file()
                .and_then(|file_id| new_file_names.get(file_id))
            else {
                continue;
            };
            block.set_attachment_file(new_name.clone());
        }
    }

    /// Copies each file referred to by an attachment block and returns a map
    /// from the original stored names to those of the copies. Only files of the source
    /// board are copied.
    async fn copy_card_files(
        &self,
        source_container_id: &str,
        blocks: &[Block],
    ) -> Result<HashMap<String, String>, AppError> {
        let source_container = self.container(source_container_id).await?;

        let mut new_file_names = HashMap::new();
        let mut destination: Option<Container> = None;
        // The organization of the board copies went to last, by its identifier.
        let mut destination_org: Option<(String, String)> = None;
        for (block, file_id) in blocks
            .iter()
            .flat_map(|block| block.shown_files().into_iter().map(move |id| (block, id)))
        {
            // A file that two blocks show, or one body twice, is copied once.
            if new_file_names.contains_key(&file_id) {
                continue;
            }

            // Most copies stay on the source board; a destination is looked up once.
            let destination_container = if block.container_id == source_container.id {
                &source_container
            } else {
                if destination
                    .as_ref()
                    .is_none_or(|container: &Container| container.id != block.container_id)
                {
                    // Of the workspace a copy goes to, which may be another than the
                    // handle's (checked by the caller): read so, not by `App::container`.
                    let container = self.store().get_container(&block.container_id).await;
                    destination = Some(container.map_err(|error| {
                        if error.is_not_found() {
                            AppError::not_found("board")
                        } else {
                            error.into()
                        }
                    })?);
                }
                destination
                    .as_ref()
                    .expect("the destination board was fetched just above")
            };

            // A block can name any file. One that is not the source board's is not
            // copied; the copied block ends up naming no file.
            let Some(source) = self.file_record(&source_container.id, &file_id).await? else {
                tracing::warn!(
                    source_container_id,
                    block_id = %block.id,
                    "not copying a file that the source board does not have"
                );
                continue;
            };

            let org_id = match &destination_org {
                Some((container, org)) if *container == destination_container.id => org.clone(),
                _ => {
                    let org = self.org_of_container(&destination_container.id).await?;
                    destination_org = Some((destination_container.id.clone(), org.clone()));
                    org
                }
            };
            if let Some(stored_name) = self
                .copy_file(&source, &org_id, &destination_container.id)
                .await
            {
                new_file_names.insert(file_id, stored_name);
            }
        }
        Ok(new_file_names)
    }

    /// Copies the file of the record `source` to a new key of `container_id`, of the
    /// organization `org_id`, and records the copy; returns its stored name, which keeps
    /// the extension of its source's record.
    ///
    /// The mark, the bytes, then the record that says where they are and takes the mark
    /// away. A file that could not be copied gets no record and no name (`None`, the
    /// failure logged): the block that pointed at it ends up naming no file, not a file
    /// that is not there.
    async fn copy_file(
        &self,
        source: &FileRecord,
        org_id: &str,
        container_id: &str,
    ) -> Option<String> {
        let secret = new_secret();
        let stored_name = format!("{secret}{}", source.extension);
        let size = u64::try_from(source.size).unwrap_or(0);
        let reservation = match self.reserve_org_storage(size).await {
            Ok(res) => res,
            Err(error) => {
                tracing::warn!(%error, "card file copy refused by storage limit");
                return None;
            }
        };
        let mut copy = FileRecord {
            id: new_id(),
            container_id: container_id.to_owned(),
            stored_name: stored_name.clone(),
            path: source.path.clone(),
            name: source.name.nfc().collect(),
            created_at: now_millis(),
            updated_at: None,
            version: 1,
            created_by: String::new(),
            blob_id: None,
            ..source.clone()
        };
        let same_org = self.store().tenant().org_id().as_deref() == Some(org_id);
        if same_org && source.blob_id.is_some() {
            copy.blob_id = source.blob_id.clone();
            let recorded = self.store().record_written_file(&copy).await;
            reservation.release().await;
            return match recorded {
                Ok(true) => Some(stored_name),
                Ok(false) => None,
                Err(error) => {
                    tracing::error!(%error, "card file blob copy could not record destination");
                    None
                }
            };
        }
        copy.path = FileKey {
            org_id,
            container_id,
            secret: &secret,
        }
        .to_string();
        let copied = match self.mark_place(&copy.path).await {
            Ok(marked) => marked
                .copy_from(&source.path, size)
                .await
                .map_err(AppError::from),
            Err(error) => Err(error),
        };
        let result = match copied {
            Ok(written) => written.record(&copy).await,
            Err(error) => Err(error),
        };
        reservation.release().await;
        if let Err(error) = result {
            tracing::error!(%error, source_path = source.path, "card file copy failed");
            return None;
        }
        Some(stored_name)
    }
}

/// Points the images and file blocks of a copied body at the copies of their files. One
/// whose file was not copied becomes an empty paragraph: it would show a file of
/// another board. `None` if that leaves no body.
fn rename_body_files(body: Body, new_file_names: &HashMap<String, String>) -> Option<Body> {
    body.with_files_renamed(|old| new_file_names.get(old).cloned())
}
