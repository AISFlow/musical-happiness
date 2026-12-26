//! Keyset-paginated timeline and tag queries for journals.

use fvoci_model::ellipsized;
use fvoci_model::journal::{
    JOURNAL_ENTRIES_MAX_LIMIT, JOURNAL_PREVIEW_TEXT_LENGTH, JOURNAL_TAGS_FIELD, JournalEntriesPage,
    JournalEntrySummary, JournalTagCount,
};
use serde_json::Value;

use super::JournalEntryFilter;
use crate::db::{Id, Row, Scope, Sql, Time};
use crate::{Store, StoreError};

impl Store {
    /// Lists live entries of `journal_id` in `(recorded_at DESC, id DESC)` order using
    /// bounded keyset pagination.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails, or [`StoreError::Corrupt`] if a
    /// stored row cannot be decoded.
    pub async fn list_journal_entries(
        &self,
        journal_id: &str,
        filter: &JournalEntryFilter<'_>,
    ) -> Result<JournalEntriesPage, StoreError> {
        let limit = usize::try_from(filter.limit.clamp(1, JOURNAL_ENTRIES_MAX_LIMIT)).unwrap_or(50);
        self.with_conn(async |scope| {
            let sql = timeline_query(scope, journal_id, filter, limit);
            let rows = scope.fetch_all(sql).await?;
            let has_more = rows.len() > limit;
            let mut entries = Vec::with_capacity(rows.len().min(limit));
            for row in rows.iter().take(limit) {
                entries.push(summary_from_row(row)?);
            }
            let (next_before_recorded_at, next_before_id) = if has_more {
                entries
                    .last()
                    .map_or((None, None), |e| (Some(e.recorded_at), Some(e.id.clone())))
            } else {
                (None, None)
            };
            Ok(JournalEntriesPage {
                entries,
                next_before_recorded_at,
                next_before_id,
                has_more,
            })
        })
        .await
    }

    /// Returns up to `limit` distinct normalized tags used in `journal_id`, ordered by
    /// descending live entry count then alphabetically.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    pub async fn list_journal_tags(
        &self,
        journal_id: &str,
        limit: u32,
    ) -> Result<Vec<JournalTagCount>, StoreError> {
        let limit = i64::from(limit.max(1));
        self.with_conn(async |scope| {
            let mut sql = scope.sql(
                "SELECT tag, CAST(COUNT(*) AS BIGINT) FROM journal_entry_tags \
                 WHERE container_id = ",
            );
            sql.bind(Id(journal_id))
                .push(" GROUP BY tag ORDER BY COUNT(*) DESC, tag ASC")
                .push_bind(" LIMIT ", limit);
            let mut tags = Vec::new();
            for row in &scope.fetch_all(sql).await? {
                let count = u32::try_from(row.int(1)?).map_err(|error| StoreError::Corrupt {
                    column: "count",
                    reason: error.to_string(),
                })?;
                tags.push(JournalTagCount {
                    tag: row.text(0)?,
                    count,
                });
            }
            Ok(tags)
        })
        .await
    }
}

fn timeline_query(
    scope: &Scope<'_>,
    journal_id: &str,
    filter: &JournalEntryFilter<'_>,
    limit: usize,
) -> Sql {
    let fetch_limit = i64::try_from(limit.saturating_add(1)).unwrap_or(101);
    let mut sql = scope.sql(
        "SELECT b.id, b.container_id, b.title, je.recorded_at, b.fields, \
         left(COALESCE(b.body_text, ''), 241), b.body_tasks_total, b.body_tasks_done, \
         (b.body IS NOT NULL), b.created_by, b.modified_by, b.created_at, b.updated_at, \
         COALESCE((SELECT CAST(COUNT(*) AS BIGINT) FROM wiki_revision_seals AS s \
         WHERE s.block_id = b.id",
    );
    sql.push(&scope.same_organization(&[("s", "b")]))
        .push(
            "), 0) FROM journal_entries AS je \
             JOIN blocks AS b ON b.id = je.entry_id",
        )
        .push(&scope.same_organization(&[("b", "je")]))
        .push_bind(" WHERE je.container_id = ", Id(journal_id));
    if let Some(from) = filter.from {
        sql.push_bind(" AND je.recorded_at >= ", Time(from));
    }
    if let Some(to) = filter.to {
        sql.push_bind(" AND je.recorded_at <= ", Time(to));
    }
    if let (Some(before_ts), Some(before_id)) = (filter.before_recorded_at, filter.before_id) {
        sql.push_bind(" AND (je.recorded_at, je.entry_id) < (", Time(before_ts))
            .push_bind(", ", Id(before_id))
            .push(")");
    }
    if let Some(tag) = filter.tag {
        sql.push(
            " AND EXISTS (SELECT 1 FROM journal_entry_tags AS t \
             WHERE t.container_id = je.container_id AND t.entry_id = je.entry_id",
        )
        .push(&scope.same_organization(&[("t", "je")]))
        .push_bind(" AND t.tag = ", tag)
        .push(")");
    }
    sql.push(" ORDER BY je.recorded_at DESC, je.entry_id DESC")
        .push_bind(" LIMIT ", fetch_limit);
    sql
}

fn summary_from_row(row: &Row) -> Result<JournalEntrySummary, StoreError> {
    let fields = row.json_map(4, "fields")?;
    let tags = fields
        .0
        .get(JOURNAL_TAGS_FIELD)
        .and_then(Value::as_array)
        .map_or_default(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        });
    let preview_raw = row.text(5)?;
    let count = |idx: usize, col: &'static str| -> Result<u32, StoreError> {
        u32::try_from(row.int(idx)?).map_err(|error| StoreError::Corrupt {
            column: col,
            reason: error.to_string(),
        })
    };
    Ok(JournalEntrySummary {
        id: row.id(0)?,
        journal_id: row.id(1)?,
        title: row.text(2)?,
        recorded_at: row.time(3)?,
        tags,
        preview_text: ellipsized(&preview_raw, JOURNAL_PREVIEW_TEXT_LENGTH),
        tasks_total: count(6, "body_tasks_total")?,
        tasks_done: count(7, "body_tasks_done")?,
        has_body: row.bool(8)?,
        created_by: row.opt_id(9)?.unwrap_or_default(),
        modified_by: row.opt_id(10)?.unwrap_or_default(),
        created_at: row.time(11)?,
        updated_at: row.time(12)?,
        seal_count: count(13, "seal_count")?,
    })
}
