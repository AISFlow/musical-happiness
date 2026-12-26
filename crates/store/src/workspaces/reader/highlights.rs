//! The highlights of a workspace's reader: seen by the workspace, changed by their
//! author alone. The FSRS card a highlight names is its author's: nobody else is told
//! of it ([`push_highlight_columns`]).

use fvoci_model::reader::{
    HighlightChange, MAX_HIGHLIGHTS_PER_ITEM, NewHighlight, ReaderHighlight,
};
use fvoci_model::{RefusalReason, Refusals, is_id, new_id};

use super::hold_reader;
use crate::Store;
use crate::db::{FromRow, Id, Param, Scope, Sql, Time};
use crate::error::StoreError;

/// Adds the columns of a highlight `rh` as [`ReaderHighlight`] reads them, for
/// `viewer`: whether it is theirs, and its card only if it is.
pub(super) fn push_highlight_columns(sql: &mut Sql, viewer: &str) {
    sql.push("rh.id, rh.item_id, rh.created_by, rh.created_by = ")
        .bind(Id(viewer))
        .push(
            ", rh.quote_text, rh.note, rh.color, CAST(rh.start_offset AS BIGINT), \
             CAST(rh.end_offset AS BIGINT), CASE WHEN rh.created_by = ",
        )
        .bind(Id(viewer))
        .push(" THEN rh.fsrs_card_id END, rh.created_at, rh.updated_at");
}

impl Store {
    /// Marks a passage of an item for `user_id`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the workspace has no such item, and
    /// [`StoreError::Refused`] past [`MAX_HIGHLIGHTS_PER_ITEM`] highlights of it.
    pub async fn add_reader_highlight(
        &self,
        (workspace_id, item_id, user_id): (&str, &str, &str),
        new: &NewHighlight,
        now: i64,
    ) -> Result<ReaderHighlight, StoreError> {
        if !is_id(workspace_id) || !is_id(item_id) || !is_id(user_id) {
            return Err(StoreError::not_found("reader item"));
        }
        self.transaction(async |scope| {
            let org = hold_reader(scope, workspace_id).await?;
            let mut sql = scope.sql("SELECT COUNT(*) FROM reader_items AS ri WHERE ri.id = ");
            sql.bind(Id(item_id))
                .push_bind(" AND ri.workspace_id = ", Id(workspace_id))
                .push_bind(" AND ri.org_id = ", org.clone());
            if scope.first::<i64>(sql).await?.unwrap_or(0) == 0 {
                return Err(StoreError::not_found("reader item"));
            }
            let mut sql = scope.sql("SELECT COUNT(*) FROM reader_highlights WHERE item_id = ");
            sql.bind(Id(item_id))
                .push_bind(" AND org_id = ", org.clone());
            let marked = scope.first::<i64>(sql).await?.unwrap_or(0);
            if u64::try_from(marked).unwrap_or(u64::MAX) >= MAX_HIGHLIGHTS_PER_ITEM {
                let mut refused = Refusals::new();
                refused.refuse(
                    "highlights",
                    RefusalReason::TooLong,
                    format!("an item has at most {MAX_HIGHLIGHTS_PER_ITEM} highlights"),
                );
                return Err(StoreError::Refused(refused));
            }
            let id = new_id();
            let mut sql = scope.sql(
                "INSERT INTO reader_highlights (id, org_id, workspace_id, item_id, created_by, \
                 quote_text, note, color, start_offset, end_offset, created_at, updated_at) \
                 VALUES (",
            );
            sql.changing_no_access()
                .bind(Id(&id))
                .push_bind(", ", org.clone())
                .push_bind(", ", Id(workspace_id))
                .push_bind(", ", Id(item_id))
                .push_bind(", ", Id(user_id))
                .push_bind(", ", new.quote_text.as_str())
                .push_bind(", ", new.note.as_str())
                .push_bind(", ", new.color.as_str())
                .push_bind(", ", i64::from(new.start_offset))
                .push_bind(", ", i64::from(new.end_offset))
                .push_bind(", ", Time(now))
                .push_bind(", ", Time(now))
                .push(")");
            scope.execute(sql).await?;
            highlight(scope, (workspace_id, item_id, &id), user_id, org).await
        })
        .await
    }

    /// One highlight of an item, as `viewer` sees it.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the item has no such highlight.
    pub async fn reader_highlight(
        &self,
        (workspace_id, item_id, highlight_id): (&str, &str, &str),
        viewer: &str,
    ) -> Result<ReaderHighlight, StoreError> {
        if ![workspace_id, item_id, highlight_id, viewer]
            .into_iter()
            .all(is_id)
        {
            return Err(StoreError::not_found("reader highlight"));
        }
        self.with_conn(async |scope| {
            let org = scope.org()?;
            highlight(scope, (workspace_id, item_id, highlight_id), viewer, org).await
        })
        .await
    }

    /// The highlights of the items `item_ids` of the workspace as `viewer` sees them, in
    /// the order of the items and of the text of each, and whether there are more: at
    /// most `rows` of them, and none after the one that takes their quotes and notes to
    /// `bytes`. The items' own text is not read.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the statement fails.
    pub async fn reader_highlights_of(
        &self,
        (workspace_id, viewer): (&str, &str),
        item_ids: &[&str],
        (rows, bytes): (u32, u32),
    ) -> Result<(Vec<ReaderHighlight>, bool), StoreError> {
        let ids = [workspace_id, viewer].into_iter();
        if item_ids.is_empty() || !ids.chain(item_ids.iter().copied()).all(is_id) {
            return Ok((Vec::new(), false));
        }
        self.with_conn(async |scope| {
            let mut sql = scope.sql("SELECT ");
            push_highlight_columns(&mut sql, viewer);
            sql.push(
                ", rh.marked FROM (SELECT h.*, asked.place, count(*) OVER () AS marked, \
                 sum(octet_length(h.quote_text) + octet_length(h.note)) OVER ( \
                 ORDER BY asked.place, h.start_offset, h.id \
                 ROWS BETWEEN UNBOUNDED PRECEDING AND 1 PRECEDING) AS bytes_before \
                 FROM reader_highlights AS h JOIN unnest(ARRAY[",
            )
            .bind_list(item_ids.iter().map(|id| Id(id)))
            .push("]) WITH ORDINALITY AS asked(item_id, place) ON asked.item_id = h.item_id")
            .push_bind(" WHERE h.org_id = ", scope.org()?)
            .push_bind(" AND h.workspace_id = ", Id(workspace_id))
            .push_bind(
                ") AS rh WHERE COALESCE(rh.bytes_before, 0) < ",
                i64::from(bytes),
            )
            .push_bind(
                " ORDER BY rh.place, rh.start_offset, rh.id LIMIT ",
                i64::from(rows),
            );
            let found = scope.fetch_all(sql).await?;
            let marked = found.first().map(|row| row.int(12)).transpose()?;
            let marked = usize::try_from(marked.unwrap_or_default()).unwrap_or(usize::MAX);
            let highlights = found
                .iter()
                .map(ReaderHighlight::from_row)
                .collect::<Result<Vec<_>, _>>()?;
            let more = marked > highlights.len();
            Ok((highlights, more))
        })
        .await
    }

    /// Changes the note or the color of a highlight of `user_id`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the item has no such highlight of theirs.
    pub async fn patch_reader_highlight(
        &self,
        (workspace_id, item_id, highlight_id): (&str, &str, &str),
        user_id: &str,
        change: &HighlightChange,
        now: i64,
    ) -> Result<ReaderHighlight, StoreError> {
        if ![workspace_id, item_id, highlight_id, user_id]
            .into_iter()
            .all(is_id)
        {
            return Err(StoreError::not_found("reader highlight"));
        }
        self.transaction(async |scope| {
            let org = scope.org()?;
            let mut sql = scope.sql("UPDATE reader_highlights SET updated_at = ");
            sql.changing_no_access().bind(Time(now));
            if let Some(note) = change.note.as_deref() {
                sql.push_bind(", note = ", note);
            }
            if let Some(color) = change.color {
                sql.push_bind(", color = ", color.as_str());
            }
            push_mine(
                &mut sql,
                (workspace_id, item_id, highlight_id),
                user_id,
                org.clone(),
            );
            if scope.execute(sql).await? == 0 {
                return Err(StoreError::not_found("reader highlight"));
            }
            highlight(scope, (workspace_id, item_id, highlight_id), user_id, org).await
        })
        .await
    }

    /// Deletes a highlight of `user_id`. A card made of it stays the author's.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the item has no such highlight of theirs.
    pub async fn delete_reader_highlight(
        &self,
        (workspace_id, item_id, highlight_id): (&str, &str, &str),
        user_id: &str,
    ) -> Result<(), StoreError> {
        if ![workspace_id, item_id, highlight_id, user_id]
            .into_iter()
            .all(is_id)
        {
            return Err(StoreError::not_found("reader highlight"));
        }
        self.with_write_conn(async |scope| {
            let org = scope.org()?;
            let mut sql = scope.sql("DELETE FROM reader_highlights");
            sql.changing_no_access();
            push_mine(
                &mut sql,
                (workspace_id, item_id, highlight_id),
                user_id,
                org,
            );
            if scope.execute(sql).await? == 0 {
                return Err(StoreError::not_found("reader highlight"));
            }
            Ok(())
        })
        .await
    }
}

/// Adds the condition that names the highlight of `user_id`.
fn push_mine(
    sql: &mut Sql,
    (workspace_id, item_id, highlight_id): (&str, &str, &str),
    user_id: &str,
    org: Param,
) {
    sql.push_bind(" WHERE id = ", Id(highlight_id))
        .push_bind(" AND item_id = ", Id(item_id))
        .push_bind(" AND workspace_id = ", Id(workspace_id))
        .push_bind(" AND created_by = ", Id(user_id))
        .push_bind(" AND org_id = ", org);
}

/// The highlight, as `viewer` sees it.
pub(super) async fn highlight(
    scope: &mut Scope<'_>,
    (workspace_id, item_id, highlight_id): (&str, &str, &str),
    viewer: &str,
    org: Param,
) -> Result<ReaderHighlight, StoreError> {
    let mut sql = scope.sql("SELECT ");
    push_highlight_columns(&mut sql, viewer);
    sql.push(" FROM reader_highlights AS rh WHERE rh.id = ")
        .bind(Id(highlight_id))
        .push_bind(" AND rh.item_id = ", Id(item_id))
        .push_bind(" AND rh.workspace_id = ", Id(workspace_id))
        .push_bind(" AND rh.org_id = ", org);
    scope
        .first::<ReaderHighlight>(sql)
        .await?
        .ok_or_else(|| StoreError::not_found("reader highlight"))
}
