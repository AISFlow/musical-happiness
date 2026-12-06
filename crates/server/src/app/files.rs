//! Files attached to boards: storing uploads, finding them again and copying them when
//! cards are duplicated.
//!
//! A file is one board's. It is stored at a key the server makes up
//! ([`FileKey`]: the organization, the board, a secret), is asked for by a stored name,
//! the secret with the upload's extension, and its record names the board, the stored
//! name and the key. A file is given out, copied and exported only through the board
//! of its record: whoever may read one board cannot fetch another board's file by
//! knowing its name. A file without a record is given out through no board.

use std::collections::{BTreeMap, HashMap, HashSet};

use futures_util::StreamExt as _;
use fvoci_model::{
    Block, BlockError, BlockFields, BlockPatch, BlockPatchBatch, Body, CleanFilename, Container,
    FileKey, FileRecord, JsonMap, ListedFile, OLD_ATTACHMENT_FILE_FIELD, is_portable_path, new_id,
};
use tokio::io::{AsyncRead, AsyncReadExt as _};
use unicode_normalization::UnicodeNormalization as _;

use super::App;
use super::blob_sink::{BlobCapture, SinkOutcome, StreamingBlobSink};
use super::loose_objects::WrittenPlace;
use super::plans::StorageReservationGuard;
use crate::auth::now_millis;
use crate::auth::secret::new_secret;
use crate::error::{AppError, OrMissing};
use crate::file_text::{
    CapturedUpload, ExtractedText, ExtractionClass, MAGIC_PREFIX_LEN, MAX_EXTRACT_INPUT_BYTES,
    extract_file_text_async_with_status, extract_file_text_from_spill_async, extraction_class,
    may_have_extractable_text,
};
use crate::storage::{FileStream, StorageError};

/// Outcome of reading and extracting plain text from a stored object.
pub(super) enum StoredTextExtraction {
    /// Extraction ran cleanly (including confirmed empty, encrypted, corrupt, or over-limit files).
    Completed(ExtractedText),
    /// Transient storage I/O or blocking-worker failure: fail open without caching `''`.
    TransientFailure,
}

/// Extracts searchable plain text and truncation state from a streaming upload capture.
pub(super) async fn extract_captured_upload(captured: CapturedUpload) -> StoredTextExtraction {
    match captured {
        CapturedUpload::Spilled(spill) => match extract_file_text_from_spill_async(spill).await {
            Ok(extracted) => StoredTextExtraction::Completed(extracted),
            Err(error) => {
                tracing::warn!(%error, "attachment text extraction task failed; leaving unextracted");
                StoredTextExtraction::TransientFailure
            }
        },
        CapturedUpload::TooLarge => StoredTextExtraction::Completed(ExtractedText {
            text: String::new(),
            truncated: true,
        }),
        CapturedUpload::NotCandidate => StoredTextExtraction::Completed(ExtractedText::EMPTY),
    }
}

/// Applies a [`StoredTextExtraction`] outcome onto a new [`FileRecord`].
pub(super) fn apply_text_extraction(record: &mut FileRecord, outcome: StoredTextExtraction) {
    match outcome {
        StoredTextExtraction::Completed(extracted) => {
            record.search_text = extracted.text;
            record.search_text_extracted = true;
            record.search_text_truncated = extracted.truncated;
        }
        StoredTextExtraction::TransientFailure => {
            record.search_text.clear();
            record.search_text_extracted = false;
            record.search_text_truncated = false;
        }
    }
}

/// What a request misses that asks for a file that is not there.
pub(crate) const FILE: &str = "file";

/// Where a new file of a board goes in the file storage, and what its record says of
/// its name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FilePlace {
    /// The key in the file storage.
    pub(crate) path: String,
    /// The name blocks refer to the file by: the secret of the key, with `extension`.
    stored_name: String,
    /// The name the client gave ([`CleanFilename`]).
    name: String,
    /// The extension of the stored name, with its dot, or empty.
    pub(super) extension: String,
}

impl FilePlace {
    /// A new place for a file of `container_id`, of the organization `org_id`, that the
    /// client calls `filename`: a key of a new secret, and the stored name of that secret
    /// with the lower-cased extension of `filename` (`.jpeg` becomes `.jpg`). Nothing of
    /// the client's name ends up in the key.
    pub(crate) fn new(org_id: &str, container_id: &str, filename: &CleanFilename) -> Self {
        let secret = new_secret();
        let key = FileKey {
            org_id,
            container_id,
            secret: &secret,
        };
        Self::at(&key.to_string(), filename)
    }

    /// The place chosen with [`FilePlace::new`] at `path`, for the file the client calls
    /// `filename`.
    pub(crate) fn at(path: &str, filename: &CleanFilename) -> Self {
        let name = filename.as_str().to_owned();
        let extension = stored_extension(&name);
        let secret = path.rsplit('/').next().unwrap_or(path);
        let stored_name = format!("{secret}{extension}");
        // A stored name is an entry of an export as it is (`app::export`).
        debug_assert!(is_portable_path(&stored_name), "{stored_name:?}");
        Self {
            path: path.to_owned(),
            stored_name,
            name,
            extension,
        }
    }
}

impl App {
    /// The files uploaded to a board or wiki, oldest first, by the name its bodies give
    /// them: those no body or attachment shows any more too, until they are let go.
    ///
    /// # Errors
    ///
    /// Returns the store's error if the query fails.
    pub async fn files_of_container(
        &self,
        container_id: &str,
    ) -> Result<Vec<ListedFile>, AppError> {
        Ok(self
            .store()
            .get_files_of_container(container_id)
            .await?
            .into_iter()
            .map(|mut record| {
                record.name = record.name.nfc().collect();
                ListedFile::from(record)
            })
            .collect())
    }

    /// [`App::save_file_by`] where nobody is known to upload the file.
    ///
    /// # Errors
    ///
    /// As [`App::save_file_by`].
    #[cfg(any(test, feature = "test-util"))]
    pub async fn save_file(
        &self,
        reader: &mut (dyn AsyncRead + Send + Unpin),
        container_id: &str,
        filename: &str,
    ) -> Result<String, AppError> {
        let filename = CleanFilename::parse(filename)
            .map_err(|unfit| AppError::bad_request(format_args!("the name {unfit}")))?;
        self.save_file_by(reader, container_id, &filename, "").await
    }

    /// Stores an uploaded file via [`StreamingBlobSink`] with O(1) memory, atomic storage
    /// reservation, disk-spilled text capture, and blob deduplication.
    ///
    /// # Errors
    ///
    /// Returns `413` (`file_too_large`), `429` (`uploads_busy`), `507` (`storage_full`),
    /// or storage/database errors.
    pub async fn save_file_by(
        &self,
        reader: &mut (dyn AsyncRead + Send + Unpin),
        container_id: &str,
        filename: &CleanFilename,
        user_id: &str,
    ) -> Result<String, AppError> {
        let mut sink = StreamingBlobSink::begin(self.clone(), None, BlobCapture::Enabled).await?;
        let mut buf = vec![0_u8; 64 * 1024];
        loop {
            match reader.read(&mut buf).await {
                Ok(0) => break,
                Ok(n) => sink.write(&buf[..n]).await?,
                Err(error) => {
                    sink.abort().await;
                    return Err(AppError::internal(format_args!(
                        "unable to read upload stream: {error}"
                    )));
                }
            }
        }
        let outcome = sink.finish().await?;
        self.record_sink_file(outcome, container_id, filename, user_id)
            .await
    }

    /// Attaches a finalized [`SinkOutcome`] to `container_id` as a new `files` record.
    pub(crate) async fn record_sink_file(
        &self,
        outcome: SinkOutcome,
        container_id: &str,
        filename: &CleanFilename,
        user_id: &str,
    ) -> Result<String, AppError> {
        let extension = stored_extension(filename.as_str());
        let stored_name = format!("{}{extension}", new_secret());
        let extraction = extract_captured_upload(outcome.captured).await;
        let mut record = FileRecord {
            id: new_id(),
            container_id: container_id.to_owned(),
            stored_name: stored_name.clone(),
            name: filename.as_str().to_owned(),
            extension,
            size: outcome.blob.size,
            path: outcome.blob.path(),
            created_at: now_millis(),
            updated_at: None,
            version: 1,
            created_by: user_id.to_owned(),
            search_text: String::new(),
            search_text_extracted: false,
            search_text_truncated: false,
            blob_id: Some(outcome.blob.blob_id.clone()),
        };
        apply_text_extraction(&mut record, extraction);
        if let Err(error) = self.store().record_blob_file(&record, None).await {
            if let Ok(Some(path)) = self
                .store()
                .release_unattached_blob(&outcome.blob.blob_id, outcome.blob.size)
                .await
                && let Err(del_err) = self.files().delete(&path).await
            {
                tracing::warn!(%del_err, path, "failed to delete released unattached blob");
            }
            return Err(error.into());
        }
        Ok(stored_name)
    }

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

    /// The organization of a board, which the keys of its files begin with.
    pub(super) async fn org_of_container(&self, container_id: &str) -> Result<String, AppError> {
        self.store()
            .org_of_container(container_id)
            .await
            .map_err(|error| {
                if error.is_not_found() {
                    AppError::not_found("board")
                } else {
                    error.into()
                }
            })
    }

    /// A new key in the file storage for bytes of a file of `container_id`: where a
    /// version made by going back to an older one goes. A key says nothing of the
    /// file's name or extension.
    pub(super) async fn new_version_place(&self, container_id: &str) -> Result<String, AppError> {
        let org_id = self.org_of_container(container_id).await?;
        let secret = new_secret();
        let key = FileKey {
            org_id: &org_id,
            container_id,
            secret: &secret,
        };
        Ok(key.to_string())
    }

    /// Extracts searchable plain text from a stored object at `path` within
    /// [`MAX_EXTRACT_INPUT_BYTES`], reading as little of it as its [`ExtractionClass`]
    /// allows: nothing of a file without text (`.mp4`, `.png`, `.zip`), one whole read
    /// of a document (`.docx`, `.hwp`), and of any other file (`.pdf`, `.txt`, no
    /// extension) the first [`MAGIC_PREFIX_LEN`] bytes, then the whole only if they begin
    /// a ZIP or OLE2 container. A file too large to read is truncated only if it is a
    /// document by its extension or its header: a large `.pdf` has nothing left out.
    pub(super) async fn extract_stored_file_text(
        &self,
        path: &str,
        extension: &str,
        size: u64,
    ) -> StoredTextExtraction {
        let max_bytes = u64::try_from(MAX_EXTRACT_INPUT_BYTES).unwrap_or(u64::MAX);
        let prefix_len = u64::try_from(MAGIC_PREFIX_LEN).unwrap_or(8);
        if size < prefix_len {
            return StoredTextExtraction::Completed(ExtractedText::EMPTY);
        }
        match extraction_class(extension) {
            ExtractionClass::NoText => {
                return StoredTextExtraction::Completed(ExtractedText::EMPTY);
            }
            ExtractionClass::Document => {}
            ExtractionClass::Sniffed => {
                let Ok(head_stream) = self.files().read(path, Some(0..prefix_len)).await else {
                    return StoredTextExtraction::TransientFailure;
                };
                let ReadBounded::Bytes(head) =
                    read_stream_bounded(head_stream, MAGIC_PREFIX_LEN).await
                else {
                    return StoredTextExtraction::TransientFailure;
                };
                if !may_have_extractable_text(&head) {
                    return StoredTextExtraction::Completed(ExtractedText::EMPTY);
                }
            }
        }
        if size > max_bytes {
            return StoredTextExtraction::Completed(ExtractedText {
                text: String::new(),
                truncated: true,
            });
        }
        let Ok(full_stream) = self.files().read(path, None).await else {
            return StoredTextExtraction::TransientFailure;
        };
        match read_stream_bounded(full_stream, MAX_EXTRACT_INPUT_BYTES).await {
            ReadBounded::Bytes(bytes) => match extract_file_text_async_with_status(bytes).await {
                Ok(extracted) => StoredTextExtraction::Completed(extracted),
                Err(error) => {
                    tracing::warn!(%error, "stored file text extraction task failed");
                    StoredTextExtraction::TransientFailure
                }
            },
            ReadBounded::TooLarge => StoredTextExtraction::Completed(ExtractedText {
                text: String::new(),
                truncated: true,
            }),
            ReadBounded::IoError => StoredTextExtraction::TransientFailure,
        }
    }

    /// Returns the record of the file a board has under a stored name, or `None` if the
    /// board has no such file: there is none of that name, or it is another board's.
    ///
    /// # Errors
    ///
    /// Returns the store's error if the lookup fails.
    pub async fn file_record(
        &self,
        container_id: &str,
        stored_name: &str,
    ) -> Result<Option<FileRecord>, AppError> {
        if stored_name.is_empty() {
            return Ok(None);
        }
        let record = self
            .store()
            .get_file_record(container_id, stored_name)
            .await
            .found()?;
        Ok(record.map(|mut rec| {
            rec.name = rec.name.nfc().collect();
            rec
        }))
    }

    /// Checks that every image and file block of a body names a file of the board. The write
    /// that stores the body asks again of the files it makes a block show newly, and holds
    /// their records until it commits ([`fvoci_store::NewBodyFiles`]): a file collected in
    /// between refuses it the same way.
    ///
    /// # Errors
    ///
    /// Returns a bad request that names `body` for a node naming a file the board does not
    /// have, and the store's error if a lookup fails.
    pub async fn check_body_files(
        &self,
        container_id: &str,
        body: Option<&Body>,
    ) -> Result<(), AppError> {
        if self.has_body_files(container_id, body).await? {
            Ok(())
        } else {
            Err(BlockError::BodyFileNotOfContainer.into())
        }
    }

    /// Whether a board has the file of every image and file block of a body.
    ///
    /// # Errors
    ///
    /// Returns the store's error if a lookup fails.
    pub(crate) async fn has_body_files(
        &self,
        container_id: &str,
        body: Option<&Body>,
    ) -> Result<bool, AppError> {
        let Some(body) = body else {
            return Ok(true);
        };
        for file_id in body.file_ids() {
            if self.file_record(container_id, file_id).await?.is_none() {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Opens a board's file for reading, or returns `None` if the board has no file of
    /// that stored name or the file is gone from the storage.
    ///
    /// # Errors
    ///
    /// Returns a server error if the storage or the record lookup fails.
    pub(crate) async fn open_stored_file(
        &self,
        container_id: &str,
        stored_name: &str,
    ) -> Result<Option<crate::storage::FileStream>, AppError> {
        let Some(record) = self.file_record(container_id, stored_name).await? else {
            return Ok(None);
        };
        if !fvoci_model::is_storage_path(&record.path) {
            return Ok(None);
        }
        match self.files().read(&record.path, None).await {
            Ok(stream) => Ok(Some(stream)),
            Err(StorageError::NotFound(_) | StorageError::InvalidPath(_)) => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    /// Copies the files that duplicated blocks show or attach, and points each block at
    /// its copies.
    ///
    /// `container_id` is the board the blocks were copied from; `blocks` are the copies, as
    /// they are stored already, and are changed along with what is stored. The store left
    /// out of them the attachments whose file the board has no record of
    /// (`Store::drop_attachments_of_no_record`); an attachment whose file is the board's
    /// but could not be copied ends up naming no file, and the failure is logged, as the
    /// copy is stored already. The bodies pointed at their copies
    /// are part of the copy, not a change of it: a copy begins without versions of its
    /// body, as a copied page does. For blocks that are not stored yet, see
    /// [`App::copy_card_files_into`].
    ///
    /// # Errors
    ///
    /// Returns the store's error if the updated blocks cannot be written. Copy failures
    /// are logged and do not fail the call.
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
                deleted_fields: vec![OLD_ATTACHMENT_FILE_FIELD.to_owned()],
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

/// The record of a file of `container_id` of `size` bytes stored at `place`, made now,
/// that `user_id` uploaded (empty for nobody known).
pub(super) fn file_record(
    container_id: &str,
    place: FilePlace,
    size: u64,
    user_id: &str,
) -> FileRecord {
    let now = now_millis();
    FileRecord {
        id: new_id(),
        container_id: container_id.to_owned(),
        stored_name: place.stored_name,
        path: place.path,
        size: size_to_i64(size),
        name: place.name,
        extension: place.extension,
        created_at: now,
        updated_at: None,
        version: 1,
        created_by: user_id.to_owned(),
        search_text: String::new(),
        search_text_extracted: false,
        search_text_truncated: false,
        blob_id: None,
    }
}

enum ReadBounded {
    Bytes(Vec<u8>),
    TooLarge,
    IoError,
}

async fn read_stream_bounded(mut stream: FileStream, limit: usize) -> ReadBounded {
    let mut buf = Vec::new();
    while let Some(chunk) = stream.next().await {
        let Ok(bytes) = chunk else {
            return ReadBounded::IoError;
        };
        if buf.len().saturating_add(bytes.len()) > limit {
            return ReadBounded::TooLarge;
        }
        buf.extend_from_slice(&bytes);
    }
    ReadBounded::Bytes(buf)
}

/// Points the images and file blocks of a copied body at the copies of their files. One
/// whose file was not copied becomes an empty paragraph: it would show a file of
/// another board. `None` if that leaves no body.
fn rename_body_files(body: Body, new_file_names: &HashMap<String, String>) -> Option<Body> {
    body.with_files_renamed(|old| new_file_names.get(old).cloned())
}

/// The lower-cased extension of a name, with its leading dot, as kept in the record.
/// `.jpeg` is stored as `.jpg`.
pub(crate) fn stored_extension(name: &str) -> String {
    let extension = match name.rfind('.') {
        Some(index) => name[index..].to_lowercase(),
        None => String::new(),
    };
    // What ends up in a stored name and a path is plain: an extension with anything
    // else in it is dropped from the name, and so is a dot with nothing after it
    // (`report.`), which no system keeps at the end of a name. The record keeps the
    // client's name.
    let plain = (2..=MAX_EXTENSION_LENGTH).contains(&extension.len())
        && extension
            .bytes()
            .skip(1)
            .all(|byte| byte.is_ascii_alphanumeric());
    match extension.as_str() {
        _ if !plain => String::new(),
        ".jpeg" => ".jpg".to_owned(),
        _ => extension,
    }
}

/// The longest extension, dot included, that a stored name takes over from an upload.
const MAX_EXTENSION_LENGTH: usize = 17;

fn size_to_i64(size: u64) -> i64 {
    i64::try_from(size).unwrap_or(i64::MAX)
}

/// Returns a storage error as a not-found when it is one, so callers can tell a missing
/// file from a real failure.
impl From<StorageError> for AppError {
    fn from(error: StorageError) -> Self {
        match error {
            StorageError::NotFound(_) => {
                tracing::debug!(%error, "not found in the file storage");
                Self::not_found(FILE)
            }
            other => Self::internal(other),
        }
    }
}

#[cfg(test)]
mod tests;
