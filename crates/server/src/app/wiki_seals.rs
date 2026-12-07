//! Wiki revision line-by-line Markdown diffing and immutable SHA-256 ELN revision sealing
//! (`연구노트 시점 봉인`) + reviewer/PI counter-sign (`점검자 확인`) + verification receipt.

mod receipt;

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;
use std::time::Duration;

use fvoci_model::wiki_seal::{
    SEAL_DIGEST_ALGORITHM, SEAL_DIGEST_VERSION, SealVerification, WikiRevisionDiff,
    WikiRevisionSeal, compute_revision_seal_digest, format_sealed_at_rfc3339, validate_seal_note,
};
use fvoci_model::{Body, Capability, CleanFilename, lower_hex, new_id};
use fvoci_store::wiki_seals::{
    AddSignOffOutcome, CreateSealOutcome, NewRevisionSeal, NewSealSignOff,
};
use sha2::{Digest as _, Sha256};
use unicode_normalization::UnicodeNormalization as _;

use self::receipt::render_seal_receipt_html;

use super::App;
use super::body_markdown::{Names, body_to_markdown};
use crate::auth::now_millis;
use crate::error::AppError;
use crate::file_text::compute_line_diff;
use crate::storage::StorageError;

/// Maximum time a wiki revision diff waits for a concurrency permit before returning 503.
const DIFF_SEMAPHORE_WAIT: Duration = Duration::from_secs(3);

/// Resolved canonical Markdown and sorted attachment SHA-256 digests for a revision.
struct RevisionDigestInputs {
    markdown: String,
    attachment_digests: Vec<String>,
    missing_attachments: Vec<String>,
}

impl App {
    /// Computes a bounded unified line-by-line Markdown diff between two kept revisions of
    /// a wiki page stored in PostgreSQL `body_versions`.
    ///
    /// # Errors
    ///
    /// Returns 404 if either version does not exist, 503 if diff concurrency permits are
    /// saturated, or 500 on store/worker failure.
    pub async fn diff_page_body_versions(
        &self,
        page_id: &str,
        from_version: i64,
        to_version: i64,
    ) -> Result<WikiRevisionDiff, AppError> {
        let (_, from_body) = self
            .store()
            .body_version(page_id, from_version)
            .await?
            .ok_or_else(|| AppError::not_found("version"))?;
        let (_, to_body) = self
            .store()
            .body_version(page_id, to_version)
            .await?
            .ok_or_else(|| AppError::not_found("version"))?;
        if from_version == to_version {
            return Ok(WikiRevisionDiff {
                from_version,
                to_version,
                truncated: false,
                added_lines: 0,
                removed_lines: 0,
                hunks: Vec::new(),
            });
        }
        let permit = tokio::time::timeout(
            DIFF_SEMAPHORE_WAIT,
            Arc::clone(&self.inner.file_version_diffs).acquire_owned(),
        )
        .await
        .map_err(|_| {
            AppError::service_unavailable("too many revision diffs are running; try again later")
        })?
        .map_err(|_| AppError::service_unavailable("revision diff service is unavailable"))?;

        let from_md = canonical_markdown(from_body.as_ref());
        let to_md = canonical_markdown(to_body.as_ref());
        let summary = tokio::task::spawn_blocking(move || {
            let result = compute_line_diff(&from_md, &to_md);
            drop(permit);
            result
        })
        .await
        .map_err(|error| {
            tracing::error!(%error, page_id, "wiki revision diff worker failed");
            AppError::internal("wiki revision diff failed")
        })?;
        Ok(WikiRevisionDiff {
            from_version,
            to_version,
            truncated: summary.truncated,
            added_lines: summary.added_lines,
            removed_lines: summary.removed_lines,
            hunks: summary.hunks,
        })
    }

    /// Lists all immutable revision seals on `page_id` across all tiers (audit integrity
    /// remains readable regardless of plan changes).
    ///
    /// # Errors
    ///
    /// Returns store errors.
    pub async fn list_page_revision_seals(
        &self,
        page_id: &str,
    ) -> Result<Vec<WikiRevisionSeal>, AppError> {
        Ok(self.store().list_wiki_revision_seals(page_id).await?)
    }

    /// Creates an immutable SHA-256 timestamp seal on a kept wiki page revision.
    ///
    /// Gated by resolved `Entitlements.can_seal_revisions` (`403 plan_limit` when `false`
    /// under `entitlements = on`; unlimited when `entitlements = off`).
    ///
    /// # Errors
    ///
    /// Returns `403 plan_limit`, `400` for invalid note, `404` if the revision does not
    /// exist, or `409` if already sealed or referencing a missing attachment.
    pub async fn seal_page_body_version(
        &self,
        wiki_id: &str,
        page_id: &str,
        version: i64,
        user_id: &str,
        raw_note: &str,
    ) -> Result<WikiRevisionSeal, AppError> {
        if !self.entitlements().await?.can_seal_revisions {
            return Err(AppError::plan_limit(Capability::CanSealRevisions));
        }
        let note = validate_seal_note(raw_note)
            .map_err(|error| AppError::bad_request(error.to_string()).with_field("note"))?;
        let (_, body) = self
            .store()
            .body_version(page_id, version)
            .await?
            .ok_or_else(|| AppError::not_found("version"))?;
        let inputs = self.revision_digest_inputs(wiki_id, body.as_ref()).await?;
        if !inputs.missing_attachments.is_empty() {
            return Err(AppError::conflict(
                "cannot seal a revision referencing a missing attachment",
            ));
        }
        let sealed_at = now_millis();
        let digest = compute_revision_seal_digest(
            &inputs.markdown,
            &inputs.attachment_digests,
            sealed_at,
            user_id,
        );
        let seal_id = new_id();
        match self
            .store()
            .create_wiki_revision_seal(&NewRevisionSeal {
                id: &seal_id,
                wiki_id,
                block_id: page_id,
                version,
                content_sha256: &digest,
                attachment_digests: &inputs.attachment_digests,
                sealed_by: user_id,
                sealed_at,
                note: &note,
            })
            .await?
        {
            CreateSealOutcome::Created(seal) => Ok(*seal),
            CreateSealOutcome::AlreadySealed => {
                Err(AppError::conflict("this wiki revision is already sealed"))
            }
            CreateSealOutcome::VersionNotFound => Err(AppError::not_found("version")),
        }
    }

    /// Deterministically verifies an existing seal against live stored revision content and
    /// attachments. Readable and verifiable across ALL tiers so audit integrity never
    /// degrades after a plan downgrade.
    ///
    /// # Errors
    ///
    /// Returns `404` if no seal exists for `(page_id, version)`, or store/storage errors.
    pub async fn verify_page_revision_seal(
        &self,
        wiki_id: &str,
        page_id: &str,
        version: i64,
    ) -> Result<SealVerification, AppError> {
        let seal = self
            .store()
            .get_wiki_revision_seal(page_id, version)
            .await?
            .ok_or_else(|| AppError::not_found("seal"))?;
        let sealed_at_rfc3339 = format_sealed_at_rfc3339(seal.sealed_at);
        let Some((_, body)) = self.store().body_version(page_id, version).await? else {
            return Ok(SealVerification {
                verified: false,
                expected_sha256: seal.content_sha256.clone(),
                computed_sha256: None,
                digest_algorithm: SEAL_DIGEST_ALGORITHM.to_owned(),
                digest_version: SEAL_DIGEST_VERSION.to_owned(),
                sealed_at_rfc3339,
                attachment_count: seal.attachment_digests.len(),
                missing_attachments: Vec::new(),
                seal,
            });
        };
        let inputs = self.revision_digest_inputs(wiki_id, body.as_ref()).await?;
        let (computed_sha256, verified) = if inputs.missing_attachments.is_empty() {
            let computed = compute_revision_seal_digest(
                &inputs.markdown,
                &inputs.attachment_digests,
                seal.sealed_at,
                &seal.sealed_by,
            );
            let ok = computed == seal.content_sha256;
            (Some(computed), ok)
        } else {
            (None, false)
        };
        Ok(SealVerification {
            verified,
            expected_sha256: seal.content_sha256.clone(),
            computed_sha256,
            digest_algorithm: SEAL_DIGEST_ALGORITHM.to_owned(),
            digest_version: SEAL_DIGEST_VERSION.to_owned(),
            sealed_at_rfc3339,
            attachment_count: seal.attachment_digests.len(),
            missing_attachments: inputs.missing_attachments,
            seal,
        })
    }

    /// Appends an immutable reviewer/PI counter-sign (`점검자 확인`) on a sealed revision.
    ///
    /// Gated by `Entitlements.can_seal_revisions` and enforces reviewer separation
    /// (`reviewer_id != seal.sealed_by`).
    ///
    /// # Errors
    ///
    /// Returns `403 plan_limit`, `403` when the sealing author tries to counter-sign their
    /// own seal, `400` on invalid note, `404` if not sealed, or `409` if already signed.
    pub async fn counter_sign_page_revision_seal(
        &self,
        page_id: &str,
        version: i64,
        reviewer_id: &str,
        raw_note: &str,
    ) -> Result<WikiRevisionSeal, AppError> {
        if !self.entitlements().await?.can_seal_revisions {
            return Err(AppError::plan_limit(Capability::CanSealRevisions));
        }
        let note = validate_seal_note(raw_note)
            .map_err(|error| AppError::bad_request(error.to_string()).with_field("note"))?;
        let seal = self
            .store()
            .get_wiki_revision_seal(page_id, version)
            .await?
            .ok_or_else(|| AppError::not_found("seal"))?;
        if seal.sealed_by == reviewer_id {
            return Err(AppError::forbidden(
                "the sealing author cannot counter-sign their own revision seal",
            ));
        }
        let signoff_id = new_id();
        let signed_at = now_millis();
        match self
            .store()
            .add_wiki_revision_seal_signoff(&NewSealSignOff {
                id: &signoff_id,
                seal_id: &seal.id,
                reviewer_id,
                signed_at,
                note: &note,
            })
            .await?
        {
            AddSignOffOutcome::Signed(_) => self
                .store()
                .get_wiki_revision_seal(page_id, version)
                .await?
                .ok_or_else(|| AppError::not_found("seal")),
            AddSignOffOutcome::AlreadySigned => Err(AppError::conflict(
                "this reviewer has already counter-signed this revision seal",
            )),
            AddSignOffOutcome::SealNotFound => Err(AppError::not_found("seal")),
        }
    }

    /// Generates a self-contained printable/downloadable HTML verification receipt for a
    /// sealed revision, readable across ALL tiers.
    ///
    /// # Errors
    ///
    /// Returns `404` if not sealed or store/storage errors.
    pub async fn page_revision_seal_receipt(
        &self,
        wiki_id: &str,
        page_id: &str,
        version: i64,
        viewer_id: &str,
        role: fvoci_model::WorkspaceRole,
        accept_language: Option<&str>,
    ) -> Result<(CleanFilename, String), AppError> {
        let language = self.language_for(viewer_id, accept_language).await?;
        let verification = self
            .verify_page_revision_seal(wiki_id, page_id, version)
            .await?;
        let wiki = self.store().get_container(wiki_id).await?;
        let page = self.store().get_block(page_id).await?;
        let mut user_ids: BTreeSet<String> = BTreeSet::new();
        user_ids.insert(verification.seal.sealed_by.clone());
        for signoff in &verification.seal.sign_offs {
            user_ids.insert(signoff.reviewer_id.clone());
        }
        let id_list: Vec<String> = user_ids.into_iter().collect();
        let users = self
            .users_in_workspace(viewer_id, &wiki.workspace_id, role, &id_list)
            .await?;
        let names: HashMap<String, String> = users
            .into_iter()
            .map(|u| {
                let label = if !u.display_name.trim().is_empty() {
                    u.display_name
                } else if !u.username.trim().is_empty() {
                    u.username
                } else {
                    u.id.clone()
                };
                (u.id, label)
            })
            .collect();
        let html =
            render_seal_receipt_html(&wiki.title, &page.title, &verification, &names, language);
        let short_hash = verification
            .seal
            .content_sha256
            .get(..12)
            .unwrap_or(&verification.seal.content_sha256);
        let raw_name = format!("eln-seal-v{version}-{short_hash}.html");
        let filename = CleanFilename::parse(&raw_name)
            .map_err(|_| AppError::internal("invalid receipt filename"))?;
        Ok((filename, html))
    }

    async fn revision_digest_inputs(
        &self,
        wiki_id: &str,
        body: Option<&Body>,
    ) -> Result<RevisionDigestInputs, AppError> {
        let markdown = canonical_markdown(body);
        let unique_files: BTreeSet<&str> = body
            .map_or_else(Vec::new, Body::file_ids)
            .into_iter()
            .collect();
        if unique_files.is_empty() {
            return Ok(RevisionDigestInputs {
                markdown,
                attachment_digests: Vec::new(),
                missing_attachments: Vec::new(),
            });
        }
        let names: Vec<&str> = unique_files.iter().copied().collect();
        let found = self.store().revision_attachments(wiki_id, &names).await?;
        let by_name: HashMap<&str, &fvoci_store::wiki_seals::RevisionAttachment> = found
            .iter()
            .map(|att| (att.stored_name.as_str(), att))
            .collect();
        let mut attachment_digests = Vec::with_capacity(names.len());
        let mut missing_attachments = Vec::new();
        for stored_name in names {
            let Some(att) = by_name.get(stored_name) else {
                missing_attachments.push(stored_name.to_owned());
                continue;
            };
            if let Some(sha) = &att.blob_sha256 {
                attachment_digests.push(sha.clone());
            } else {
                match self.hash_stored_file(&att.path).await? {
                    Some(sha) => attachment_digests.push(sha),
                    None => missing_attachments.push(stored_name.to_owned()),
                }
            }
        }
        attachment_digests.sort();
        Ok(RevisionDigestInputs {
            markdown,
            attachment_digests,
            missing_attachments,
        })
    }

    async fn hash_stored_file(&self, path: &str) -> Result<Option<String>, AppError> {
        use futures_util::StreamExt as _;
        let mut stream = match self.files().read(path, None).await {
            Ok(stream) => stream,
            Err(StorageError::NotFound(_)) => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        let mut hasher = Sha256::new();
        while let Some(chunk) = stream.next().await {
            let bytes = chunk?;
            hasher.update(&bytes);
        }
        Ok(Some(lower_hex(&hasher.finalize())))
    }
}

fn canonical_markdown(body: Option<&Body>) -> String {
    let Some(body) = body else {
        return String::new();
    };
    body_to_markdown(body.document(), &Names::default())
        .markdown
        .nfc()
        .collect()
}
