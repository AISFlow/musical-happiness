//! The outbox of outgoing mail (`mail_outbox`): one row a message to one recipient,
//! queued in the transaction of what causes it, claimed by the server that holds the
//! lock, and given its outcome once.
//!
//! A claim takes one due row (`not_before` past, no outcome, no lease that runs) in the
//! order of the lanes and then of `not_before`, skipping a row another transaction
//! holds, and leases it in the same statement: the server sends it outside any
//! transaction and then writes what became of it ([`Store::finish_mail`]) or when to try
//! it again ([`Store::retry_mail`]). Every claim counts an attempt, so a message that
//! stops the server every time it is sent reaches the last attempt too. A lease is let
//! go of by the server that took it; one left by a server that stopped is let go of
//! when the next one starts ([`Store::release_mail_leases`]): the message it held may
//! have been sent already, and is sent again.
//!
//! Only the server claims, and lets go of what others left: both ask for the proof of
//! its lock ([`crate::ServerFence`]), which the database checks in the same statement,
//! so a server whose lock is gone claims nothing from that moment, whether or not it
//! has seen the loss. Each claim marks the lease as its own (`leased_by`,
//! [`ClaimedMail::lease`]), and a claimed message is the claim's while that mark is
//! the message's: the server asks so before it writes the message
//! ([`Store::still_claimed`]), and what the claim writes after needs it, so a write
//! of a claim that was let go of (a server that lost its lock, a write tried again
//! after it committed) changes nothing of the claim that came next. A message that
//! was sent is the one exception: that is written whoever claims it now.
//!
//! The table is no organization's: see its comment in the baseline.

use fvoci_model::{MailError, MailKind, MailLane, MailOutcome, new_id};

use crate::Store;
use crate::db::{Id, OptId, OptTime, Param, Row, RowLock, Scope, Sql, Time};
use crate::error::StoreError;
use crate::server_lock::{ServerFence, push_fence};

mod upkeep;

pub use upkeep::{LaneDepth, PrunedMail};

/// What a message is written from when its turn comes, as the server serialized it: a
/// JSON object. The store keeps it as it is given.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MailPayload(String);

impl MailPayload {
    /// The payload of `json`, the text of a JSON object.
    #[must_use]
    pub fn new(json: String) -> Self {
        Self(json)
    }

    /// The JSON text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// One message to queue.
#[derive(Debug, Clone, Copy)]
pub struct NewMail<'a> {
    /// Its identifier, made by the caller: what it seals is sealed for it.
    pub id: &'a str,
    /// What it is.
    pub kind: MailKind,
    /// The one address it goes to.
    pub recipient: &'a str,
    /// The account it is about, if one: it goes with the account.
    pub user_id: Option<&'a str>,
    /// The organization of an invitation or a due reminder; none for any other kind.
    pub org_id: Option<&'a str>,
    /// What it is written from.
    pub payload: &'a MailPayload,
    /// When it is queued, in milliseconds since the Unix epoch: it is due at once.
    pub now: i64,
}

/// A message whose recipient the transaction that queues it decides: the notice of a
/// changed address, to the address before, which only the change reads.
#[derive(Debug, Clone, Copy)]
pub struct MailDraft<'a> {
    /// Its identifier, made by the caller.
    pub id: &'a str,
    /// What it is written from.
    pub payload: &'a MailPayload,
}

impl<'a> MailDraft<'a> {
    /// The message of `kind` this draft is, to `recipient`, about the account
    /// `user_id`, queued at `now`.
    pub(crate) fn to(
        self,
        kind: MailKind,
        recipient: &'a str,
        user_id: &'a str,
        now: i64,
    ) -> NewMail<'a> {
        NewMail {
            id: self.id,
            kind,
            recipient,
            user_id: Some(user_id),
            org_id: None,
            payload: self.payload,
            now,
        }
    }
}

/// What one claim may take.
#[derive(Debug, Clone, Copy)]
pub struct MailClaim<'a> {
    /// Now, in milliseconds since the Unix epoch.
    pub now: i64,
    /// Until when the row it takes is the claimer's.
    pub lease_until: i64,
    /// The lanes it takes from, first first.
    pub lanes: &'a [MailLane],
    /// Organizations whose messages it passes over: those that hold their share of the
    /// sending.
    pub passing_orgs: &'a [String],
    /// Messages it passes over: those the claimer is sending.
    pub passing: &'a [String],
}

/// A message a claim took.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClaimedMail {
    /// Its identifier.
    pub id: String,
    /// What it is.
    pub kind: MailKind,
    /// The one address it goes to.
    pub recipient: String,
    /// The account it is about, if one.
    pub user_id: Option<String>,
    /// The organization of an invitation or a due reminder.
    pub org_id: Option<String>,
    /// The year of a privacy notice.
    pub notice_year: Option<i32>,
    /// What it is written from.
    pub payload: MailPayload,
    /// When it was queued.
    pub created_at: i64,
    /// The attempts it had, this claim's included.
    pub attempts: i64,
    /// This claim's mark on the lease: the message is the claim's while it has this
    /// one, and not once it was let go of, taken by another claim or ended.
    pub lease: String,
}

/// What renewing or creating a link for a claimed message did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MailRenewal<T> {
    /// The link was renewed or created.
    Renewed(T),
    /// The message is still claimed by this worker, but its cause no longer stands
    /// (ended, confirmed, cancelled, superseded by a newer message, or account gone).
    Withdrawn,
    /// The message is no longer held by this claim (its lease was taken, it was
    /// withdrawn concurrently, or the server's advisory lock was lost).
    NotHeld,
}

/// Whether an attempt that did not send its message counts among the message's
/// attempts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MailAttempt {
    /// It does: the way asked for later, or the message could not be written.
    Counted,
    /// It is given back: the way was closed, or the server stopped before it tried.
    GivenBack,
}

/// Queues `mail` in the transaction of `scope`, and says whether it was held past its
/// organization's mail of the month: then it ends `over_quota` as it is queued, unsent
/// ([`crate::entitlements::over_mail_quota`]). Logs it by its id and kind (no address)
/// where it is queued: in the span of the request that queues it, if one does, which
/// names the request. Every line of its sending names the id (`mail_id`), so the one
/// leads to the other. A transaction that rolls back after leaves a line whose message
/// never comes.
pub(crate) async fn insert_mail(
    scope: &mut Scope<'_>,
    mail: &NewMail<'_>,
) -> Result<bool, StoreError> {
    let held = crate::entitlements::over_mail_quota(scope, mail).await?;
    let ended = held.then_some(MailOutcome::OverQuota.as_str().to_owned());
    let mut sql = scope.sql(
        "INSERT INTO mail_outbox (id, kind, lane, recipient, user_id, org_id, payload, \
         created_at, not_before, outcome, outcome_at) VALUES (",
    );
    sql.bind(Id(mail.id))
        .push_bind(", ", mail.kind.as_str())
        .push_bind(", ", i64::from(mail.kind.lane().number()))
        .push_bind(", ", mail.recipient)
        .push_bind(", ", OptId(mail.user_id.unwrap_or_default()))
        .push_bind(", ", OptId(mail.org_id.unwrap_or_default()))
        .push_bind(", ", Param::Jsonb(mail.payload.as_str().to_owned()))
        .push_bind(", ", Time(mail.now))
        .push_bind(", ", Time(mail.now))
        .push_bind(", ", Param::OptText(ended))
        .push_bind(", ", OptTime(held.then_some(mail.now)))
        .push(")");
    scope.execute(sql).await?;
    tracing::info!(mail_id = %mail.id, kind = mail.kind.as_str(), held, "mail queued");
    Ok(held)
}

/// Logs that the message `id` of `kind` was queued into `mail_outbox`, in the current
/// span so the drain's `mail_id` lines join back to what queued it.
pub(crate) fn log_queued(id: &str, kind: MailKind) {
    tracing::info!(mail_id = %id, kind = kind.as_str(), "mail queued");
}

/// Appends to a link-renewal `WHERE` clause that `mail` is still open under its own
/// lease and the lock `fence` proves is still held, without locking `mail_outbox`
/// ahead of the target table.
pub(crate) fn push_still_claimed(sql: &mut Sql, fence: &ServerFence, mail: &ClaimedMail) {
    sql.push(" AND EXISTS (SELECT 1 FROM mail_outbox AS m WHERE m.id = ")
        .bind(Id(&mail.id))
        .push_bind(" AND m.outcome IS NULL AND m.leased_by = ", Id(&mail.lease))
        .push(" AND");
    push_fence(sql, fence);
    sql.push(")");
}

/// Whether `mail` is still open under its own lease and the lock `fence` proves is
/// still held, within `scope`.
pub(crate) async fn is_still_claimed(
    scope: &mut Scope<'_>,
    fence: &ServerFence,
    mail: &ClaimedMail,
) -> Result<bool, StoreError> {
    let mut sql = scope.sql("SELECT 1 FROM mail_outbox WHERE id = ");
    sql.bind(Id(&mail.id))
        .push_bind(" AND outcome IS NULL AND leased_by = ", Id(&mail.lease))
        .push(" AND");
    push_fence(&mut sql, fence);
    scope.exists(sql).await
}

/// Pushes, after the link's own columns in the `SET` of a renewal for `mail`, that the
/// link is `mail`'s: `token_mail_id` and `token_mail_queued_at`, the message that made
/// it and when it was queued.
pub(crate) fn push_link_maker(sql: &mut Sql, mail: &ClaimedMail) {
    sql.push_bind(", token_mail_id = ", Id(&mail.id))
        .push_bind(", token_mail_queued_at = ", Time(mail.created_at));
}

/// Pushes, into the `WHERE` of a renewal for `mail`, that no message queued after it
/// made the link: that one's link stands, and an older message's attempt, a retry or
/// one let go of and claimed again, makes none. The condition is on the row the
/// renewal writes, so one that waited for a newer renewal's commit reads it again.
pub(crate) fn push_no_newer_maker(sql: &mut Sql, mail: &ClaimedMail) {
    sql.push_bind(
        " AND (token_mail_id IS NULL OR (token_mail_queued_at, token_mail_id) <= (",
        Time(mail.created_at),
    )
    .push_bind(", ", Id(&mail.id))
    .push("))");
}

/// Withdraws the messages of `user_id` that make a link anew at each attempt under what
/// the account is (a reset, the link of a change of address), in the transaction that
/// ends those links: those that wait, and one being sent, whose sending then finds
/// it no longer its own ([`Store::still_claimed`]) or makes no link
/// ([`Store::create_mailed_password_reset`]).
pub(crate) async fn withdraw_links_of_user(
    scope: &mut Scope<'_>,
    user_id: &str,
) -> Result<(), StoreError> {
    withdraw_of_user(
        scope,
        user_id,
        &[MailKind::PasswordReset, MailKind::EmailChange],
    )
    .await
}

/// Withdraws the open messages of `kinds` for `user_id` in the transaction of `scope`.
pub(crate) async fn withdraw_of_user(
    scope: &mut Scope<'_>,
    user_id: &str,
    kinds: &[MailKind],
) -> Result<(), StoreError> {
    if kinds.is_empty() {
        return Ok(());
    }
    let now = scope.now_millis();
    let mut sql = scope.sql("UPDATE mail_outbox SET ");
    push_outcome(&mut sql, MailOutcome::Withdrawn, now);
    sql.push_bind(" WHERE user_id = ", Id(user_id))
        .push(" AND kind IN (")
        .bind_list(kinds.iter().map(|kind| kind.as_str()))
        .push(") AND outcome IS NULL");
    scope.execute(sql).await?;
    Ok(())
}

/// The columns a [`ClaimedMail`] is read from, in [`claimed_from_row`]'s order.
const CLAIMED_COLUMNS: &str = "m.id, m.kind, m.recipient, m.user_id, m.org_id, \
     m.notice_year::bigint, m.payload::text, m.created_at, m.attempts::bigint, \
     m.leased_by";

fn claimed_from_row(row: &Row) -> Result<ClaimedMail, StoreError> {
    Ok(ClaimedMail {
        id: row.id(0)?,
        kind: parse(&row.text(1)?)?,
        recipient: row.text(2)?,
        user_id: row.opt_id(3)?,
        org_id: row.opt_id(4)?,
        notice_year: row
            .opt_int(5)?
            .map(i32::try_from)
            .transpose()
            .map_err(|error| StoreError::Schema(format!("a notice year: {error}")))?,
        payload: MailPayload(row.text(6)?),
        created_at: row.time(7)?,
        attempts: row.int(8)?,
        lease: row.id(9)?,
    })
}

fn parse<T: std::str::FromStr<Err: std::fmt::Display>>(text: &str) -> Result<T, StoreError> {
    text.parse()
        .map_err(|error| StoreError::Schema(format!("{error}")))
}

/// The lane the store keeps as `number`.
fn lane_of(number: i64) -> Result<MailLane, StoreError> {
    [MailLane::Recovery, MailLane::Invitations, MailLane::Notices]
        .into_iter()
        .find(|lane| i64::from(lane.number()) == number)
        .ok_or_else(|| StoreError::Schema(format!("no mail lane {number}")))
}

/// Writes `outcome` at `at` into an `UPDATE mail_outbox SET `, and lets go of the
/// lease, which no message with an outcome holds (`mail_outbox_lease_check`): what
/// every statement that ends a message writes.
pub(crate) fn push_outcome(sql: &mut Sql, outcome: MailOutcome, at: i64) {
    sql.push_bind("outcome = ", outcome.as_str())
        .push_bind(", outcome_at = ", Time(at))
        .push(", ")
        .push(LET_GO);
}

/// What lets go of a lease, in an `UPDATE mail_outbox SET `: its end and its claim's
/// mark together (`mail_outbox_lease_check`).
const LET_GO: &str = "leased_until = NULL, leased_by = NULL";

/// Appends to `sql` that the row `o` is due at `now` and leased by nobody.
fn push_due(sql: &mut Sql, now: i64) {
    sql.push_bind(" o.outcome IS NULL AND o.not_before <= ", Time(now))
        .push_bind(
            " AND (o.leased_until IS NULL OR o.leased_until <= ",
            Time(now),
        )
        .push(")");
}

impl Store {
    /// Queues every message of `mails`, all or none, in one transaction: for a cause
    /// that is no transaction of the store (a request that mails, a resend). Returns the
    /// kinds of those held past their organization's mail of the month, which ended
    /// `over_quota` unsent.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a statement fails; nothing is queued then.
    pub async fn queue_mail(&self, mails: &[NewMail<'_>]) -> Result<Vec<MailKind>, StoreError> {
        let mut held = Vec::new();
        if mails.is_empty() {
            return Ok(held);
        }
        self.transaction(async |scope| {
            for mail in mails {
                if insert_mail(scope, mail).await? {
                    held.push(mail.kind);
                }
            }
            Ok(held)
        })
        .await
    }

    /// Takes the first due message of `claim.lanes` that no transaction holds and the
    /// claim does not pass over, and leases it until `claim.lease_until` under a mark of
    /// its own, counting one attempt more, in one statement; nothing unless the lock
    /// `fence` proves is still held.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the statement fails; nothing is taken then.
    pub async fn claim_mail(
        &self,
        fence: &ServerFence,
        claim: &MailClaim<'_>,
    ) -> Result<Option<ClaimedMail>, StoreError> {
        if claim.lanes.is_empty() {
            return Ok(None);
        }
        self.with_write_conn(async |scope| {
            let mut sql = scope.sql("UPDATE mail_outbox AS m SET leased_until = ");
            sql.bind(Time(claim.lease_until))
                .push_bind(", leased_by = ", Id(&new_id()))
                .push(
                    ", attempts = m.attempts + 1 WHERE m.id = (SELECT o.id FROM mail_outbox \
                     AS o WHERE",
                );
            push_due(&mut sql, claim.now);
            sql.push(" AND o.lane IN (")
                .bind_list(claim.lanes.iter().map(|lane| i64::from(lane.number())))
                .push(")");
            if !claim.passing_orgs.is_empty() {
                sql.push(" AND (o.org_id IS NULL OR o.org_id NOT IN (")
                    .bind_list(claim.passing_orgs.iter().map(|org| Id(org)))
                    .push("))");
            }
            if !claim.passing.is_empty() {
                sql.push(" AND o.id NOT IN (")
                    .bind_list(claim.passing.iter().map(|id| Id(id)))
                    .push(")");
            }
            sql.push(" ORDER BY o.lane, o.not_before, o.id LIMIT 1");
            sql.push_lock(scope.skipping_held(RowLock::Update));
            sql.push(") AND");
            push_fence(&mut sql, fence);
            sql.push(" RETURNING ").push(CLAIMED_COLUMNS);
            scope
                .fetch_optional(sql)
                .await?
                .map(|row| claimed_from_row(&row))
                .transpose()
        })
        .await
    }

    /// Lets the claimed message `mail` go, to be tried again from `not_before`, keeping
    /// `error` as why the attempt did not send it, if one is given, and replacing its
    /// `payload` when `Some` (e.g. to preserve a minted child link across an uncertain
    /// delivery timeout); an `attempt` given back is not counted. Returns whether the
    /// message was still the claim's: without an outcome, and with its lease
    /// ([`ClaimedMail::lease`]); written once, so a write tried again after it committed
    /// changes nothing.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the statement fails.
    pub async fn retry_mail(
        &self,
        mail: &ClaimedMail,
        not_before: i64,
        error: Option<MailError>,
        attempt: MailAttempt,
        payload: Option<&MailPayload>,
    ) -> Result<bool, StoreError> {
        self.with_write_conn(async |scope| {
            let mut sql = scope.sql("UPDATE mail_outbox SET ");
            sql.push(LET_GO)
                .push_bind(", not_before = ", Time(not_before));
            if let Some(error) = error {
                sql.push_bind(", last_error = ", error.as_str());
            }
            if let Some(payload) = payload {
                sql.push_bind(", payload = ", Param::Jsonb(payload.as_str().to_owned()));
            }
            if attempt == MailAttempt::GivenBack {
                sql.push(", attempts = GREATEST(attempts - 1, 0)");
            }
            sql.push_bind(" WHERE id = ", Id(&mail.id))
                .push_bind(" AND outcome IS NULL AND leased_by = ", Id(&mail.lease));
            Ok(scope.execute(sql).await? > 0)
        })
        .await
    }

    /// Writes `outcome` at `at` to the claimed message `mail`, with `error` as why its
    /// last attempt did not send it, unless it has one; and, for a privacy notice that
    /// was sent, refused or suppressed, the same to its year's record of the notice, in
    /// the same transaction. Returns whether it was written: not once the message has
    /// an outcome, nor, but for [`MailOutcome::Sent`], once it is no more the claim's
    /// ([`ClaimedMail::lease`]). That it was sent is so whoever holds it now: written,
    /// it keeps the claim that came next from sending it again
    /// ([`Store::still_claimed`]).
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a statement fails; nothing is written then.
    pub async fn finish_mail(
        &self,
        mail: &ClaimedMail,
        outcome: MailOutcome,
        error: Option<MailError>,
        at: i64,
    ) -> Result<bool, StoreError> {
        self.transaction(async |scope| {
            let mut sql = scope.sql("UPDATE mail_outbox SET ");
            push_outcome(&mut sql, outcome, at);
            if let Some(error) = error {
                sql.push_bind(", last_error = ", error.as_str());
            }
            sql.push_bind(" WHERE id = ", Id(&mail.id))
                .push(" AND outcome IS NULL");
            if outcome != MailOutcome::Sent {
                sql.push_bind(" AND leased_by = ", Id(&mail.lease));
            }
            sql.push(" RETURNING user_id, notice_year::bigint");
            let Some(row) = scope.fetch_optional(sql).await? else {
                return Ok(false);
            };
            if let (Some(user_id), Some(year)) = (row.opt_id(0)?, row.opt_int(1)?) {
                crate::privacy_notices::record_outcome(scope, &user_id, year, outcome, at).await?;
            }
            Ok(true)
        })
        .await
    }

    /// Lets go of every lease: for a server that starts, holding the lock `fence`
    /// proves, after one that stopped while it sent; nothing unless that lock is still
    /// held. Returns how many messages were leased.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the statement fails.
    pub async fn release_mail_leases(&self, fence: &ServerFence) -> Result<u64, StoreError> {
        self.with_write_conn(async |scope| {
            let mut sql = scope.sql("UPDATE mail_outbox SET ");
            sql.push(LET_GO)
                .push(" WHERE outcome IS NULL AND leased_until IS NOT NULL AND");
            push_fence(&mut sql, fence);
            scope.execute(sql).await
        })
        .await
    }

    /// Whether the claimed message `mail` is still the claim's to send, and the lock
    /// `fence` proves still held: asked as its turn comes, before anything is made for
    /// it. Not once it has an outcome (a cause that ended withdrew it), is gone (its
    /// recipient's account was erased), or has another lease (the next server let go
    /// of it and claimed it again).
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    pub async fn still_claimed(
        &self,
        fence: &ServerFence,
        mail: &ClaimedMail,
    ) -> Result<bool, StoreError> {
        self.with_conn(async |scope| is_still_claimed(scope, fence, mail).await)
            .await
    }
}
