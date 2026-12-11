//! The index job's work in the store: which rows are stale and of which organizations
//! ([`Store::stale_search_groups`]), and a batch of one organization's at a time
//! ([`Store::index_stale`]), so that the job can take the organizations in turn and no
//! organization's backlog keeps another's rows waiting.
//!
//! A batch reads its rows without a lock, analyzes them on a thread for blocking work
//! outside any transaction, and writes each in a short transaction of its own, which
//! takes the row `FOR NO KEY UPDATE SKIP LOCKED` (no key of it changes, so that a
//! reference to a file, which holds it `FOR KEY SHARE`, does not wait for the job) and
//! writes it only if it is still the row that was read (`xmin`): a row a write holds or
//! changed since is passed over, for the write's own analysis or the next batch. A row
//! whose write fails is said back to the job ([`IndexBatch::failed`]), which leaves it
//! alone for a while: the rows after it go on.

use fvoci_analyzer::ANALYZER_VERSION;

use super::{JOB_BATCH_BYTES, JOB_BATCH_ROWS, Lexemes, MAX_INDEXED_BODY_BYTES, cut, push_vector};
use crate::Store;
use crate::db::{Id, Ids, RowLock};
use crate::error::StoreError;

/// What the index job analyzes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Indexed {
    /// The rows of the cards, pages, entries and units (`search_blocks`).
    Blocks,
    /// The names and texts of the files.
    Files,
}

impl Indexed {
    const fn table(self) -> &'static str {
        match self {
            Self::Blocks => "search_blocks",
            Self::Files => "files",
        }
    }

    const fn id(self) -> &'static str {
        match self {
            Self::Blocks => "block_id",
            Self::Files => "id",
        }
    }

    /// The title and the body the job analyzes, as SQL around one bound value: the
    /// title, and the body within that many characters (cut to as many bytes before
    /// it is analyzed): a block's whole, a file's name and the start of its text.
    const fn texts(self) -> [&'static str; 2] {
        match self {
            Self::Blocks => ["title, left(body, ", "::integer)"],
            Self::Files => ["original_name, left(search_text, ", "::integer)"],
        }
    }

    /// The bytes of what [`Self::texts`] reads, as a `bigint` in SQL around the same
    /// bound value, which reads no text (`octet_length` of a stored text is its size).
    const fn bytes(self) -> [&'static str; 2] {
        match self {
            Self::Blocks => [
                "(octet_length(title) + least(octet_length(body), ",
                "::integer))::bigint",
            ],
            Self::Files => [
                "(octet_length(original_name) + least(octet_length(search_text), ",
                "::integer))::bigint",
            ],
        }
    }
}

/// How much of a body or a file's text is read and analyzed, in bytes: twice what a
/// body is cut to, as a file's text is.
const FILE_TEXT_BYTES: usize = MAX_INDEXED_BODY_BYTES * 2;

/// The stale rows of one table and one organization, made by one version of the
/// analysis: 0 for rows never analyzed (a write past its transaction's budget, a file's
/// new name or text), an older one for what an older analyzer made.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct StaleGroup {
    /// The organization of the rows.
    pub org_id: String,
    /// What they are of.
    pub indexed: Indexed,
    /// The version of the analysis that made them.
    pub version: i32,
}

/// What a batch of the index job came to.
#[derive(Debug, Default)]
pub struct IndexBatch {
    /// The rows analyzed and written.
    pub analyzed: usize,
    /// The rows a write held, or changed since they were read: the next batch takes
    /// them, if the write did not analyze them itself.
    pub passed: usize,
    /// The rows whose write failed, by their identifiers, and why.
    pub failed: Vec<(String, StoreError)>,
}

impl IndexBatch {
    /// Whether the batch took no row: the group has none left but those passed over.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.analyzed == 0 && self.passed == 0 && self.failed.is_empty()
    }
}

/// A stale row as the batch read it.
#[derive(Debug)]
struct Read {
    id: String,
    /// The transaction that wrote the row as it was read: a row written since has
    /// another.
    xmin: String,
    title: String,
    body: String,
}

/// Takes the first of `sizes` (identifiers and bytes), at least one, while they come to
/// at most [`JOB_BATCH_BYTES`].
fn within_batch(sizes: Vec<(String, i64)>) -> Vec<String> {
    let mut bytes = 0_usize;
    let mut kept = Vec::new();
    for (id, size) in sizes {
        bytes = bytes.saturating_add(usize::try_from(size).unwrap_or(usize::MAX));
        if !kept.is_empty() && bytes > JOB_BATCH_BYTES {
            break;
        }
        kept.push(id);
    }
    kept
}

impl Store {
    /// Every organization's stale rows, by table and by the version that made them, in
    /// one order: what the index job is still to analyze. Read from the index of the
    /// versions (`…_analyzer_version_idx`) one entry a group, each the first past the
    /// one before: never as many as rows are stale, which after a new analyzer is all.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a statement fails.
    pub async fn stale_search_groups(&self) -> Result<Vec<StaleGroup>, StoreError> {
        self.with_conn(async |scope| {
            let mut groups = Vec::new();
            for indexed in [Indexed::Blocks, Indexed::Files] {
                let table = indexed.table();
                let mut sql = scope.sql([
                    "WITH RECURSIVE g (version, org_id) AS ((SELECT analyzer_version, org_id \
                     FROM ",
                    table,
                    " WHERE analyzer_version < ",
                ]);
                sql.bind(i64::from(ANALYZER_VERSION))
                    .push([
                        " ORDER BY analyzer_version, org_id LIMIT 1) UNION ALL \
                         SELECT n.analyzer_version, n.org_id FROM g CROSS JOIN LATERAL \
                         (SELECT s.analyzer_version, s.org_id FROM ",
                        table,
                        " AS s WHERE (s.analyzer_version, s.org_id) > (g.version, g.org_id) \
                         AND s.analyzer_version < ",
                    ])
                    .bind(i64::from(ANALYZER_VERSION))
                    .push(
                        " ORDER BY s.analyzer_version, s.org_id LIMIT 1) AS n) \
                         SELECT org_id, version::bigint FROM g",
                    );
                for row in scope.fetch_all(sql).await? {
                    let version = row.int(1)?;
                    groups.push(StaleGroup {
                        org_id: row.id(0)?,
                        indexed,
                        version: i32::try_from(version).map_err(|_| StoreError::Corrupt {
                            column: "analyzer_version",
                            reason: format!("{version} is no version"),
                        })?,
                    });
                }
            }
            groups.sort();
            Ok(groups)
        })
        .await
    }

    /// Analyzes a batch of the stale rows of `group`, past those of `leaving` (rows the
    /// job leaves alone for a while), each written as the module says. Returns what the
    /// batch came to; an empty one when the group has no row left to take.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the rows cannot be read; a row whose analysis
    /// or write fails is in [`IndexBatch::failed`].
    pub async fn index_stale(
        &self,
        group: &StaleGroup,
        leaving: &[&str],
    ) -> Result<IndexBatch, StoreError> {
        let rows = self.read_stale(group, leaving).await?;
        let texts: Vec<(String, String)> = rows
            .iter()
            .map(|row| (row.title.clone(), row.body.clone()))
            .collect();
        let analyzed = Lexemes::of_each(texts).await;
        let mut batch = IndexBatch::default();
        for (row, lexemes) in rows.iter().zip(analyzed) {
            let written = match lexemes {
                Ok(lexemes) => self.write_analyzed(group, row, &lexemes).await,
                Err(error) => Err(error),
            };
            match written {
                Ok(true) => batch.analyzed += 1,
                Ok(false) => batch.passed += 1,
                Err(error) => batch.failed.push((row.id.clone(), error)),
            }
        }
        Ok(batch)
    }

    /// The first stale rows of `group` past `leaving`, within the batch's bytes, read
    /// without a lock: their sizes first, then the text of those the batch takes.
    async fn read_stale(
        &self,
        group: &StaleGroup,
        leaving: &[&str],
    ) -> Result<Vec<Read>, StoreError> {
        let indexed = group.indexed;
        self.with_conn(async |scope| {
            let [before, after] = indexed.bytes();
            let mut sql = scope.sql(["SELECT ", indexed.id(), ", "]);
            sql.push_bind(before, i64::try_from(FILE_TEXT_BYTES).unwrap_or(i64::MAX))
                .push([after, " FROM ", indexed.table()])
                .push_bind(" WHERE org_id = ", Id(&group.org_id))
                .push_bind(" AND analyzer_version = ", i64::from(group.version))
                .push_bind([" AND NOT (", indexed.id(), " = ANY("], Ids(leaving))
                .push([")) ORDER BY ", indexed.id()])
                .push_bind(" LIMIT ", JOB_BATCH_ROWS);
            let sizes = scope
                .fetch_all(sql)
                .await?
                .iter()
                .map(|row| Ok((row.id(0)?, row.int(1)?)))
                .collect::<Result<Vec<_>, StoreError>>()?;
            let taken = within_batch(sizes);
            if taken.is_empty() {
                return Ok(Vec::new());
            }
            let [before, after] = indexed.texts();
            let mut sql = scope.sql(["SELECT ", indexed.id(), ", xmin::text, "]);
            sql.push_bind(before, i64::try_from(FILE_TEXT_BYTES).unwrap_or(i64::MAX))
                .push([after, " FROM ", indexed.table()])
                .push_bind(" WHERE org_id = ", Id(&group.org_id))
                .push_bind([" AND ", indexed.id(), " = ANY("], Ids(&taken))
                .push([") ORDER BY ", indexed.id()]);
            scope
                .fetch_all(sql)
                .await?
                .iter()
                .map(|row| {
                    Ok(Read {
                        id: row.id(0)?,
                        xmin: row.text(1)?,
                        title: row.text(2)?,
                        body: cut(&row.text(3)?, FILE_TEXT_BYTES).to_owned(),
                    })
                })
                .collect()
        })
        .await
    }

    /// Writes the vector of `lexemes` on `row` of `group`, in a transaction of its own,
    /// if the row is free and as it was read: `false` for one a write holds or changed.
    async fn write_analyzed(
        &self,
        group: &StaleGroup,
        row: &Read,
        lexemes: &Lexemes,
    ) -> Result<bool, StoreError> {
        let indexed = group.indexed;
        self.transaction(async |scope| {
            let skipping = scope.skipping_held(RowLock::NoKeyUpdate);
            let mut sql = scope.sql(["SELECT xmin::text FROM ", indexed.table()]);
            sql.push_bind(" WHERE org_id = ", Id(&group.org_id))
                .push_bind([" AND ", indexed.id(), " = "], Id(&row.id))
                .push_lock(skipping);
            let held: Option<String> = scope.first(sql).await?;
            if held.as_deref() != Some(row.xmin.as_str()) {
                return Ok(false);
            }
            let mut sql = scope.sql(["UPDATE ", indexed.table(), " SET search_vector = "]);
            sql.changing_no_access();
            push_vector(&mut sql, lexemes);
            sql.push_bind(", analyzer_version = ", i64::from(ANALYZER_VERSION))
                .push_bind(" WHERE org_id = ", Id(&group.org_id))
                .push_bind([" AND ", indexed.id(), " = "], Id(&row.id));
            scope.execute(sql).await?;
            Ok(true)
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_batch_takes_its_first_row_whatever_its_size_and_stops_at_its_bytes() {
        let size = |bytes: usize| -> (String, i64) {
            (String::new(), i64::try_from(bytes).expect("a size"))
        };
        assert_eq!(
            within_batch(vec![size(JOB_BATCH_BYTES * 2), size(1)]).len(),
            1
        );
        assert_eq!(
            within_batch(vec![
                size(JOB_BATCH_BYTES / 2),
                size(JOB_BATCH_BYTES / 2),
                size(1)
            ])
            .len(),
            2
        );
        assert_eq!(within_batch(Vec::new()), Vec::<String>::new());
    }
}
