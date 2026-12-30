//! What the tests of course meetings ask of the store beyond what a server asks: a
//! sweep of the upcoming meetings whose statements bind few rows, and how the sweep
//! reads.

use crate::Store;
use crate::course_meetings::{
    MeetingNotified, members_of_courses_sql, notify_upcoming, telling_each_sql,
};
use crate::error::StoreError;
use crate::notification_outbox::oldest_over_sql;

impl Store {
    /// Sweeps the upcoming meetings as [`Store::notify_upcoming_meetings`] does, binding
    /// at most `batch` rows to a statement: so that a few courses, members and meetings
    /// take more than one statement of each kind.
    ///
    /// # Errors
    ///
    /// Returns the store's error.
    pub async fn notify_upcoming_meetings_in_batches_of(
        &self,
        batch: usize,
        now: i64,
        window_millis: i64,
    ) -> Result<Vec<MeetingNotified>, StoreError> {
        self.transaction(async |scope| notify_upcoming(scope, now, window_millis, batch).await)
            .await
    }

    /// The plans of the three statements of a sweep that read by the rows there are,
    /// as they ran (`EXPLAIN (ANALYZE, BUFFERS)`) where PostgreSQL is not to scan a table
    /// whole (`enable_seqscan` off), the lines of their plans: that of the members of
    /// `courses`, pairs of an organization and a course of it; that which tells each
    /// of `recipients` of a meeting of each of them at `now`, which does so, of a
    /// meeting that is not; and that which leaves each of `recipients` their `most`
    /// newest notifications, which does so. A table read whole all the same has no
    /// index for what a statement asks of it.
    ///
    /// # Errors
    ///
    /// Returns the store's error.
    pub async fn plan_of_a_meeting_sweep(
        &self,
        courses: &[(String, String)],
        recipients: &[&str],
        most: i64,
        now: i64,
    ) -> Result<Vec<String>, StoreError> {
        self.transaction(async |scope| {
            let off = scope.sql_unchecked("SET LOCAL enable_seqscan = off");
            scope.execute(off).await?;
            let mut lines: Vec<String> = Vec::new();
            for sql in [
                members_of_courses_sql(scope, courses),
                telling_each_sql(scope, courses, recipients, now),
                oldest_over_sql(scope, recipients, most),
            ] {
                let plan: Vec<String> = scope.all(sql.explained()).await?;
                lines.extend(plan);
            }
            Ok(lines)
        })
        .await
    }
}
