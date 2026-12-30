//! Files attached to boards: storing uploads, finding them again and copying them when
//! cards are duplicated. A file belongs to one board (`FileKey`), is fetched by stored name,
//! and is never served without a record on that board.

mod copies;
mod records;

use futures_util::StreamExt as _;
use fvoci_model::{
    BlockError, Body, CleanFilename, FileKey, FileRecord, ListedFile, is_portable_path, new_id,
};
use tokio::io::{AsyncRead, AsyncReadExt as _};
use unicode_normalization::UnicodeNormalization as _;

use super::App;
use super::blob_sink::{BlobCapture, StreamingBlobSink};
use crate::auth::now_millis;
use crate::auth::secret::new_secret;
use crate::error::{AppError, OrMissing};
use crate::file_text::{
    CapturedUpload, ExtractedText, ExtractionClass, MAGIC_PREFIX_LEN, MAX_EXTRACT_INPUT_BYTES,
    extract_file_text_async_with_status, extract_path_with_pdf_async, extract_pdf_bytes_async,
    extraction_class, is_pdf_prefix, may_have_extractable_text,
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
pub(super) async fn extract_captured_upload(
    app: &App,
    captured: CapturedUpload,
) -> StoredTextExtraction {
    match captured {
        CapturedUpload::Spilled(spill) => {
            let len = u64::try_from(spill.len()).unwrap_or(u64::MAX);
            match extract_path_with_pdf_async(app.pdf_extractor(), spill.path().to_path_buf(), len)
                .await
            {
                Ok(extracted) => StoredTextExtraction::Completed(extracted),
                Err(error) => {
                    tracing::warn!(%error, "attachment text extraction task failed");
                    StoredTextExtraction::TransientFailure
                }
            }
        }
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
    extension: String,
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
        sink.finish_file(container_id, filename, user_id).await
    }

    /// The organization of a board, which the keys of its files begin with.
    async fn org_of_container(&self, container_id: &str) -> Result<String, AppError> {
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
            ReadBounded::Bytes(bytes) if is_pdf_prefix(&bytes) => {
                match extract_pdf_bytes_async(self.pdf_extractor(), &bytes).await {
                    Ok(extracted) => StoredTextExtraction::Completed(extracted),
                    Err(error) => {
                        tracing::warn!(%error, "transient PDF text extraction failure");
                        StoredTextExtraction::TransientFailure
                    }
                }
            }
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
        match self.files().read_sized(&record.path, record.size).await {
            Ok(stream) => Ok(Some(stream)),
            Err(StorageError::NotFound(_) | StorageError::InvalidPath(_)) => Ok(None),
            Err(error) => Err(error.into()),
        }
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

mod storage_errors;

#[cfg(test)]
mod tests;
