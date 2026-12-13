//! Where a page of the download's rows ordered by when they were made starts: after a
//! row's creation time as PostgreSQL keeps it (full microsecond resolution) and its
//! identifier. The model counts milliseconds, and a time read as milliseconds is the
//! millisecond it falls in: a row written finer (by SQL, by a default of the database)
//! would sit past the cursor its own milliseconds make, and be read again.

use crate::db::{ExactTime, Id, Sql};

/// A row's place in the order its rows were made: where a page in that order starts,
/// after it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MadeAt {
    /// Raw PostgreSQL `timestamptz` binary value (microseconds since 2000-01-01 UTC),
    /// keeping every microsecond the database stores without rounding or float loss.
    pub(crate) instant: i64,
    /// The row's identifier, which orders rows made at the same microsecond.
    pub(crate) id: String,
}

/// Pushes ` AND (created_at, id) > ($1, $2)` of `columns` (as `"(b.created_at, b.id) > ("`):
/// the rows past `after`, binding its `timestamptz` directly at full microsecond
/// precision. One row comparison, which an index on the two columns starts its scan at.
pub(crate) fn push_made_after(sql: &mut Sql, columns: &'static str, after: &MadeAt) {
    sql.push(" AND ")
        .push(columns)
        .bind(ExactTime(after.instant))
        .push_bind(", ", Id(&after.id))
        .push(")");
}
