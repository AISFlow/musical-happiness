//! The key of a card's deadline for the rules of `dueReached`, in SQL: what
//! [`fvoci_model::scheduling::deadline::deadline_key`] makes of the card's row, so that
//! the sweep passes over a deadline a rule took as the rule's claim refuses it again.

/// The key of the deadline of the card `b` (a row of `blocks`): the day as it is written
/// for a whole day, ending in the reader's zone (`due_at` is NULL) or at its 23:59:59 in
/// UTC or in `AoE` (UTC−12, an interval, which counts east of UTC as positive); the
/// moment, in milliseconds, for a deadline with a time.
pub(super) const DUE_KEY_OF_B: &str = "CASE WHEN b.due_at IS NULL THEN b.due_date \
     WHEN (b.due_at AT TIME ZONE 'UTC')::time = '23:59:59' \
     THEN to_char(b.due_at AT TIME ZONE 'UTC', 'YYYY-MM-DD') \
     WHEN (b.due_at AT TIME ZONE INTERVAL '-12:00')::time = '23:59:59' \
     THEN to_char(b.due_at AT TIME ZONE INTERVAL '-12:00', 'YYYY-MM-DD') \
     ELSE ((extract(epoch FROM b.due_at) * 1000)::bigint)::text END";
