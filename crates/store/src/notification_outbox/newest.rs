//! Leaving many people the newest of their notifications in one statement, as
//! [`keep_newest`](super::keep_newest) leaves one person theirs: for a sweep that makes
//! a notification for each of many.

use super::OLDEST_FIRST;
use crate::db::{Ids, Scope, Sql};
use crate::error::StoreError;

/// Leaves each of `recipients` the `most` newest of their notifications, as
/// [`keep_newest`](super::keep_newest) does for one of them: the people are counted
/// together, and only of those who have more do the oldest go, those that were read
/// before those that were not. Among the rows the scope reaches, as one person's are
/// counted.
///
/// # Errors
///
/// Returns [`StoreError::Database`] if the statement fails.
pub(crate) async fn keep_newest_of_each(
    scope: &mut Scope<'_>,
    recipients: &[&str],
    most: i64,
) -> Result<(), StoreError> {
    if recipients.is_empty() {
        return Ok(());
    }
    let sql = oldest_over_sql(scope, recipients, most);
    scope.execute(sql).await?;
    Ok(())
}

/// The statement that takes from each of `recipients` what they have over `most`
/// notifications, the oldest. The rows that go are found first, as one list of
/// identifiers, and then taken by the index of the identifier: the table is not read
/// whole for them. An identifier is of one notification, whoever it is to (`new_id`
/// makes each), so the one list tells the rows of all the people apart.
pub(crate) fn oldest_over_sql(scope: &Scope<'_>, recipients: &[&str], most: i64) -> Sql {
    // Notifications are read by no check of access: taking some away changes none.
    let mut sql = scope.sql("DELETE FROM notifications WHERE recipient_id = ANY(");
    sql.changing_no_access()
        .bind(Ids(recipients))
        .push_bind(
            ") AND id = ANY(ARRAY(SELECT oldest.id FROM \
             (SELECT recipient_id, COUNT(*) - ",
            most,
        )
        .push_bind(
            " AS excess FROM notifications WHERE recipient_id = ANY(",
            Ids(recipients),
        )
        .push_bind(") GROUP BY recipient_id HAVING COUNT(*) > ", most)
        .push([
            ") AS crowded CROSS JOIN LATERAL \
             (SELECT id FROM notifications \
             WHERE recipient_id = crowded.recipient_id ORDER BY ",
            OLDEST_FIRST,
            " LIMIT crowded.excess) AS oldest))",
        ]);
    sql
}
