//! The drain's side of the outbox: a message is claimed under a lease, tried again or
//! finished, and its lease is let go.

use fvoci_model::{MailError, MailKind, MailOutcome, new_id};

use super::{
    CLAIMED_COLUMNS, ClaimedMail, LET_GO, MailAttempt, MailClaim, MailPayload, claimed_from_row,
    is_still_claimed, push_due, push_outcome,
};
use crate::Store;
use crate::db::{Id, Param, RowLock, Time};
use crate::error::StoreError;
use crate::server_lock::{ServerFence, push_fence};

impl Store {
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
    /// the same transaction. Scrubs `recipient` on finished `edu_verification` rows so
    /// academic addresses are never retained in the outbox. Returns whether it was
    /// written: not once the message has an outcome, nor, but for [`MailOutcome::Sent`],
    /// once it is no more the claim's ([`ClaimedMail::lease`]). That it was sent is so
    /// whoever holds it now: written, it keeps the claim that came next from sending it
    /// again ([`Store::still_claimed`]).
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
            if mail.kind == MailKind::EduVerification {
                sql.push(", recipient = ''");
            }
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
