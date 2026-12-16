//! Generic-plan `EXPLAIN (ANALYZE, BUFFERS)` entry points for the exact production SQL
//! builders used on `'Today'`, goals, trips, courses, and notifications hot paths.

use fvoci_model::NotificationFilter;

use crate::Store;
use crate::blocks::Paging;
use crate::error::StoreError;
use crate::notifications::NotificationReader;

impl Store {
    /// Generic-plan `EXPLAIN (ANALYZE, BUFFERS)` of production
    /// `unit_reviews::today::workspace_today_reviews_sql`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`] or [`StoreError::Database`].
    pub async fn explain_workspace_today_reviews_generic(
        &self,
        workspace_id: &str,
        user_id: &str,
        today: &str,
    ) -> Result<Vec<String>, StoreError> {
        self.transaction(async |scope| {
            let sql = crate::unit_reviews::today::workspace_today_reviews_sql(
                scope,
                workspace_id,
                user_id,
                today,
            )?;
            scope.explain_generic_plan(sql).await
        })
        .await
    }

    /// Generic-plan `EXPLAIN (ANALYZE, BUFFERS)` of production
    /// `today::queries::workspace_today_meetings_sql`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`] or [`StoreError::Database`].
    pub async fn explain_workspace_today_meetings_generic(
        &self,
        workspace_id: &str,
        user_id: &str,
        now_millis: i64,
        until_millis: i64,
    ) -> Result<Vec<String>, StoreError> {
        self.transaction(async |scope| {
            let sql = crate::today::queries::workspace_today_meetings_sql(
                scope,
                workspace_id,
                user_id,
                now_millis,
                until_millis,
            )?;
            scope.explain_generic_plan(sql).await
        })
        .await
    }

    /// Generic-plan `EXPLAIN (ANALYZE, BUFFERS)` of production
    /// `today::queries::workspace_today_cards_sql`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`] or [`StoreError::Database`].
    pub async fn explain_workspace_today_cards_generic(
        &self,
        workspace_id: &str,
        user_id: &str,
        sql_max_due_date: &str,
    ) -> Result<Vec<String>, StoreError> {
        self.transaction(async |scope| {
            let sql = crate::today::queries::workspace_today_cards_sql(
                scope,
                workspace_id,
                user_id,
                sql_max_due_date,
            )?;
            scope.explain_generic_plan(sql).await
        })
        .await
    }

    /// Generic-plan `EXPLAIN (ANALYZE, BUFFERS)` of production
    /// `course_schedules::today::enrolled_courses_sql`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`] or [`StoreError::Database`].
    pub async fn explain_enrolled_courses_generic(
        &self,
        workspace_id: &str,
        user_id: &str,
    ) -> Result<Vec<String>, StoreError> {
        self.transaction(async |scope| {
            let org = scope.org()?;
            let sql = crate::course_schedules::today::enrolled_courses_sql(
                scope,
                workspace_id,
                user_id,
                org,
            );
            scope.explain_generic_plan(sql).await
        })
        .await
    }

    /// Generic-plan `EXPLAIN (ANALYZE, BUFFERS)` of production
    /// `goals::due_goal_checkins_sql`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`] or [`StoreError::Database`].
    pub async fn explain_due_goal_checkins_generic(
        &self,
        workspace_id: &str,
        user_id: &str,
    ) -> Result<Vec<String>, StoreError> {
        self.transaction(async |scope| {
            let sql = crate::goals::due_goal_checkins_sql(scope, workspace_id, user_id)?;
            scope.explain_generic_plan(sql).await
        })
        .await
    }

    /// Generic-plan `EXPLAIN (ANALYZE, BUFFERS)` of production
    /// `notifications::unread_notifications_sql`. Call on a system-scoped store handle.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`].
    pub async fn explain_unread_notifications_generic(
        &self,
        reader: NotificationReader<'_>,
    ) -> Result<Vec<String>, StoreError> {
        self.transaction(async |scope| {
            let sql = crate::notifications::unread_notifications_sql(scope, reader);
            scope.explain_generic_plan(sql).await
        })
        .await
    }

    /// Generic-plan `EXPLAIN (ANALYZE, BUFFERS)` of production
    /// `notification_triage::notifications_found_sql`. Call on a system-scoped store handle.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`].
    pub async fn explain_notifications_found_generic(
        &self,
        reader: NotificationReader<'_>,
        filter: NotificationFilter,
        paging: Paging,
    ) -> Result<Vec<String>, StoreError> {
        self.transaction(async |scope| {
            let sql =
                crate::notification_triage::notifications_found_sql(scope, reader, filter, paging);
            scope.explain_generic_plan(sql).await
        })
        .await
    }

    /// Generic-plan `EXPLAIN (ANALYZE, BUFFERS)` of production
    /// `trips::today::readable_trips_sql`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`].
    pub async fn explain_readable_trips_generic(
        &self,
        workspace_id: &str,
        user_id: &str,
    ) -> Result<Vec<String>, StoreError> {
        self.transaction(async |scope| {
            let sql = crate::trips::today::readable_trips_sql(scope, workspace_id, user_id);
            scope.explain_generic_plan(sql).await
        })
        .await
    }

    /// Generic-plan `EXPLAIN (ANALYZE, BUFFERS)` of production
    /// `trips::today::note_tasks_sql`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`] or [`StoreError::Database`].
    pub async fn explain_trip_note_tasks_generic(
        &self,
        trip_ids: &[&str],
    ) -> Result<Vec<String>, StoreError> {
        self.transaction(async |scope| {
            let sql = crate::trips::today::note_tasks_sql(scope, trip_ids)?;
            scope.explain_generic_plan(sql).await
        })
        .await
    }
}
