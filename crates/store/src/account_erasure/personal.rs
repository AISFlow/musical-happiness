//! Per-user personal rows removed during `finish_account_erasure`.

use crate::db::{Id, Scope};
use crate::error::StoreError;
use crate::operator_compliance::ErasedCounts;

/// The tables of what is a person's alone, and the column that names them: what goes
/// when their account is erased, whichever organization a row is of. An upload that
/// was open is not among them: nobody sends its parts any more, and its clean-up needs
/// the row to throw away what was sent (`uploads.rs`).
///
/// `meeting_attendance` and `course_meetings` (`presenter_id`, `host_id`) are intentionally
/// excluded: shared study meeting history stays under the erased user's tombstone identifier.
const PERSONAL_DELETES: [&str; 23] = [
    "DELETE FROM notifications WHERE recipient_id = ",
    "DELETE FROM notification_outbox WHERE recipient_id = ",
    "DELETE FROM card_due_notices WHERE user_id = ",
    "DELETE FROM card_assignees WHERE user_id = ",
    "DELETE FROM time_entries WHERE user_id = ",
    "DELETE FROM user_identities WHERE user_id = ",
    "DELETE FROM user_consent_log WHERE user_id = ",
    "DELETE FROM email_changes WHERE user_id = ",
    "DELETE FROM email_reverts WHERE user_id = ",
    "DELETE FROM sessions WHERE user_id = ",
    "DELETE FROM api_tokens WHERE user_id = ",
    "DELETE FROM user_settings WHERE user_id = ",
    "DELETE FROM user_client_state WHERE user_id = ",
    "DELETE FROM password_resets WHERE user_id = ",
    "DELETE FROM subscriptions WHERE user_id = ",
    "DELETE FROM reactions WHERE user_id = ",
    "DELETE FROM category_containers WHERE user_id = ",
    "DELETE FROM categories WHERE user_id = ",
    "DELETE FROM favorites WHERE user_id = ",
    "DELETE FROM unit_progress WHERE user_id = ",
    "DELETE FROM exam_scores WHERE user_id = ",
    "DELETE FROM unit_reviews WHERE user_id = ",
    "DELETE FROM unit_notes WHERE user_id = ",
];

pub(super) async fn delete_personal_rows(
    scope: &mut Scope<'_>,
    user_id: &str,
) -> Result<ErasedCounts, StoreError> {
    let mut counts = ErasedCounts::default();
    for delete in PERSONAL_DELETES {
        let mut sql = scope.sql(delete);
        sql.bind(Id(user_id));
        let removed = scope.execute(sql).await?;
        if delete.contains("user_identities") {
            counts.identities = removed;
        } else if delete.contains("sessions") {
            counts.sessions = removed;
        } else if delete.contains("api_tokens") {
            counts.tokens = removed;
        } else if delete.contains("user_consent_log") {
            counts.consents = removed;
        }
    }
    Ok(counts)
}
