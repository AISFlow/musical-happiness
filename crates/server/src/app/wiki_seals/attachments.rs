//! The attachments of a sealed revision: the file versions a body refers to when it is
//! sealed, and where their bytes are when the seal is verified.

use std::collections::BTreeSet;

use futures_util::StreamExt as _;
use fvoci_model::wiki_seal::SealedAttachment;
use fvoci_model::{Body, lower_hex};
use fvoci_store::wiki_seals::SealedBytes;
use sha2::{Digest as _, Sha256};

use crate::app::App;
use crate::error::AppError;
use crate::storage::StorageError;

/// The attachments of a revision as found: those whose bytes are there, and the stored
/// names of those that are not.
pub(super) struct FoundAttachments {
    pub(super) found: Vec<SealedAttachment>,
    pub(super) missing: Vec<String>,
}

impl App {
    /// The organization a seal's digest names: the one this handle reaches.
    pub(super) fn seal_org_id(&self) -> Result<String, AppError> {
        self.store()
            .tenant()
            .org_id()
            .ok_or_else(|| AppError::internal("a revision seal is made in an organization"))
    }

    /// The files `body` shows in `wiki_id`, each as its newest version is now, by stored
    /// name: the identity a seal keeps ([`SealedAttachment`]). A file outside the blob
    /// store is hashed from storage.
    pub(super) async fn attachments_to_seal(
        &self,
        wiki_id: &str,
        body: Option<&Body>,
    ) -> Result<FoundAttachments, AppError> {
        let names: Vec<&str> = body
            .map_or_else(Vec::new, Body::file_ids)
            .into_iter()
            .collect::<BTreeSet<&str>>()
            .into_iter()
            .collect();
        let heads = self.store().revision_attachments(wiki_id, &names).await?;
        let mut out = FoundAttachments {
            found: Vec::with_capacity(heads.len()),
            missing: Vec::new(),
        };
        for name in names {
            let Some(head) = heads.iter().find(|head| head.stored_name == name) else {
                out.missing.push(name.to_owned());
                continue;
            };
            let sha256 = match (&head.blob_id, &head.blob_sha256) {
                (Some(_), Some(sha)) => Some(sha.clone()),
                (Some(_), None) => None,
                (None, _) => self.hash_stored_file(&head.path).await?,
            };
            let Some(sha256) = sha256 else {
                out.missing.push(name.to_owned());
                continue;
            };
            out.found.push(SealedAttachment {
                name: name.to_owned(),
                file_id: head.file_id.clone(),
                file_version: head.version,
                blob_id: head.blob_id.clone(),
                sha256,
            });
        }
        Ok(out)
    }

    /// The sealed attachments whose bytes are kept still, with the SHA-256 they hash to
    /// now: a blob-backed one is found by its content address, one outside the blob
    /// store is hashed again from the sealed file version's path.
    pub(super) async fn sealed_attachments_now(
        &self,
        sealed: &[SealedAttachment],
    ) -> Result<FoundAttachments, AppError> {
        let places = self.store().sealed_attachment_bytes(sealed).await?;
        let mut out = FoundAttachments {
            found: Vec::with_capacity(sealed.len()),
            missing: Vec::new(),
        };
        for (attachment, place) in sealed.iter().zip(places) {
            let sha256 = match place {
                SealedBytes::Blob => Some(attachment.sha256.clone()),
                SealedBytes::Loose(path) => self.hash_stored_file(&path).await?,
                SealedBytes::Missing => None,
            };
            match sha256 {
                Some(sha256) => out.found.push(SealedAttachment {
                    sha256,
                    ..attachment.clone()
                }),
                None => out.missing.push(attachment.name.clone()),
            }
        }
        Ok(out)
    }

    /// The lowercase hex SHA-256 of the object at `path`, or `None` if storage has none.
    async fn hash_stored_file(&self, path: &str) -> Result<Option<String>, AppError> {
        let mut stream = match self.files().read(path, None).await {
            Ok(stream) => stream,
            Err(StorageError::NotFound(_)) => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        let mut hasher = Sha256::new();
        while let Some(chunk) = stream.next().await {
            hasher.update(&chunk?);
        }
        Ok(Some(lower_hex(&hasher.finalize())))
    }
}
