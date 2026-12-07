//! Append-only immutable ELN SHA-256 wiki revision seals (`wiki_revision_seals`) and
//! reviewer/PI counter-signs (`wiki_revision_seal_signoffs`).

use std::collections::HashMap;

use fvoci_model::lower_hex;
use fvoci_model::wiki_seal::{SealSignOff, WikiRevisionSeal};

use crate::Store;
use crate::db::{Id, Param, Scope, Time};
use crate::error::StoreError;

/// Attachment record resolved for canonical SHA-256 sealing or verification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RevisionAttachment {
    /// Stored filename inside the container (`files.name`).
    pub stored_name: String,
    /// Storage object path (`files.path`).
    pub path: String,
    /// Lowercase hex SHA-256 from `blobs.sha256` when blob-backed, or `None` for legacy files.
    pub blob_sha256: Option<String>,
}

/// Parameters for creating an immutable wiki revision seal.
#[derive(Debug, Clone, Copy)]
pub struct NewRevisionSeal<'a> {
    /// Generated seal `UUIDv7`.
    pub id: &'a str,
    /// Owning wiki container ID.
    pub wiki_id: &'a str,
    /// Sealed wiki page block ID.
    pub block_id: &'a str,
    /// Kept `body_versions.version` number.
    pub version: i64,
    /// Canonical lowercase 64-hex SHA-256 digest.
    pub content_sha256: &'a str,
    /// Lexicographically sorted attachment blob SHA-256 hex digests.
    pub attachment_digests: &'a [String],
    /// Sealing author user ID.
    pub sealed_by: &'a str,
    /// Seal timestamp in milliseconds since Unix epoch.
    pub sealed_at: i64,
    /// Validated bounded note (`<= 500` chars).
    pub note: &'a str,
}

/// Outcome of [`Store::create_wiki_revision_seal`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CreateSealOutcome {
    /// Seal row persisted.
    Created(Box<WikiRevisionSeal>),
    /// `(org_id, block_id, version)` is already sealed.
    AlreadySealed,
    /// The target `body_versions` row does not exist.
    VersionNotFound,
}

/// Parameters for appending an immutable reviewer/PI counter-sign.
#[derive(Debug, Clone, Copy)]
pub struct NewSealSignOff<'a> {
    /// Generated sign-off `UUIDv7`.
    pub id: &'a str,
    /// Target seal `UUIDv7`.
    pub seal_id: &'a str,
    /// Reviewer/PI user ID.
    pub reviewer_id: &'a str,
    /// Sign-off timestamp in milliseconds since Unix epoch.
    pub signed_at: i64,
    /// Validated bounded inspection note (`<= 500` chars).
    pub note: &'a str,
}

/// Outcome of [`Store::add_wiki_revision_seal_signoff`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AddSignOffOutcome {
    /// Counter-sign persisted.
    Signed(SealSignOff),
    /// This reviewer has already counter-signed this seal.
    AlreadySigned,
    /// Target seal does not exist in this organization.
    SealNotFound,
}

impl Store {
    /// Resolves `files` rows and optional `blobs.sha256` digests for `stored_names` within
    /// `container_id`, ordered deterministically by `files.name`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] on query failure.
    pub async fn revision_attachments(
        &self,
        container_id: &str,
        stored_names: &[&str],
    ) -> Result<Vec<RevisionAttachment>, StoreError> {
        if stored_names.is_empty() {
            return Ok(Vec::new());
        }
        self.with_conn(async |scope| {
            let mut sql = scope.sql(
                "SELECT f.name, f.path, b.sha256 FROM files AS f \
                 LEFT JOIN blobs AS b ON b.org_id = f.org_id AND b.blob_id = f.blob_id \
                 WHERE f.container_id = ",
            );
            sql.bind(Id(container_id))
                .push(" AND f.name IN (")
                .bind_list(stored_names.iter().copied())
                .push(") ORDER BY f.name");
            let mut out = Vec::new();
            for row in scope.fetch_all(sql).await? {
                let raw_sha = row.bytes(2)?;
                let blob_sha256 = (raw_sha.len() == 32).then(|| lower_hex(&raw_sha));
                out.push(RevisionAttachment {
                    stored_name: row.text(0)?,
                    path: row.text(1)?,
                    blob_sha256,
                });
            }
            Ok(out)
        })
        .await
    }

    /// Inserts an append-only immutable seal for a kept wiki revision if not yet sealed.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] on database failure.
    pub async fn create_wiki_revision_seal(
        &self,
        seal: &NewRevisionSeal<'_>,
    ) -> Result<CreateSealOutcome, StoreError> {
        self.transaction(async |scope| {
            let mut check = scope.sql("SELECT 1 FROM body_versions WHERE block_id = ");
            check
                .bind(Id(seal.block_id))
                .push_bind(" AND version = ", seal.version);
            if !scope.exists(check).await? {
                return Ok(CreateSealOutcome::VersionNotFound);
            }
            let mut ins = scope.sql(
                "INSERT INTO wiki_revision_seals \
                 (id, wiki_id, block_id, version, content_sha256, attachment_digests, \
                  sealed_by, sealed_at, note) VALUES (",
            );
            ins.bind(Id(seal.id))
                .push_bind(", ", Id(seal.wiki_id))
                .push_bind(", ", Id(seal.block_id))
                .push_bind(", ", seal.version)
                .push_bind(", ", seal.content_sha256)
                .push_bind(", ", Param::jsonb(&seal.attachment_digests)?)
                .push_bind(", ", Id(seal.sealed_by))
                .push_bind(", ", Time(seal.sealed_at))
                .push_bind(", ", seal.note)
                .push(") ON CONFLICT (org_id, block_id, version) DO NOTHING");
            if scope.execute(ins).await? == 0 {
                return Ok(CreateSealOutcome::AlreadySealed);
            }
            Ok(CreateSealOutcome::Created(Box::new(WikiRevisionSeal {
                id: seal.id.to_owned(),
                wiki_id: seal.wiki_id.to_owned(),
                page_id: seal.block_id.to_owned(),
                version: seal.version,
                content_sha256: seal.content_sha256.to_owned(),
                attachment_digests: seal.attachment_digests.to_vec(),
                sealed_by: seal.sealed_by.to_owned(),
                sealed_at: seal.sealed_at,
                note: seal.note.to_owned(),
                sign_offs: Vec::new(),
            })))
        })
        .await
    }

    /// Lists all revision seals for `block_id`, newest version first, with all counter-signs.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] or [`StoreError::Corrupt`].
    pub async fn list_wiki_revision_seals(
        &self,
        block_id: &str,
    ) -> Result<Vec<WikiRevisionSeal>, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope.sql(
                "SELECT id, wiki_id, block_id, version, content_sha256, attachment_digests, \
                 sealed_by, sealed_at, note FROM wiki_revision_seals WHERE block_id = ",
            );
            sql.bind(Id(block_id)).push(" ORDER BY version DESC");
            let mut seals = Vec::new();
            for row in scope.fetch_all(sql).await? {
                seals.push(decode_seal_row(&row)?);
            }
            attach_signoffs(scope, &mut seals).await?;
            Ok(seals)
        })
        .await
    }

    /// Reads the revision seal (if any) for `(block_id, version)`, with all counter-signs.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] or [`StoreError::Corrupt`].
    pub async fn get_wiki_revision_seal(
        &self,
        block_id: &str,
        version: i64,
    ) -> Result<Option<WikiRevisionSeal>, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope.sql(
                "SELECT id, wiki_id, block_id, version, content_sha256, attachment_digests, \
                 sealed_by, sealed_at, note FROM wiki_revision_seals WHERE block_id = ",
            );
            sql.bind(Id(block_id)).push_bind(" AND version = ", version);
            let Some(row) = scope.fetch_optional(sql).await? else {
                return Ok(None);
            };
            let mut seals = vec![decode_seal_row(&row)?];
            attach_signoffs(scope, &mut seals).await?;
            Ok(seals.pop())
        })
        .await
    }

    /// Appends an immutable reviewer/PI counter-sign for `signoff.seal_id`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] on database failure.
    pub async fn add_wiki_revision_seal_signoff(
        &self,
        signoff: &NewSealSignOff<'_>,
    ) -> Result<AddSignOffOutcome, StoreError> {
        self.transaction(async |scope| {
            let mut exists = scope.sql("SELECT 1 FROM wiki_revision_seals WHERE id = ");
            exists.bind(Id(signoff.seal_id));
            if !scope.exists(exists).await? {
                return Ok(AddSignOffOutcome::SealNotFound);
            }
            let mut ins = scope.sql(
                "INSERT INTO wiki_revision_seal_signoffs \
                 (id, seal_id, reviewer_id, signed_at, note) VALUES (",
            );
            ins.bind(Id(signoff.id))
                .push_bind(", ", Id(signoff.seal_id))
                .push_bind(", ", Id(signoff.reviewer_id))
                .push_bind(", ", Time(signoff.signed_at))
                .push_bind(", ", signoff.note)
                .push(") ON CONFLICT (org_id, seal_id, reviewer_id) DO NOTHING");
            if scope.execute(ins).await? == 0 {
                return Ok(AddSignOffOutcome::AlreadySigned);
            }
            Ok(AddSignOffOutcome::Signed(SealSignOff {
                id: signoff.id.to_owned(),
                reviewer_id: signoff.reviewer_id.to_owned(),
                signed_at: signoff.signed_at,
                note: signoff.note.to_owned(),
            }))
        })
        .await
    }
}

fn decode_seal_row(row: &crate::db::Row) -> Result<WikiRevisionSeal, StoreError> {
    let attachment_digests: Vec<String> = serde_json::from_value(
        row.json(5, "wiki_revision_seals.attachment_digests")?,
    )
    .map_err(|error| StoreError::Corrupt {
        column: "wiki_revision_seals.attachment_digests",
        reason: error.to_string(),
    })?;
    Ok(WikiRevisionSeal {
        id: row.id(0)?,
        wiki_id: row.id(1)?,
        page_id: row.id(2)?,
        version: row.int(3)?,
        content_sha256: row.text(4)?,
        attachment_digests,
        sealed_by: row.id(6)?,
        sealed_at: row.time(7)?,
        note: row.text(8)?,
        sign_offs: Vec::new(),
    })
}

async fn attach_signoffs(
    scope: &mut Scope<'_>,
    seals: &mut [WikiRevisionSeal],
) -> Result<(), StoreError> {
    if seals.is_empty() {
        return Ok(());
    }
    let mut sql = scope.sql(
        "SELECT id, seal_id, reviewer_id, signed_at, note \
         FROM wiki_revision_seal_signoffs WHERE seal_id IN (",
    );
    sql.bind_list(seals.iter().map(|s| Id(&s.id)))
        .push(") ORDER BY signed_at ASC, id ASC");
    let mut by_seal: HashMap<String, Vec<SealSignOff>> = HashMap::new();
    for row in scope.fetch_all(sql).await? {
        let seal_id = row.id(1)?;
        by_seal.entry(seal_id).or_default().push(SealSignOff {
            id: row.id(0)?,
            reviewer_id: row.id(2)?,
            signed_at: row.time(3)?,
            note: row.text(4)?,
        });
    }
    for seal in seals {
        if let Some(list) = by_seal.remove(&seal.id) {
            seal.sign_offs = list;
        }
    }
    Ok(())
}
