//! The suppression list of outgoing mail and the record of the mail providers' events:
//! no organization's. An address is only ever a keyed digest here (64 lower-case
//! hexadecimal digits); the server makes it, and the store never sees the address.
//!
//! An event is taken once: its identifier is recorded in the transaction that applies
//! it, so the same event delivered again changes nothing. A bounce for good and a
//! complaint put their addresses on the list at once; a bounce for a while is counted
//! within a window, and puts its address on the list when the count reaches the
//! threshold.

use fvoci_model::{MailEventSource, MailSuppression, MailSuppressionReason, new_id};

use crate::db::{Id, Row, RowLock, Scope, Time};
use crate::{Store, StoreError};

pub(crate) mod operator;

/// The columns a [`MailSuppression`] is read from, in [`suppression_from_row`]'s order.
pub(crate) const SUPPRESSION_COLUMNS: &str = "id, address_digest, reason, source, first_seen_at, \
     last_seen_at, suppressed_at, event_count";

/// What one event of a provider says of its recipients.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MailEventKind {
    /// The message bounced for good.
    HardBounce,
    /// The message bounced for a while (a full mailbox, a server that was down).
    SoftBounce,
    /// The recipient complained of the message.
    Complaint,
}

/// How bounces for a while put an address on the list: `threshold` of them within
/// `window_millis` of the first; a threshold of 0 never does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SoftBouncePolicy {
    /// How many bounces for a while suppress an address; 0 for never.
    pub threshold: u32,
    /// How long a window of them lasts, in milliseconds.
    pub window_millis: i64,
}

/// One event of a provider, as the server verified and read it.
#[derive(Debug, Clone, Copy)]
pub struct NewMailEvent<'a> {
    /// Who reported it; never [`MailEventSource::Operator`].
    pub source: MailEventSource,
    /// Its identifier, as its source gave it (1-200 characters).
    pub event_id: &'a str,
    /// What it says of its recipients.
    pub kind: MailEventKind,
    /// The keyed digests of its recipients' addresses.
    pub address_digests: &'a [String],
    /// When the source says it happened, in milliseconds since the Unix epoch.
    pub occurred_at: i64,
    /// When the server received it, in milliseconds since the Unix epoch.
    pub received_at: i64,
}

/// What became of an event.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MailEventTaken {
    /// It had been taken before, and changed nothing now.
    pub duplicate: bool,
    /// The addresses it put on the list.
    pub suppressed: u32,
    /// The addresses whose bounces for a while it counted, without putting them on the
    /// list.
    pub counted: u32,
}

impl Store {
    /// Takes one event of a provider: records its identifier and, unless that was
    /// recorded before, applies it to each of its recipients, all in one transaction.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a statement fails; nothing is recorded then.
    pub async fn take_mail_event(
        &self,
        event: &NewMailEvent<'_>,
        policy: SoftBouncePolicy,
    ) -> Result<MailEventTaken, StoreError> {
        // One order for every transaction, so that two events of the same addresses
        // never wait for each other's rows.
        let mut digests: Vec<&str> = event.address_digests.iter().map(String::as_str).collect();
        digests.sort_unstable();
        digests.dedup();
        self.transaction(async |scope| {
            let mut record =
                scope.sql("INSERT INTO mail_events (source, event_id, received_at) VALUES (");
            record
                .bind(event.source.as_str())
                .push_bind(", ", event.event_id)
                .push_bind(", ", Time(event.received_at))
                .push(") ON CONFLICT DO NOTHING");
            if scope.execute(record).await? == 0 {
                return Ok(MailEventTaken {
                    duplicate: true,
                    ..MailEventTaken::default()
                });
            }
            let mut taken = MailEventTaken::default();
            for digest in digests {
                scope.take_address_turn(digest).await?;
                let applied = match event.kind {
                    MailEventKind::HardBounce => {
                        let reason = MailSuppressionReason::HardBounce;
                        suppress(scope, digest, reason, event, policy).await?
                    }
                    MailEventKind::Complaint => {
                        let reason = MailSuppressionReason::Complaint;
                        suppress(scope, digest, reason, event, policy).await?
                    }
                    MailEventKind::SoftBounce => count_soft(scope, digest, event, policy).await?,
                };
                match applied {
                    Applied::Suppressed => taken.suppressed += 1,
                    Applied::Counted => taken.counted += 1,
                    Applied::AlreadyThere => {}
                }
            }
            Ok(taken)
        })
        .await
    }

    /// Why the address of `digest` is on the suppression list, if it is.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    pub async fn mail_suppressed(
        &self,
        digest: &str,
    ) -> Result<Option<MailSuppressionReason>, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope.sql("SELECT reason FROM mail_suppressions WHERE address_digest = ");
            sql.bind(digest);
            match scope.first::<String>(sql).await? {
                Some(reason) => Ok(Some(parse(&reason)?)),
                None => Ok(None),
            }
        })
        .await
    }

    /// Forgets the events taken before `events_before`, and the windows of bounces for
    /// a while that began before `windows_before`. Returns how many rows went.
    ///
    /// An event changes the windows of its recipients in the order of their digests;
    /// the prune would delete them in the order of the table, and the two could each
    /// wait for a window the other holds. The prune passes over a window an event
    /// holds instead: the event changes it, or the next prune deletes it.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a statement fails.
    pub async fn prune_mail_events(
        &self,
        events_before: i64,
        windows_before: i64,
    ) -> Result<u64, StoreError> {
        self.transaction(async |scope| {
            let mut events = scope.sql("DELETE FROM mail_events WHERE received_at < ");
            events.bind(Time(events_before));
            let mut windows = scope.sql(
                "DELETE FROM mail_soft_bounces WHERE address_digest IN (SELECT \
                 address_digest FROM mail_soft_bounces WHERE window_started_at < ",
            );
            windows.bind(Time(windows_before));
            windows.push_lock(scope.skipping_held(RowLock::Update));
            windows.push(")");
            Ok(scope.execute(events).await? + scope.execute(windows).await?)
        })
        .await
    }
}

/// What one event did to one address.
enum Applied {
    /// It put the address on the list.
    Suppressed,
    /// It counted a bounce for a while of an address not on the list.
    Counted,
    /// The address was on the list already: its record says one more event.
    AlreadyThere,
}

/// Puts the address of `digest` on the list for `reason`, or counts one more event of
/// it if it is there already (keeping why it was put there). A count of bounces for a
/// while it had goes: into the record when its window is still open under `policy`, as
/// it would be had the hourly prune not run yet, and not when the window ended.
async fn suppress(
    scope: &mut Scope<'_>,
    digest: &str,
    reason: MailSuppressionReason,
    event: &NewMailEvent<'_>,
    policy: SoftBouncePolicy,
) -> Result<Applied, StoreError> {
    let first_seen = event.occurred_at.min(event.received_at);
    if seen_again(scope, digest, first_seen, event.received_at, 1).await? {
        return Ok(Applied::AlreadyThere);
    }
    let mut counted = scope.sql("DELETE FROM mail_soft_bounces WHERE address_digest = ");
    counted
        .bind(digest)
        .push(" RETURNING window_started_at, bounce_count");
    let window_ended = event.received_at.saturating_sub(policy.window_millis);
    let (first_seen, events) = match scope.fetch_optional(counted).await? {
        Some(row) if row.time(0)? > window_ended => {
            (row.time(0)?.min(first_seen), row.int(1)?.saturating_add(1))
        }
        Some(_) | None => (first_seen, 1),
    };
    insert_suppression(
        scope,
        &Suppression {
            digest,
            reason,
            source: event.source,
            first_seen,
            last_seen: event.received_at,
            events,
        },
    )
    .await
}

/// Counts one bounce for a while of the address of `digest`, and puts the address on
/// the list when the count reaches the policy's threshold: that many bounces within
/// one window's length. A window that ended starts again with this bounce. Events take
/// the address's turn in another order than they were received in: one received before
/// its window began moves the start back to it if the window's latest bounce is within
/// a window's length of it, and is not counted if not. An address on the list has one
/// more event counted.
async fn count_soft(
    scope: &mut Scope<'_>,
    digest: &str,
    event: &NewMailEvent<'_>,
    policy: SoftBouncePolicy,
) -> Result<Applied, StoreError> {
    let at = event.received_at;
    if seen_again(scope, digest, at, at, 1).await? {
        return Ok(Applied::AlreadyThere);
    }
    let ended = Time(at.saturating_sub(policy.window_millis));
    let fits = Time(at.saturating_add(policy.window_millis));
    let mut count = scope.sql(
        "INSERT INTO mail_soft_bounces AS counted (address_digest, source, \
         window_started_at, last_bounced_at, bounce_count) VALUES (",
    );
    count
        .bind(digest)
        .push_bind(", ", event.source.as_str())
        .push_bind(", ", Time(at))
        .push_bind(", ", Time(at))
        .push(
            ", 1) ON CONFLICT (address_digest) DO UPDATE SET source = EXCLUDED.source, \
             last_bounced_at = GREATEST(counted.last_bounced_at, EXCLUDED.last_bounced_at), \
             bounce_count = CASE WHEN counted.window_started_at <= ",
        )
        .bind(ended)
        .push(" THEN 1 WHEN counted.last_bounced_at < ")
        .bind(fits)
        .push(
            " THEN counted.bounce_count + 1 ELSE counted.bounce_count END, \
             window_started_at = CASE WHEN counted.window_started_at <= ",
        )
        .bind(ended)
        .push(" THEN EXCLUDED.window_started_at WHEN counted.last_bounced_at < ")
        .bind(fits)
        .push(
            " THEN LEAST(counted.window_started_at, EXCLUDED.window_started_at) \
             ELSE counted.window_started_at END \
             RETURNING window_started_at, bounce_count, last_bounced_at",
        );
    let row = scope
        .fetch_optional(count)
        .await?
        .ok_or_else(|| StoreError::not_found("soft bounce count"))?;
    let (window_started, bounces, last_bounced) = (row.time(0)?, row.int(1)?, row.time(2)?);
    if policy.threshold == 0 || bounces < i64::from(policy.threshold) {
        return Ok(Applied::Counted);
    }
    let mut done = scope.sql("DELETE FROM mail_soft_bounces WHERE address_digest = ");
    done.bind(digest);
    scope.execute(done).await?;
    insert_suppression(
        scope,
        &Suppression {
            digest,
            reason: MailSuppressionReason::SoftBounceThreshold,
            source: event.source,
            first_seen: window_started,
            last_seen: last_bounced,
            events: bounces,
        },
    )
    .await
}

/// Counts `events` more of the address of `digest` if it is on the list, seen from
/// `first_seen` to `last_seen`; whether it was.
pub(crate) async fn seen_again(
    scope: &mut Scope<'_>,
    digest: &str,
    first_seen: i64,
    last_seen: i64,
    events: i64,
) -> Result<bool, StoreError> {
    let mut sql = scope.sql("UPDATE mail_suppressions SET event_count = event_count + ");
    sql.bind(events)
        .push_bind(", first_seen_at = LEAST(first_seen_at, ", Time(first_seen))
        .push_bind("), last_seen_at = GREATEST(last_seen_at, ", Time(last_seen))
        .push_bind(") WHERE address_digest = ", digest);
    Ok(scope.execute(sql).await? > 0)
}

/// A suppression to write.
pub(crate) struct Suppression<'a> {
    pub(crate) digest: &'a str,
    pub(crate) reason: MailSuppressionReason,
    pub(crate) source: MailEventSource,
    pub(crate) first_seen: i64,
    pub(crate) last_seen: i64,
    pub(crate) events: i64,
}

/// Writes `suppression` unless its address is on the list already, which a transaction
/// beside this one may just have done: then one more event of it is counted.
async fn insert_suppression(
    scope: &mut Scope<'_>,
    suppression: &Suppression<'_>,
) -> Result<Applied, StoreError> {
    if insert_new_suppression(scope, suppression).await?.is_some() {
        return Ok(Applied::Suppressed);
    }
    seen_again(
        scope,
        suppression.digest,
        suppression.first_seen,
        suppression.last_seen,
        suppression.events,
    )
    .await?;
    Ok(Applied::AlreadyThere)
}

/// Writes `suppression` if its address is not on the list, suppressed at its
/// `last_seen`; the row it wrote, or `None` if the address was there.
pub(crate) async fn insert_new_suppression(
    scope: &mut Scope<'_>,
    suppression: &Suppression<'_>,
) -> Result<Option<MailSuppression>, StoreError> {
    let id = new_id();
    let mut sql = scope.sql(
        "INSERT INTO mail_suppressions (id, address_digest, reason, source, first_seen_at, \
         last_seen_at, suppressed_at, event_count) VALUES (",
    );
    sql.bind(Id(&id))
        .push_bind(", ", suppression.digest)
        .push_bind(", ", suppression.reason.as_str())
        .push_bind(", ", suppression.source.as_str())
        .push_bind(
            ", ",
            Time(suppression.first_seen.min(suppression.last_seen)),
        )
        .push_bind(", ", Time(suppression.last_seen))
        .push_bind(", ", Time(suppression.last_seen))
        .push_bind(", ", suppression.events.max(1))
        .push(") ON CONFLICT (address_digest) DO NOTHING RETURNING ")
        .push(SUPPRESSION_COLUMNS);
    match scope.fetch_optional(sql).await? {
        Some(row) => Ok(Some(suppression_from_row(&row)?)),
        None => Ok(None),
    }
}

/// A suppression of [`SUPPRESSION_COLUMNS`].
pub(crate) fn suppression_from_row(row: &Row) -> Result<MailSuppression, StoreError> {
    Ok(MailSuppression {
        id: row.id(0)?,
        address_ref: format!("hmac-sha256:{}", row.text(1)?),
        reason: parse(&row.text(2)?)?,
        source: row
            .text(3)?
            .parse()
            .map_err(|error| StoreError::Schema(format!("{error}")))?,
        first_seen_at: row.time(4)?,
        last_seen_at: row.time(5)?,
        suppressed_at: row.time(6)?,
        event_count: row.int(7)?,
    })
}

/// The reason a row holds.
fn parse(reason: &str) -> Result<MailSuppressionReason, StoreError> {
    reason
        .parse()
        .map_err(|error| StoreError::Schema(format!("{error}")))
}
