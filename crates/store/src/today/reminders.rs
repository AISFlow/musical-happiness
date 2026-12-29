//! The reminders of a due date: the cards whose reminder is due, the claim that makes
//! one be sent once (`due_reminder_sent`), and whether a card is still to be told of.

use fvoci_model::{BlockType, ContainerKind, DueReminderKind, OrgKind, new_id};

use super::rows::candidate_from_row;
use super::{DueReminderTitles, DueSoonCardCandidate, push_board_read_filter};
use crate::Store;
use crate::containers::inherited_members_source;
use crate::db::{Id, OptTime, Scope, Sql, Time};
use crate::error::StoreError;
use crate::mail_outbox::{self, NewMail};
use crate::notification_outbox::keep_newest;

impl Store {
    /// Lists up to `limit` incomplete board card assignments whose `due_date` lies within
    /// `[min_due_date, max_due_date]` across all live shared and personal organizations
    /// reachable by this handle, filtering out diaries, templates, deleted workspaces/orgs,
    /// revoked/suspended accounts, and users who disabled `notify_due`, in the order of
    /// `(due_date, card_id, user_id)` after `after`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    pub async fn due_soon_card_candidates(
        &self,
        min_due_date: Option<&str>,
        max_due_date: &str,
        after: Option<(&str, &str, &str)>,
        limit: i64,
    ) -> Result<Vec<DueSoonCardCandidate>, StoreError> {
        self.with_conn(async |scope| {
            let inherited = inherited_members_source(scope);
            let mut sql = scope.sql(
                "SELECT w.org_id, o.kind, c.workspace_id, c.id, c.title, b.id, b.title, \
                 ca.user_id, u.email, b.due_date, b.due_at, COALESCE(us.time_zone, 'auto'), \
                 COALESCE(us.language, 'auto') \
                 FROM card_assignees AS ca \
                 JOIN blocks AS b ON b.id = ca.card_id AND b.container_id = ca.container_id \
                 JOIN containers AS c ON c.id = ca.container_id \
                 JOIN workspaces AS w ON w.id = c.workspace_id \
                 JOIN organizations AS o ON o.id = w.org_id \
                 JOIN users AS u ON u.id = ca.user_id \
                 JOIN workspace_members AS wm \
                   ON wm.workspace_id = w.id AND wm.user_id = ca.user_id \
                 LEFT JOIN user_settings AS us ON us.user_id = u.id \
                 WHERE ca.org_id = w.org_id \
                   AND b.type = ",
            );
            sql.bind(BlockType::Card.as_str())
                .push(" AND b.is_done = false")
                .push(" AND b.due_date IS NOT NULL");
            if let Some(min_date) = min_due_date {
                sql.push_bind(" AND b.due_date >= ", min_date);
            }
            sql.push_bind(" AND b.due_date <= ", max_due_date)
                .push_bind(" AND c.kind = ", ContainerKind::Board.as_str())
                .push(" AND c.is_template = false")
                .push(" AND w.deleted_at IS NULL")
                .push(" AND o.deleted_at IS NULL")
                .push(" AND u.deleted_at IS NULL")
                .push(" AND u.erased_at IS NULL")
                .push(" AND u.processing_suspended_at IS NULL")
                .push_bind(" AND COALESCE(us.notify_due, ", true)
                .push_bind(") = ", true)
                .push(&scope.same_organization(&[
                    ("ca", "b"),
                    ("b", "c"),
                    ("c", "w"),
                    ("wm", "w"),
                ]));
            push_board_read_filter(&mut sql, scope, None, &inherited);
            push_not_reminded_on_due_day(&mut sql, scope);
            if let Some((due_date, card_id, user_id)) = after {
                sql.push_bind(" AND (b.due_date > ", due_date)
                    .push_bind(" OR (b.due_date = ", due_date)
                    .push_bind(" AND (b.id > ", Id(card_id))
                    .push_bind(" OR (b.id = ", Id(card_id))
                    .push_bind(" AND ca.user_id > ", Id(user_id))
                    .push("))))");
            }
            sql.push_bind(
                " ORDER BY b.due_date ASC, b.id ASC, ca.user_id ASC LIMIT ",
                limit,
            );

            scope
                .fetch_all(sql)
                .await?
                .iter()
                .map(candidate_from_row)
                .collect()
        })
        .await
    }

    /// Atomically verifies `candidate` is still an active, incomplete, readable board card
    /// with the same due date, records `(org_id, user_id, block_id, local_due_date,
    /// reminder_kind)` in `due_reminder_sent`, and inserts one in-app notification
    /// (`due_soon` for `D-1`, `due_today` for due day), and queues `mail`, the reminder's
    /// message, if one is given. Returns whether the plan held that (`over_quota`), or
    /// `None` if already sent, `notify_due` is off or eligibility changed: no write then.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a statement fails.
    pub async fn notify_due_soon_card(
        &self,
        candidate: &DueSoonCardCandidate,
        local_due_date: &str,
        reminder_kind: DueReminderKind,
        now: i64,
        most_of_a_person: i64,
        mail: Option<NewMail<'_>>,
    ) -> Result<Option<bool>, StoreError> {
        self.transaction(async |scope| {
            let mut pref_sql = scope.sql("SELECT notify_due FROM user_settings WHERE user_id = ");
            pref_sql.bind(Id(&candidate.user_id));
            if let Some(row) = scope.fetch_optional(pref_sql).await?
                && !row.bool(0)?
            {
                return Ok(None);
            }

            if card_still_eligible(scope, candidate, ReminderWay::InApp)
                .await?
                .is_none()
            {
                return Ok(None);
            }

            let claimed = claim_due_reminder_in_tx(
                scope,
                &ReminderClaim {
                    org_id: &candidate.org_id,
                    user_id: &candidate.user_id,
                    block_id: &candidate.card_id,
                    due_date: local_due_date,
                    due_at: candidate.due_millis,
                    kind: reminder_kind,
                },
                now,
            )
            .await?;
            if !claimed {
                return Ok(None);
            }

            let held = match mail {
                Some(mail) => mail_outbox::insert_mail(scope, &mail).await?,
                None => false,
            };
            let mut insert = scope.sql(
                "INSERT INTO notifications (recipient_id, id, org_id, kind, source_id, \
                 block_id, container_id, actor_id, made_by, created_at, updated_at, times, \
                 doers, counted, read_at) VALUES (",
            );
            insert
                .bind(Id(&candidate.user_id))
                .push_bind(", ", Id(&new_id()))
                .push_bind(", ", Id(&candidate.org_id))
                .push_bind(", ", reminder_kind.notification_kind().as_str())
                .push_bind(", ", Id(&candidate.card_id))
                .push_bind(", ", Id(&candidate.card_id))
                .push_bind(", ", Id(&candidate.board_id))
                .push(", NULL, NULL")
                .push_bind(", ", Time(now))
                .push_bind(", ", Time(now))
                .push(", 1, '[]', '[]', NULL)");
            scope.execute(insert).await?;
            keep_newest(scope, &candidate.user_id, most_of_a_person).await?;
            Ok(Some(held))
        })
        .await
    }

    /// The titles of the card and of the board of the reminder of `candidate`, as
    /// they are now, if it may still be mailed: the card is still an incomplete,
    /// assigned, readable board card with the same due point, of a shared organization
    /// and workspace that are no system's, and its assignee still has the address the
    /// reminder goes to and has not turned due-date reminders off (`notifyDue`). Read
    /// before each attempt, as the message is written.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    pub async fn due_reminder_mail_titles(
        &self,
        candidate: &DueSoonCardCandidate,
    ) -> Result<Option<DueReminderTitles>, StoreError> {
        self.with_conn(async |scope| card_still_eligible(scope, candidate, ReminderWay::Mail).await)
            .await
    }

    /// Whether `(org_id, user_id, block_id, due_date, kind)` is already recorded in
    /// `due_reminder_sent`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    pub async fn is_due_reminder_sent(
        &self,
        org_id: &str,
        user_id: &str,
        block_id: &str,
        due_date: &str,
        kind: DueReminderKind,
    ) -> Result<bool, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope.sql("SELECT 1 FROM due_reminder_sent WHERE org_id = ");
            sql.bind(Id(org_id))
                .push_bind(" AND user_id = ", Id(user_id))
                .push_bind(" AND block_id = ", Id(block_id))
                .push_bind(" AND due_date = ", due_date)
                .push_bind(" AND kind = ", kind.as_str());
            scope.exists(sql).await
        })
        .await
    }

    /// Claims one deduplication slot in `due_reminder_sent` for an arbitrary entity
    /// (`block_id`, such as a card or future Trip lodging item). Returns `true` if this
    /// call recorded the first delivery for `(org_id, user_id, block_id, due_date, kind)`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the statement fails.
    pub async fn claim_due_reminder(
        &self,
        org_id: &str,
        user_id: &str,
        block_id: &str,
        due_date: &str,
        kind: DueReminderKind,
        now: i64,
    ) -> Result<bool, StoreError> {
        self.with_write_conn(async |scope| {
            let claim = ReminderClaim {
                org_id,
                user_id,
                block_id,
                due_date,
                due_at: None,
                kind,
            };
            claim_due_reminder_in_tx(scope, &claim, now).await
        })
        .await
    }

    /// Forgets the reminders recorded in `due_reminder_sent` before `sent_before`,
    /// among the rows this handle reaches: a row is asked about only while its due date
    /// is a day or two away, so one older than that holds nothing back. So the rows of
    /// a card that repeats in place (`advance_due`), one pair a cycle, and of what is
    /// gone for good do not pile up. Returns how many went.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the statement fails.
    pub async fn forget_due_reminders_sent_before(
        &self,
        sent_before: i64,
    ) -> Result<u64, StoreError> {
        self.with_write_conn(async |scope| {
            let mut sql = scope.sql("DELETE FROM due_reminder_sent WHERE sent_at < ");
            sql.changing_no_access().bind(Time(sent_before));
            scope.execute(sql).await
        })
        .await
    }
}

/// One reminder of a due date to record in `due_reminder_sent`: of `block_id` (a card,
/// or another thing that has a due date), to `user_id`, for the due day `due_date` in
/// the recipient's own days, and the due time `due_at` where the due point is one.
struct ReminderClaim<'a> {
    org_id: &'a str,
    user_id: &'a str,
    block_id: &'a str,
    due_date: &'a str,
    due_at: Option<i64>,
    kind: DueReminderKind,
}

/// Inserts a deduplication ledger row into `due_reminder_sent`, returning `true` only on
/// the first insertion for `(org_id, user_id, block_id, due_date, kind)`.
async fn claim_due_reminder_in_tx(
    scope: &mut Scope<'_>,
    claim: &ReminderClaim<'_>,
    now: i64,
) -> Result<bool, StoreError> {
    let mut sql = scope.sql(
        "INSERT INTO due_reminder_sent \
         (org_id, user_id, block_id, due_date, kind, sent_at, due_at) VALUES (",
    );
    sql.changing_no_access()
        .bind(Id(claim.org_id))
        .push_bind(", ", Id(claim.user_id))
        .push_bind(", ", Id(claim.block_id))
        .push_bind(", ", claim.due_date)
        .push_bind(", ", claim.kind.as_str())
        .push_bind(", ", Time(now))
        .push_bind(", ", OptTime(claim.due_at))
        .push(") ON CONFLICT (org_id, user_id, block_id, due_date, kind) DO NOTHING");
    Ok(scope.execute(sql).await? > 0)
}

/// How a reminder of a due date reaches its recipient.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ReminderWay {
    /// An in-app notification, in personal spaces too.
    InApp,
    /// An email: only from a shared organization that is no system's, to the address
    /// the sweep read, while the recipient keeps due-date reminders on.
    Mail,
}

/// Verifies that the card is still incomplete, assigned to `candidate.user_id`, on a
/// live non-template board (never a diary), readable by the user, in an active
/// workspace/organization, for an active non-suspended account whose due-date
/// reminders are on, and still carries the exact due date/timestamp evaluated by the
/// sweep; for `way` [`ReminderWay::Mail`], also of a shared organization and workspace
/// that are no system's, to the address the reminder is written to.
async fn card_still_eligible(
    scope: &mut Scope<'_>,
    candidate: &DueSoonCardCandidate,
    way: ReminderWay,
) -> Result<Option<DueReminderTitles>, StoreError> {
    let inherited = inherited_members_source(scope);
    let mut sql = scope.sql(
        "SELECT b.title, c.title, COALESCE(us.time_zone, 'auto'), \
         COALESCE(us.language, 'auto') FROM blocks AS b \
         JOIN card_assignees AS ca \
           ON ca.card_id = b.id AND ca.container_id = b.container_id \
         JOIN containers AS c ON c.id = b.container_id \
         JOIN workspaces AS w ON w.id = c.workspace_id \
         JOIN organizations AS o ON o.id = w.org_id \
         JOIN users AS u ON u.id = ca.user_id \
         JOIN workspace_members AS wm \
           ON wm.workspace_id = w.id AND wm.user_id = ca.user_id \
         LEFT JOIN user_settings AS us ON us.user_id = u.id \
         WHERE b.id = ",
    );
    sql.bind(Id(&candidate.card_id))
        .push_bind(" AND b.container_id = ", Id(&candidate.board_id))
        .push_bind(" AND b.type = ", BlockType::Card.as_str())
        .push(" AND b.is_done = false")
        .push_bind(" AND b.due_date = ", &candidate.due_date);
    match candidate.due_millis {
        Some(millis) => {
            sql.push_bind(" AND b.due_at = ", Time(millis));
        }
        None => {
            sql.push(" AND b.due_at IS NULL");
        }
    }
    sql.push_bind(" AND ca.user_id = ", Id(&candidate.user_id))
        .push_bind(" AND ca.org_id = ", Id(&candidate.org_id))
        .push_bind(" AND c.kind = ", ContainerKind::Board.as_str())
        .push(" AND c.is_template = false")
        .push_bind(" AND w.org_id = ", Id(&candidate.org_id))
        .push(" AND w.deleted_at IS NULL")
        .push(" AND o.deleted_at IS NULL")
        .push(" AND u.deleted_at IS NULL")
        .push(" AND u.erased_at IS NULL")
        .push(" AND u.processing_suspended_at IS NULL")
        .push_bind(" AND COALESCE(us.notify_due, ", true)
        .push_bind(") = ", true)
        .push(&scope.same_organization(&[("ca", "b"), ("b", "c"), ("c", "w"), ("wm", "w")]));
    if way == ReminderWay::Mail {
        sql.push_bind(" AND o.kind = ", OrgKind::Shared.as_str())
            .push_bind(" AND o.is_system = ", false)
            .push_bind(" AND w.is_system = ", false)
            .push_bind(" AND u.email = ", &candidate.user_email);
    }
    push_board_read_filter(&mut sql, scope, None, &inherited);
    sql.push(" LIMIT 1");
    match scope.fetch_optional(sql).await? {
        Some(row) => Ok(Some(DueReminderTitles {
            card: row.text(0)?,
            board: row.text(1)?,
            user_time_zone: row.text(2)?,
            user_language: row.text(3)?,
        })),
        None => Ok(None),
    }
}

/// Skips the cards whose assignee was reminded on the due day of their due point as
/// it is now: then the day before is gone in the assignee's days too, and nothing is
/// left to send. A due date is matched by its day, and a due time by the time itself
/// (`due_reminder_sent.due_at`), so that the reminders of an occurrence before (a card
/// that repeats in place keeps its identifier) skip none of the next.
fn push_not_reminded_on_due_day(sql: &mut Sql, scope: &Scope<'_>) {
    sql.push(
        " AND NOT EXISTS (SELECT 1 FROM due_reminder_sent AS dr \
         WHERE dr.org_id = w.org_id AND dr.user_id = ca.user_id AND dr.block_id = b.id \
           AND dr.kind = ",
    )
    .bind(DueReminderKind::DueDay.as_str())
    .push(
        " AND ((b.due_at IS NULL AND dr.due_at IS NULL AND dr.due_date = b.due_date) \
           OR dr.due_at = b.due_at)",
    )
    .push(&scope.same_organization(&[("dr", "b")]))
    .push(")");
}
