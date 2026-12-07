//! Append-only immutable ELN revision seals (`wiki_revision_seals`) and the counter-signs
//! of reviewers (`wiki_revision_seal_signoffs`).

use std::collections::{HashMap, HashSet};

use fvoci_model::lower_hex;
use fvoci_model::wiki_seal::{
    MAX_SEALS_PER_PAGE, SEAL_LIST_MAX, SealSignOff, SealedAttachment, WikiRevisionSeal,
};

use crate::Store;
use crate::containers;
use crate::db::{Id, Ids, Param, Scope, Time};
use crate::error::StoreError;

const SEAL_COLUMNS: &str = "SELECT id, wiki_id, block_id, version, content_sha256, \
     attachments, sealed_by, sealed_at, note FROM wiki_revision_seals WHERE block_id = ";

/// A file a revision's body refers to, as its newest version is now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RevisionAttachment {
    /// Stored filename inside the container (`files.name`).
    pub stored_name: String,
    /// The file (`files.id`).
    pub file_id: String,
    /// The file's newest version (`files.version`).
    pub version: i64,
    /// Storage object path (`files.path`).
    pub path: String,
    /// The blob holding the bytes, or `None` for a file stored outside the blob store.
    pub blob_id: Option<String>,
    /// Lowercase hex SHA-256 from `blobs.sha256` when blob-backed.
    pub blob_sha256: Option<String>,
}

/// Where the bytes of a sealed attachment are now ([`Store::sealed_attachment_bytes`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SealedBytes {
    /// In the organization's blob store under the sealed SHA-256.
    Blob,
    /// At this storage path, outside the blob store: to hash again.
    Loose(String),
    /// Nowhere the organization keeps them.
    Missing,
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
    /// The file versions the revision shows, each still kept when the seal is made.
    pub attachments: &'a [SealedAttachment],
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
    /// The wiki or the target `body_versions` row does not exist.
    VersionNotFound,
    /// A file version the seal names is kept no more: a newer version of the file was
    /// written and the older one pruned since the attachments were read.
    AttachmentsChanged,
    /// The page holds [`MAX_SEALS_PER_PAGE`] seals already.
    LimitReached,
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
    /// The files `stored_names` of `container_id` as their newest versions are, with the
    /// `blobs.sha256` of those that are blob-backed, ordered by stored name.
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
                "SELECT f.name, f.id, f.version, f.path, f.blob_id, b.sha256 FROM files AS f \
                 LEFT JOIN blobs AS b ON b.org_id = f.org_id AND b.blob_id = f.blob_id \
                 WHERE f.container_id = ",
            );
            sql.bind(Id(container_id))
                .push(" AND f.name IN (")
                .bind_list(stored_names.iter().copied())
                .push(") ORDER BY f.name");
            let mut out = Vec::new();
            for row in scope.fetch_all(sql).await? {
                let raw_sha = row.bytes(5)?;
                out.push(RevisionAttachment {
                    stored_name: row.text(0)?,
                    file_id: row.id(1)?,
                    version: row.int(2)?,
                    path: row.text(3)?,
                    blob_id: row.opt_id(4)?,
                    blob_sha256: (raw_sha.len() == 32).then(|| lower_hex(&raw_sha)),
                });
            }
            Ok(out)
        })
        .await
    }

    /// Inserts an append-only immutable seal for a kept wiki revision if not yet sealed.
    ///
    /// Holds the wiki as every write that prunes body or file versions does
    /// (`containers::lock_container`), before it looks at what it seals: a prune either
    /// committed first, and the version or file version is found gone here, or waits for
    /// this transaction and then sees the seal, and the row of `wiki_revision_seal_files`
    /// stored with it for each file version it names.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] on database failure.
    pub async fn create_wiki_revision_seal(
        &self,
        seal: &NewRevisionSeal<'_>,
    ) -> Result<CreateSealOutcome, StoreError> {
        self.transaction(async |scope| {
            if !containers::lock_container(scope, seal.wiki_id).await? {
                return Ok(CreateSealOutcome::VersionNotFound);
            }
            if let Some(refused) = seal_refusal(scope, seal).await? {
                return Ok(refused);
            }
            let mut ins = scope.sql(
                "INSERT INTO wiki_revision_seals \
                 (id, wiki_id, block_id, version, content_sha256, attachments, \
                  sealed_by, sealed_at, note) VALUES (",
            );
            ins.bind(Id(seal.id))
                .push_bind(", ", Id(seal.wiki_id))
                .push_bind(", ", Id(seal.block_id))
                .push_bind(", ", seal.version)
                .push_bind(", ", seal.content_sha256)
                .push_bind(", ", Param::jsonb(&seal.attachments)?)
                .push_bind(", ", Id(seal.sealed_by))
                .push_bind(", ", Time(seal.sealed_at))
                .push_bind(", ", seal.note)
                .push(") ON CONFLICT (org_id, block_id, version) DO NOTHING");
            if scope.execute(ins).await? == 0 {
                return Ok(CreateSealOutcome::AlreadySealed);
            }
            if !seal.attachments.is_empty() {
                let mut files = scope.sql(
                    "INSERT INTO wiki_revision_seal_files (seal_id, file_id, file_version) \
                     SELECT DISTINCT ",
                );
                files
                    .bind(Id(seal.id))
                    .push(", a.\"fileId\", a.\"fileVersion\" FROM jsonb_to_recordset(")
                    .bind(Param::jsonb(&seal.attachments)?)
                    .push(") AS a(\"fileId\" uuid, \"fileVersion\" bigint)");
                scope.execute(files).await?;
            }
            Ok(CreateSealOutcome::Created(Box::new(WikiRevisionSeal {
                id: seal.id.to_owned(),
                wiki_id: seal.wiki_id.to_owned(),
                page_id: seal.block_id.to_owned(),
                version: seal.version,
                content_sha256: seal.content_sha256.to_owned(),
                attachments: seal.attachments.to_vec(),
                sealed_by: seal.sealed_by.to_owned(),
                sealed_at: seal.sealed_at,
                note: seal.note.to_owned(),
                sign_offs: Vec::new(),
            })))
        })
        .await
    }

    /// One page of the seals of `block_id`, newest version first, with their
    /// counter-signs: those of versions below `before` when given, at most `limit`
    /// (clamped to `1..=`[`SEAL_LIST_MAX`]).
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] or [`StoreError::Corrupt`].
    pub async fn list_wiki_revision_seals(
        &self,
        block_id: &str,
        before: Option<i64>,
        limit: u32,
    ) -> Result<Vec<WikiRevisionSeal>, StoreError> {
        let limit = i64::from(limit.clamp(1, SEAL_LIST_MAX));
        self.with_conn(async |scope| {
            let mut sql = scope.sql(SEAL_COLUMNS);
            sql.bind(Id(block_id));
            if let Some(before) = before {
                sql.push_bind(" AND version < ", before);
            }
            sql.push_bind(" ORDER BY version DESC LIMIT ", limit);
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
            let mut sql = scope.sql(SEAL_COLUMNS);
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

    /// Where the bytes of each sealed attachment are now, in the order given: a blob of
    /// the organization with the sealed SHA-256 (content-addressed, so a later version of
    /// the file changes nothing), or the storage path of the sealed file version for a
    /// file outside the blob store.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] on query failure.
    pub async fn sealed_attachment_bytes(
        &self,
        attachments: &[SealedAttachment],
    ) -> Result<Vec<SealedBytes>, StoreError> {
        self.with_conn(async |scope| {
            let mut found = Vec::with_capacity(attachments.len());
            for attachment in attachments {
                found.push(sealed_bytes_of(scope, attachment).await?);
            }
            Ok(found)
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

/// Why `seal` cannot be made, asked with its wiki held: its body version is gone, the
/// version is sealed already, the page holds as many seals as it may, or a file
/// version it names was pruned.
async fn seal_refusal(
    scope: &mut Scope<'_>,
    seal: &NewRevisionSeal<'_>,
) -> Result<Option<CreateSealOutcome>, StoreError> {
    let mut check = scope.sql("SELECT 1 FROM body_versions WHERE block_id = ");
    check
        .bind(Id(seal.block_id))
        .push_bind(" AND version = ", seal.version);
    if !scope.exists(check).await? {
        return Ok(Some(CreateSealOutcome::VersionNotFound));
    }
    let mut count = scope.sql("SELECT count(*), COALESCE(bool_or(version = ");
    count
        .bind(seal.version)
        .push("), false) FROM wiki_revision_seals WHERE block_id = ")
        .bind(Id(seal.block_id));
    let (held, sealed_already) = match scope.fetch_optional(count).await? {
        Some(row) => (row.int(0)?, row.bool(1)?),
        None => (0, false),
    };
    if sealed_already {
        return Ok(Some(CreateSealOutcome::AlreadySealed));
    }
    if held >= MAX_SEALS_PER_PAGE {
        return Ok(Some(CreateSealOutcome::LimitReached));
    }
    if !attachments_kept(scope, seal.wiki_id, seal.attachments).await? {
        return Ok(Some(CreateSealOutcome::AttachmentsChanged));
    }
    Ok(None)
}

/// Whether every file version `attachments` names is still kept in `wiki_id`: as the
/// file's newest version, or as a row of its versions.
async fn attachments_kept(
    scope: &mut Scope<'_>,
    wiki_id: &str,
    attachments: &[SealedAttachment],
) -> Result<bool, StoreError> {
    if attachments.is_empty() {
        return Ok(true);
    }
    let file_ids: Vec<&str> = attachments.iter().map(|a| a.file_id.as_str()).collect();
    let mut sql = scope.sql("SELECT id, version, blob_id FROM files WHERE container_id = ");
    sql.bind(Id(wiki_id))
        .push(" AND id = ANY(")
        .bind(Ids(&file_ids))
        .push(
            ") UNION ALL SELECT file_id, version, blob_id FROM file_versions WHERE file_id = ANY(",
        )
        .bind(Ids(&file_ids))
        .push(")");
    let mut kept = HashSet::new();
    for row in scope.fetch_all(sql).await? {
        kept.insert((row.id(0)?, row.int(1)?, row.opt_id(2)?));
    }
    Ok(attachments.iter().all(|attachment| {
        kept.contains(&(
            attachment.file_id.clone(),
            attachment.file_version,
            attachment.blob_id.clone(),
        ))
    }))
}

async fn sealed_bytes_of(
    scope: &mut Scope<'_>,
    attachment: &SealedAttachment,
) -> Result<SealedBytes, StoreError> {
    if attachment.blob_id.is_some() {
        let Some(sha256) = sha256_bytes(&attachment.sha256) else {
            return Ok(SealedBytes::Missing);
        };
        let mut sql = scope.sql("SELECT 1 FROM blobs WHERE sha256 = ");
        sql.bind(Param::Bytes(sha256)).push(" AND ref_count > 0");
        return Ok(if scope.exists(sql).await? {
            SealedBytes::Blob
        } else {
            SealedBytes::Missing
        });
    }
    let mut sql = scope.sql("SELECT path FROM file_versions WHERE file_id = ");
    sql.bind(Id(&attachment.file_id))
        .push_bind(" AND version = ", attachment.file_version)
        .push(" UNION ALL SELECT path FROM files WHERE id = ")
        .bind(Id(&attachment.file_id))
        .push_bind(" AND version = ", attachment.file_version)
        .push(" LIMIT 1");
    Ok(match scope.fetch_optional(sql).await? {
        Some(row) => SealedBytes::Loose(row.text(0)?),
        None => SealedBytes::Missing,
    })
}

/// The 32 bytes a lowercase hex SHA-256 spells, if it spells them.
fn sha256_bytes(hex: &str) -> Option<Vec<u8>> {
    if hex.len() != 64 {
        return None;
    }
    (0..hex.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(hex.get(at..at + 2)?, 16).ok())
        .collect()
}

fn decode_seal_row(row: &crate::db::Row) -> Result<WikiRevisionSeal, StoreError> {
    let attachments: Vec<SealedAttachment> = serde_json::from_value(
        row.json(5, "wiki_revision_seals.attachments")?,
    )
    .map_err(|error| StoreError::Corrupt {
        column: "wiki_revision_seals.attachments",
        reason: error.to_string(),
    })?;
    Ok(WikiRevisionSeal {
        id: row.id(0)?,
        wiki_id: row.id(1)?,
        page_id: row.id(2)?,
        version: row.int(3)?,
        content_sha256: row.text(4)?,
        attachments,
        sealed_by: row.id(6)?,
        sealed_at: row.time(7)?,
        note: row.text(8)?,
        sign_offs: Vec::new(),
    })
}

/// Reads the counter-signs of `seals` in one statement, bound as one `uuid[]` whatever
/// the number of seals.
async fn attach_signoffs(
    scope: &mut Scope<'_>,
    seals: &mut [WikiRevisionSeal],
) -> Result<(), StoreError> {
    if seals.is_empty() {
        return Ok(());
    }
    let seal_ids: Vec<&str> = seals.iter().map(|seal| seal.id.as_str()).collect();
    let mut sql = scope.sql(
        "SELECT id, seal_id, reviewer_id, signed_at, note \
         FROM wiki_revision_seal_signoffs WHERE seal_id = ANY(",
    );
    sql.bind(Ids(&seal_ids))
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
