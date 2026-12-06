//! The yearly notice of how an account's personal data was collected, used and given
//! (PIPA Article 20-2): which accounts are owed the notice of a year, claiming them in
//! the record of the notices (`user_privacy_notice_log`), and whom a claimed notice
//! goes to as it is written.
//!
//! An account is claimed for a year by the row that records its notice and by the
//! notice's message in the outbox (`mail_outbox`), both written in the transaction that
//! claims it (`claimed_at`): a second sweep (another run, the operator's command) finds
//! the account claimed, and the outbox holds one message of a year for an account that
//! waits at most (`mail_outbox_notice_key`). What became of the message is written to
//! the record in the transaction that writes it to the message
//! ([`crate::Store::finish_mail`]): `delivered_at` when the mail server took it,
//! `refused_at` when it refused it for good or its address is on the suppression list,
//! after which that year's notice is not sent again. A claim whose message ended
//! otherwise (given up, withdrawn) is owed again, by the next sweep that reads it a day
//! after the claim at the soonest ([`CLAIMED_AGAIN_AFTER`]): an address that defers
//! every message for good is tried once a day, not at every sweep.

use fvoci_model::{CollectionSource, MailKind, MailOutcome, new_id};

use crate::Store;
use crate::account_origin;
use crate::db::{Id, RowLock, Scope, Sql, Time};
use crate::error::StoreError;

/// The most accounts one claim reads, whatever it finds of them: what bounds each
/// transaction of a sweep, so that none reads every account.
pub const NOTICE_WINDOW_MOST: i64 = 500;

/// How long after a claim its notice is claimed again once its message ended unsent;
/// the record's trigger holds the same.
const CLAIMED_AGAIN_AFTER: i64 = 24 * 60 * 60 * 1000;

/// The record of a notice of `year` (`l`) that leaves its account owed nothing more at
/// `now`: delivered, refused, with its message waiting in the outbox, or claimed less
/// than [`CLAIMED_AGAIN_AFTER`] before.
fn push_answered_or_waiting(sql: &mut Sql, year: i32, now: i64) {
    sql.push_bind(" AND l.notice_year = ", i64::from(year))
        .push(" AND (l.delivered_at IS NOT NULL OR l.refused_at IS NOT NULL")
        .push_bind(
            " OR l.claimed_at > ",
            Time(now.saturating_sub(CLAIMED_AGAIN_AFTER)),
        )
        .push(" OR EXISTS (SELECT 1 FROM mail_outbox AS m WHERE m.user_id = l.user_id")
        .push(" AND m.notice_year = l.notice_year AND m.outcome IS NULL))");
}

/// The accounts a notice goes to (`u` is the account): in use, neither leaving nor
/// being erased, whose processing is not stopped (PIPA Article 37), and with an address
/// of their own. The address a provider gave for an identity is nobody's word but the
/// provider's: an account a provider made has none of its own and is sent nothing.
const OWED: &str = "u.deleted_at IS NULL AND u.erase_started_at IS NULL \
                    AND u.erased_at IS NULL AND u.processing_suspended_at IS NULL \
                    AND u.email <> ''";

/// What one claim asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NoticeClaim<'a> {
    /// The year of the notice: the calendar year, in UTC, the sweep runs in.
    pub year: i32,
    /// The account after which the claim reads, by identifier; `None` from the first.
    pub after: Option<&'a str>,
    /// How many accounts the claim reads, from 1 to [`NOTICE_WINDOW_MOST`].
    pub window: i64,
    /// How many of them it claims at most: the room the outbox has for the notices.
    pub most: usize,
    /// An account made after this time, in milliseconds since the Unix epoch, is not
    /// owed the notice yet.
    pub made_before: i64,
    /// When the notice is claimed, in milliseconds since the Unix epoch.
    pub now: i64,
}

/// What one claim did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NoticeBatch {
    /// The accounts it claimed, by identifier, in order: each is owed this notice
    /// alone, now recorded as sent.
    pub claimed: Vec<String>,
    /// Where the next claim reads from: after this account. `None` once the claim read
    /// the last account.
    pub next_after: Option<String>,
}

/// Whom a claimed notice goes to, as the account is when the notice is written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoticeRecipient {
    /// The account's own address.
    pub email: String,
    /// The language the person chose (`user_settings.language`); `auto` if none.
    pub language: String,
    /// Where the account's data came from, oldest first.
    pub sources: Vec<CollectionSource>,
}

/// The accounts and the record of the notices are no organization's: the server asks
/// through its housekeeping's handle, whose reach names the organizations the sources
/// are read of.
impl Store {
    /// Claims for the notice of `claim.year` the accounts that are owed it, among the
    /// `claim.window` accounts after `claim.after` in the order of their identifiers,
    /// up to `claim.most` of them: those that are in use with an address of their own,
    /// made at `claim.made_before` or earlier, and owed that year's notice still (none
    /// delivered or refused, and no claim of it waiting for its outcome). Each is
    /// recorded as claimed at `claim.now`, under the privacy policy's version of then,
    /// in the transaction that claims it; one a concurrent claim took first is left to
    /// it.
    /// The accounts are held against any change as they are claimed and read again: one
    /// whose erasure began after the window was read is not claimed, and one whose
    /// erasure begins later waits for the claim, whose record it then de-identifies. One
    /// that another transaction holds (its erasure, or any change of it, under way) is
    /// passed over, and claimed by a later sweep if it is still owed the notice then.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a statement fails; nothing is claimed then.
    pub async fn claim_privacy_notices(
        &self,
        claim: NoticeClaim<'_>,
    ) -> Result<NoticeBatch, StoreError> {
        let window = claim.window.clamp(1, NOTICE_WINDOW_MOST);
        if claim.most == 0 {
            return Ok(NoticeBatch {
                claimed: Vec::new(),
                next_after: claim.after.map(str::to_owned),
            });
        }
        self.transaction(async |scope| {
            let (owed, next_after) = read_owed(scope, &claim, window).await?;
            let owed = hold_still_owed(scope, &owed).await?;
            let claimed = record_claims(scope, &owed, claim.year, claim.now).await?;
            Ok(NoticeBatch {
                claimed,
                next_after,
            })
        })
        .await
    }

    /// Whom the notice of `year` claimed for the account `user_id` goes to now: `None`
    /// if the account is owed no notice any more (it is leaving, its processing was
    /// stopped, it has no address of its own), or its claim has an outcome already, or
    /// is not there.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a query fails.
    pub async fn privacy_notice_recipient(
        &self,
        user_id: &str,
        year: i32,
    ) -> Result<Option<NoticeRecipient>, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope.sql(
                "SELECT u.email, COALESCE(s.language, 'auto') FROM users AS u \
                     LEFT JOIN user_settings AS s ON s.user_id = u.id WHERE ",
            );
            sql.push(OWED)
                .push_bind(" AND u.id = ", Id(user_id))
                .push(
                    " AND EXISTS (SELECT 1 FROM user_privacy_notice_log AS l \
                         WHERE l.user_id = u.id",
                )
                .push_bind(" AND l.notice_year = ", i64::from(year))
                .push(" AND l.delivered_at IS NULL AND l.refused_at IS NULL)");
            let Some(row) = scope.fetch_optional(sql).await? else {
                return Ok(None);
            };
            Ok(Some(NoticeRecipient {
                email: row.text(0)?,
                language: row.text(1)?,
                sources: account_origin::read_sources(scope, user_id).await?,
            }))
        })
        .await
    }
}

/// Writes to the record of `user_id`'s notice of `year` what became of its message at
/// `at`, in the transaction of `scope` that writes it to the message: delivered when it
/// was sent, refused when it was refused or suppressed; nothing for any other end, after
/// which the account is owed the notice again.
pub(crate) async fn record_outcome(
    scope: &mut Scope<'_>,
    user_id: &str,
    year: i64,
    outcome: MailOutcome,
    at: i64,
) -> Result<(), StoreError> {
    let column = match outcome {
        MailOutcome::Sent => "delivered_at",
        MailOutcome::Refused | MailOutcome::Suppressed => "refused_at",
        MailOutcome::GivenUp | MailOutcome::Withdrawn | MailOutcome::OverQuota => return Ok(()),
    };
    let mut sql = scope.sql("UPDATE user_privacy_notice_log SET ");
    sql.push(column)
        .push_bind(" = ", Time(at))
        .push_bind(" WHERE user_id = ", Id(user_id))
        .push_bind(" AND notice_year = ", year)
        .push(" AND delivered_at IS NULL AND refused_at IS NULL");
    scope.execute(sql).await?;
    Ok(())
}

/// Reads the accounts of the claim's window, and returns those owed its notice, up to
/// `claim.most`, with where the next claim reads from: after the last account claimed
/// when that many were found, after the last account read otherwise, and nowhere once
/// the window ran past the last account.
async fn read_owed(
    scope: &mut Scope<'_>,
    claim: &NoticeClaim<'_>,
    window: i64,
) -> Result<(Vec<String>, Option<String>), StoreError> {
    let mut sql = scope.sql("SELECT u.id, (");
    sql.push(OWED)
        .push_bind(" AND u.created_at <= ", Time(claim.made_before))
        .push(
            " AND NOT EXISTS (SELECT 1 FROM user_privacy_notice_log AS l \
             WHERE l.user_id = u.id",
        );
    push_answered_or_waiting(&mut sql, claim.year, claim.now);
    sql.push(")) FROM users AS u");
    if let Some(after) = claim.after {
        sql.push_bind(" WHERE u.id > ", Id(after));
    }
    sql.push_bind(" ORDER BY u.id LIMIT ", window);
    let rows = scope.fetch_all(sql).await?;
    let mut owed = Vec::new();
    let mut last = claim.after.map(str::to_owned);
    for row in &rows {
        if owed.len() == claim.most {
            return Ok((owed, last));
        }
        let user_id = row.id(0)?;
        if row.bool(1)? {
            owed.push(user_id.clone());
        }
        last = Some(user_id);
    }
    let read_to_the_end = i64::try_from(rows.len()).unwrap_or(i64::MAX) < window;
    Ok((owed, if read_to_the_end { None } else { last }))
}

/// Holds the accounts of `owed` against any change until the claim ends, and returns
/// those still owed a notice as they are held. The window was read without holding
/// anything: an account whose erasure began since then is left out, as is one another
/// transaction holds (`SKIP LOCKED`: its erasure, or another change of it, may be under
/// way, and the claim waits for nobody), and the erasure of one held here waits for
/// the claim, so that it finds the claim's record to de-identify.
async fn hold_still_owed(
    scope: &mut Scope<'_>,
    owed: &[String],
) -> Result<Vec<String>, StoreError> {
    if owed.is_empty() {
        return Ok(Vec::new());
    }
    let mut sql = scope.sql("SELECT u.id FROM users AS u WHERE u.id IN (");
    sql.bind_list(owed.iter().map(|id| Id(id)))
        .push(") AND ")
        .push(OWED)
        .push(" ORDER BY u.id");
    sql.push_lock(scope.skipping_held(RowLock::Share));
    scope
        .fetch_all(sql)
        .await?
        .iter()
        .map(|row| row.id(0))
        .collect()
}

/// Records the notice of `year` as claimed at `now` for each account of `owed`, under
/// the privacy policy's version of now, or claims again one whose message ended unsent
/// [`CLAIMED_AGAIN_AFTER`] after its claim or later, and queues each claimed notice's
/// message to the account's address; returns the accounts claimed, in order, without
/// those another transaction claimed or answered first.
async fn record_claims(
    scope: &mut Scope<'_>,
    owed: &[String],
    year: i32,
    now: i64,
) -> Result<Vec<String>, StoreError> {
    if owed.is_empty() {
        return Ok(Vec::new());
    }
    let mut sql = scope.sql(
        "INSERT INTO user_privacy_notice_log AS l (id, user_id, notice_year, \
         policy_version, claimed_at) SELECT v.id, v.user_id, v.notice_year, \
         COALESCE((SELECT privacy_version FROM instance WHERE id = 1), ''), v.claimed_at \
         FROM (VALUES ",
    );
    for (index, user_id) in owed.iter().enumerate() {
        let id = new_id();
        let open = if index == 0 { "(" } else { ", (" };
        sql.push_bind(open, Id(&id))
            .push_bind(", ", Id(user_id))
            .push_bind(", ", i64::from(year))
            .push_bind(", ", Time(now))
            .push(")");
    }
    sql.push(
        ") AS v (id, user_id, notice_year, claimed_at) \
         ON CONFLICT (user_id, notice_year) DO UPDATE SET claimed_at = EXCLUDED.claimed_at, \
         policy_version = EXCLUDED.policy_version \
         WHERE l.delivered_at IS NULL AND l.refused_at IS NULL \
         AND NOT EXISTS (SELECT 1 FROM mail_outbox AS m WHERE m.user_id = l.user_id \
         AND m.notice_year = l.notice_year AND m.outcome IS NULL)",
    )
    .push_bind(
        " AND l.claimed_at <= ",
        Time(now.saturating_sub(CLAIMED_AGAIN_AFTER)),
    )
    .push(" RETURNING l.user_id");
    let recorded = scope
        .fetch_all(sql)
        .await?
        .iter()
        .map(|row| row.id(0))
        .collect::<Result<Vec<String>, StoreError>>()?;
    queue_notices(scope, &recorded, year, now).await
}

/// Queues the message of the notice of `year` to each account of `claimed`, at its
/// address, in the claim's transaction; returns the accounts it was queued for, in
/// order. A message of the year that waits already for an account (a claim made at
/// the same moment) is left as it is, and no second is queued.
async fn queue_notices(
    scope: &mut Scope<'_>,
    claimed: &[String],
    year: i32,
    now: i64,
) -> Result<Vec<String>, StoreError> {
    if claimed.is_empty() {
        return Ok(Vec::new());
    }
    let kind = MailKind::PrivacyNotice;
    let mut sql = scope.sql(
        "INSERT INTO mail_outbox (id, kind, lane, recipient, user_id, notice_year, payload, \
         created_at, not_before) SELECT v.id, ",
    );
    sql.bind(kind.as_str())
        .push_bind(", ", i64::from(kind.lane().number()))
        .push_bind(", u.email, u.id, ", i64::from(year))
        .push(", '{}'::jsonb")
        .push_bind(", ", Time(now))
        .push_bind(", ", Time(now))
        .push(" FROM (VALUES ");
    for (index, user_id) in claimed.iter().enumerate() {
        let open = if index == 0 { "(" } else { ", (" };
        sql.push_bind(open, Id(&new_id()))
            .push_bind(", ", Id(user_id))
            .push(")");
    }
    sql.push(
        ") AS v (id, user_id) JOIN users AS u ON u.id = v.user_id \
         ON CONFLICT (user_id, notice_year) WHERE outcome IS NULL AND notice_year IS NOT NULL \
         DO NOTHING RETURNING id, user_id",
    );
    let rows = scope.fetch_all(sql).await?;
    let mut queued = Vec::with_capacity(rows.len());
    for row in &rows {
        let mail_id = row.id(0)?;
        let user_id = row.id(1)?;
        crate::mail_outbox::log_queued(&mail_id, kind);
        queued.push(user_id);
    }
    queued.sort_unstable();
    Ok(queued)
}
