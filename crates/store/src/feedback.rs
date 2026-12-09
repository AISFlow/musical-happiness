//! Storage for zero-external-script native in-app feedback (`feedback_submissions`).

use fvoci_model::feedback::{
    FeedbackCategory, FeedbackEntry, FeedbackPage, FeedbackSubmitted, ValidatedFeedback,
};
use fvoci_model::new_id;

use crate::Store;
use crate::db::{Id, OptId, Row, Scope, Time};
use crate::error::StoreError;
use crate::operator_compliance::{NewOperatorAudit, RegisterQuery, record_operator_audit_in_tx};

async fn feedback_cursor(
    scope: &mut Scope<'_>,
    before: Option<&str>,
) -> Result<Option<(i64, String)>, StoreError> {
    let Some(cursor_id) = before else {
        return Ok(None);
    };
    if !fvoci_model::is_id(cursor_id) {
        return Ok(None);
    }
    let mut sql = scope.sql("SELECT created_at, id FROM feedback_submissions WHERE id = ");
    sql.bind(Id(cursor_id));
    match scope.fetch_optional(sql).await? {
        Some(row) => Ok(Some((row.time(0)?, row.id(1)?))),
        None => Ok(None),
    }
}

fn feedback_from_row(row: &Row) -> Result<FeedbackEntry, StoreError> {
    let raw_cat = row.text(2)?;
    let category: FeedbackCategory = raw_cat.parse().map_err(|error| StoreError::Corrupt {
        column: "category",
        reason: format!("{error}"),
    })?;
    Ok(FeedbackEntry {
        id: row.id(0)?,
        user_id: row.opt_id(1)?,
        category,
        summary: row.text(3)?,
        message: row.text(4)?,
        contact_email: row.text(5)?,
        created_at: row.time(6)?,
    })
}

impl Store {
    /// Stores one validated native feedback submission.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] on failure.
    pub async fn create_feedback_submission(
        &self,
        user_id: &str,
        feedback: &ValidatedFeedback,
        now: i64,
    ) -> Result<FeedbackSubmitted, StoreError> {
        self.with_write_conn(async |scope| {
            let id = new_id();
            let mut sql = scope.sql(
                "INSERT INTO feedback_submissions \
                 (id, user_id, category, summary, message, contact_email, created_at) VALUES (",
            );
            sql.changing_no_access()
                .bind(Id(&id))
                .push_bind(", ", OptId(user_id))
                .push_bind(", ", feedback.category.as_str())
                .push_bind(", ", &feedback.summary)
                .push_bind(", ", &feedback.message)
                .push_bind(", ", &feedback.contact_email)
                .push_bind(", ", Time(now))
                .push(")");
            scope.execute(sql).await?;
            Ok(FeedbackSubmitted {
                id,
                created_at: now,
            })
        })
        .await
    }

    /// Lists stored feedback submissions in descending `(created_at, id)` order.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] or [`StoreError::Corrupt`].
    pub async fn list_feedback_submissions(
        &self,
        query: RegisterQuery<'_>,
    ) -> Result<FeedbackPage, StoreError> {
        self.with_conn(async |scope| {
            let limit = usize::try_from(if query.limit == 0 {
                50
            } else {
                query.limit.min(200)
            })
            .unwrap_or(50);
            let fetch = i64::try_from(limit + 1).unwrap_or(201);
            let cursor = feedback_cursor(scope, query.before).await?;
            if query.before.is_some() && cursor.is_none() {
                return Ok(FeedbackPage {
                    entries: Vec::new(),
                    next_before: None,
                });
            }
            let mut sql = scope.sql(
                "SELECT id, user_id, category, summary, message, contact_email, created_at \
                 FROM feedback_submissions WHERE 1 = 1",
            );
            if let Some((ts, id)) = cursor {
                sql.push_bind(" AND (created_at < ", Time(ts))
                    .push_bind(" OR (created_at = ", Time(ts))
                    .push_bind(" AND id < ", Id(&id))
                    .push("))");
            }
            sql.push_bind(" ORDER BY created_at DESC, id DESC LIMIT ", fetch);
            let mut entries = scope
                .fetch_all(sql)
                .await?
                .iter()
                .map(feedback_from_row)
                .collect::<Result<Vec<_>, _>>()?;
            let next_before = if entries.len() > limit {
                entries.truncate(limit);
                entries.last().map(|entry| entry.id.clone())
            } else {
                None
            };
            Ok(FeedbackPage {
                entries,
                next_before,
            })
        })
        .await
    }

    /// Permanently deletes one feedback submission and logs `audit` atomically.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] on failure.
    pub async fn delete_feedback_submission(
        &self,
        feedback_id: &str,
        audit: &NewOperatorAudit<'_>,
    ) -> Result<bool, StoreError> {
        if !fvoci_model::is_id(feedback_id) {
            return Ok(false);
        }
        self.transaction(async |scope| {
            let mut del = scope.sql("DELETE FROM feedback_submissions WHERE id = ");
            del.changing_no_access().bind(Id(feedback_id));
            if scope.execute(del).await? == 0 {
                return Ok(false);
            }
            record_operator_audit_in_tx(scope, audit).await?;
            Ok(true)
        })
        .await
    }
}
