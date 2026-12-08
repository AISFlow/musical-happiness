//! Wiki revision line-by-line Markdown diffing and immutable SHA-256 ELN revision sealing
//! (`연구노트 시점 봉인`) + reviewer/PI counter-sign (`점검자 확인`) + verification receipt.

mod attachments;
mod receipt;

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;
use std::time::Duration;

use fvoci_model::wiki_seal::{
    MAX_SEALS_PER_PAGE, SEAL_DIGEST_ALGORITHM, SEAL_DIGEST_VERSION, SealDigestInput, SealTimeError,
    SealVerification, WikiRevisionDiff, WikiRevisionSeal, canonical_body_json,
    compute_revision_seal_digest, format_sealed_at_rfc3339, validate_seal_note,
};
use fvoci_model::{Body, Capability, CleanFilename, new_id};
use fvoci_store::wiki_seals::{
    AddSignOffOutcome, CreateSealOutcome, NewRevisionSeal, NewSealSignOff,
};
use unicode_normalization::UnicodeNormalization as _;

use self::receipt::{ReceiptPlace, render_seal_receipt_html};

use super::App;
use super::body_markdown::{Names, body_to_markdown};
use crate::auth::now_millis;
use crate::error::{AppError, Reason};
use crate::file_text::compute_line_diff;

/// Maximum time a wiki revision diff waits for a concurrency permit before returning 503.
const DIFF_SEMAPHORE_WAIT: Duration = Duration::from_secs(3);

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

    /// One page of the immutable revision seals on `page_id`, newest version first: those
    /// of versions below `before` when given, at most `limit`. Read on every plan, so
    /// audit history stays readable after a plan change.
    ///
    /// # Errors
    ///
    /// Returns store errors.
    pub async fn list_page_revision_seals(
        &self,
        page_id: &str,
        before: Option<i64>,
        limit: u32,
    ) -> Result<Vec<WikiRevisionSeal>, AppError> {
        Ok(self
            .store()
            .list_wiki_revision_seals(page_id, before, limit)
            .await?)
    }

    /// Creates an immutable SHA-256 timestamp seal on a kept wiki page revision.
    ///
    /// Gated by resolved `Entitlements.can_seal_revisions` (`403 plan_limit` when `false`
    /// under `entitlements = on`; unlimited when `entitlements = off`).
    ///
    /// # Errors
    ///
    /// Returns `403 plan_limit`, `400` for invalid note, `404` if the revision does not
    /// exist, or `409` if already sealed, referencing a missing attachment, past
    /// [`MAX_SEALS_PER_PAGE`] (`seal_limit`), or an attachment's version was pruned
    /// while sealing.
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
        let org_id = self.seal_org_id()?;
        let (_, body) = self
            .store()
            .body_version(page_id, version)
            .await?
            .ok_or_else(|| AppError::not_found("version"))?;
        let attachments = self.attachments_to_seal(wiki_id, body.as_ref()).await?;
        if !attachments.missing.is_empty() {
            return Err(AppError::conflict(
                "cannot seal a revision referencing a missing attachment",
            ));
        }
        let sealed_at = now_millis();
        let body_json = canonical_body_json(body.as_ref());
        let digest = compute_revision_seal_digest(&SealDigestInput {
            org_id: &org_id,
            wiki_id,
            page_id,
            version,
            body_json: &body_json,
            attachments: &attachments.found,
            sealed_at,
            author_id: user_id,
        })
        .map_err(seal_time_error)?;
        let seal_id = new_id();
        let outcome = self
            .store()
            .create_wiki_revision_seal(&NewRevisionSeal {
                id: &seal_id,
                wiki_id,
                block_id: page_id,
                version,
                content_sha256: &digest,
                attachments: &attachments.found,
                sealed_by: user_id,
                sealed_at,
                note: &note,
            })
            .await?;
        match outcome {
            CreateSealOutcome::Created(seal) => Ok(*seal),
            CreateSealOutcome::AlreadySealed => {
                Err(AppError::conflict("this wiki revision is already sealed"))
            }
            CreateSealOutcome::VersionNotFound => Err(AppError::not_found("version")),
            CreateSealOutcome::AttachmentsChanged => Err(AppError::conflict(
                "an attachment of the revision changed while it was sealed; seal it again",
            )),
            CreateSealOutcome::LimitReached => Err(AppError::conflict(format_args!(
                "a page holds at most {MAX_SEALS_PER_PAGE} revision seals"
            ))
            .with_reason(Reason::SealLimit)),
        }
    }

    /// Deterministically verifies an existing seal against the stored revision body and
    /// the sealed file versions' bytes. Readable and verifiable across ALL tiers so audit
    /// integrity never degrades after a plan downgrade.
    ///
    /// # Errors
    ///
    /// Returns `404` if no seal exists for `(page_id, version)`, `500` for a seal time
    /// RFC3339 cannot write, or store/storage errors.
    pub async fn verify_page_revision_seal(
        &self,
        page_id: &str,
        version: i64,
    ) -> Result<SealVerification, AppError> {
        let seal = self
            .store()
            .get_wiki_revision_seal(page_id, version)
            .await?
            .ok_or_else(|| AppError::not_found("seal"))?;
        let sealed_at_rfc3339 =
            format_sealed_at_rfc3339(seal.sealed_at).map_err(seal_time_error)?;
        let org_id = self.seal_org_id()?;
        let body = self.store().body_version(page_id, version).await?;
        let attachments = self.sealed_attachments_now(&seal.attachments).await?;
        let computed_sha256 = match body {
            Some((_, body)) if attachments.missing.is_empty() => {
                let body_json = canonical_body_json(body.as_ref());
                Some(
                    compute_revision_seal_digest(&SealDigestInput {
                        org_id: &org_id,
                        wiki_id: &seal.wiki_id,
                        page_id: &seal.page_id,
                        version: seal.version,
                        body_json: &body_json,
                        attachments: &attachments.found,
                        sealed_at: seal.sealed_at,
                        author_id: &seal.sealed_by,
                    })
                    .map_err(seal_time_error)?,
                )
            }
            _ => None,
        };
        Ok(SealVerification {
            verified: computed_sha256.as_deref() == Some(seal.content_sha256.as_str()),
            expected_sha256: seal.content_sha256.clone(),
            computed_sha256,
            digest_algorithm: SEAL_DIGEST_ALGORITHM.to_owned(),
            digest_version: SEAL_DIGEST_VERSION.to_owned(),
            sealed_at_rfc3339,
            attachment_count: seal.attachments.len(),
            missing_attachments: attachments.missing,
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
    /// Returns `404` if not sealed, `500` for a time RFC3339 cannot write, or
    /// store/storage errors.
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
        let verification = self.verify_page_revision_seal(page_id, version).await?;
        let org_id = self.seal_org_id()?;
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
        let place = ReceiptPlace {
            org_id: &org_id,
            container_kind: wiki.kind,
            wiki_title: &wiki.title,
            page_title: &page.title,
        };
        let html = render_seal_receipt_html(&place, &verification, &names, language)
            .map_err(seal_time_error)?;
        let short_hash = verification
            .seal
            .content_sha256
            .get(..12)
            .unwrap_or(&verification.seal.content_sha256);
        let raw_name = format!("eln-seal-v{version}-{short_hash}.html");
        let filename = CleanFilename::parse(&raw_name).map_err(|error| {
            AppError::internal(format_args!("invalid receipt filename {raw_name}: {error}"))
        })?;
        Ok((filename, html))
    }
}

/// A seal time that RFC3339 cannot write: only a corrupt row or clock holds one.
fn seal_time_error(error: SealTimeError) -> AppError {
    AppError::internal(format_args!("revision seal time: {error}"))
}

/// The Markdown a diff compares: for people to read, never hashed.
fn canonical_markdown(body: Option<&Body>) -> String {
    let Some(body) = body else {
        return String::new();
    };
    body_to_markdown(body.document(), &Names::default())
        .markdown
        .nfc()
        .collect()
}
