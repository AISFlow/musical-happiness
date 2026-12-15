//! Personal `.ics` calendar feed token lifecycle (`calendar_feed_tokens`): lookup,
//! session-locked issuance/rotation, constant-time verification, and revocation.

use fvoci_model::is_id;
use subtle::ConstantTimeEq as _;

use crate::Store;
use crate::db::{Id, LockRank, RowLock, Scope, Time};
use crate::error::StoreError;

/// Metadata of a user's stored calendar feed token (never holds the raw secret).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CalendarFeedTokenRecord {
    /// Owner account identifier.
    pub user_id: String,
    /// Creation timestamp in milliseconds since the Unix epoch.
    pub created_at: i64,
    /// Timestamp when a calendar client last fetched the feed, if ever.
    pub last_used_at: Option<i64>,
}

/// Active calendar feed token resolved by SHA-256 digest for an in-use account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveCalendarFeedToken {
    /// Owner account identifier.
    pub user_id: String,
    /// Owner's configured IANA time zone (`"auto"` or IANA zone name).
    pub time_zone: String,
    /// Owner's display name (falling back to username) for calendar metadata.
    pub owner_name: String,
    /// Creation timestamp in milliseconds since the Unix epoch.
    pub created_at: i64,
    /// Timestamp when the token was last used, if ever.
    pub last_used_at: Option<i64>,
}

/// Inputs required to create or rotate a user's `calendar_feed_tokens` row while proving
/// the issuing session is still live and unrotated under the account lock.
#[derive(Debug, Clone, Copy)]
pub struct NewCalendarFeedToken<'a> {
    /// Owner account identifier.
    pub user_id: &'a str,
    /// Issuing browser/app session UUID, revalidated under the account lock.
    pub session_id: &'a str,
    /// Digest of the presented session token, so a rotated session credential cannot issue.
    pub session_token_digest: &'a str,
    /// Lowercase hex SHA-256 digest of the raw calendar feed token.
    pub token_hash: &'a str,
    /// Creation timestamp in milliseconds since the Unix epoch.
    pub now: i64,
}

/// Outcome of attempting to issue or rotate a personal `.ics` calendar feed token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CalendarFeedIssuance {
    /// Token created or rotated and persisted.
    Issued(CalendarFeedTokenRecord),
    /// The issuing session ended (or rotated its credential) or the account is inactive.
    SessionEnded,
}

/// Revokes `user_id`'s personal calendar feed token inside the caller's transaction,
/// matching [`crate::api_tokens::revoke_of_user`] and [`crate::dav::revoke_of_user`].
pub(crate) async fn revoke_of_user(scope: &mut Scope<'_>, user_id: &str) -> Result<(), StoreError> {
    let mut sql = scope.sql("DELETE FROM calendar_feed_tokens WHERE user_id = ");
    sql.bind(Id(user_id));
    scope.execute(sql).await?;
    Ok(())
}

impl Store {
    /// Returns the stored calendar feed token metadata for `user_id`, if active.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    pub async fn calendar_feed_status(
        &self,
        user_id: &str,
    ) -> Result<Option<CalendarFeedTokenRecord>, StoreError> {
        if !is_id(user_id) {
            return Ok(None);
        }
        self.with_conn(async |scope| {
            let mut sql = scope.sql(
                "SELECT user_id, created_at, last_used_at \
                 FROM calendar_feed_tokens WHERE user_id = ",
            );
            sql.bind(Id(user_id));
            let Some(row) = scope.fetch_optional(sql).await? else {
                return Ok(None);
            };
            Ok(Some(CalendarFeedTokenRecord {
                user_id: row.id(0)?,
                created_at: row.time(1)?,
                last_used_at: row.opt_time(2)?,
            }))
        })
        .await
    }

    /// Creates or atomically rotates the calendar feed token for `new.user_id`, locking
    /// the account and issuing session so concurrent sign-in-ending paths or credential
    /// rotations cannot leave a live feed token behind.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidId`] if `new.user_id` is not an identifier, and
    /// [`StoreError::Database`] if the write fails.
    pub async fn upsert_calendar_feed_token(
        &self,
        new: NewCalendarFeedToken<'_>,
    ) -> Result<CalendarFeedIssuance, StoreError> {
        if !is_id(new.user_id) {
            return Err(StoreError::InvalidId(new.user_id.to_owned()));
        }
        if !is_id(new.session_id) {
            return Ok(CalendarFeedIssuance::SessionEnded);
        }
        self.transaction(async |scope| {
            let mut lock_user = scope.sql(
                "SELECT id FROM users WHERE deleted_at IS NULL \
                 AND processing_suspended_at IS NULL AND id = ",
            );
            lock_user.bind(Id(new.user_id)).push_lock(scope.row_lock(
                LockRank::Users,
                new.user_id,
                RowLock::Update,
            ));
            if !scope.exists(lock_user).await? {
                return Ok(CalendarFeedIssuance::SessionEnded);
            }
            let checked_at = new.now.max(scope.now_millis());
            let mut lock_session = scope.sql("SELECT id FROM sessions WHERE id = ");
            lock_session
                .bind(Id(new.session_id))
                .push_bind(" AND user_id = ", Id(new.user_id))
                .push_bind(" AND token_hash = ", new.session_token_digest)
                .push_bind(" AND expires_at > ", Time(checked_at))
                .push_lock(scope.row_lock(LockRank::Session, new.session_id, RowLock::Share));
            if !scope.exists(lock_session).await? {
                return Ok(CalendarFeedIssuance::SessionEnded);
            }
            let mut sql = scope.sql(
                "INSERT INTO calendar_feed_tokens (user_id, token_hash, created_at, last_used_at) \
                 VALUES (",
            );
            sql.bind(Id(new.user_id))
                .push_bind(", ", new.token_hash)
                .push_bind(", ", Time(new.now))
                .push(
                    ", NULL) ON CONFLICT (user_id) DO UPDATE \
                     SET token_hash = EXCLUDED.token_hash, \
                         created_at = EXCLUDED.created_at, \
                         last_used_at = NULL",
                );
            scope.execute(sql).await?;
            Ok(CalendarFeedIssuance::Issued(CalendarFeedTokenRecord {
                user_id: new.user_id.to_owned(),
                created_at: new.now,
                last_used_at: None,
            }))
        })
        .await
    }

    /// Revokes the calendar feed token for `user_id`. Returns whether a token existed.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the statement fails.
    pub async fn delete_calendar_feed_token(&self, user_id: &str) -> Result<bool, StoreError> {
        if !is_id(user_id) {
            return Ok(false);
        }
        self.with_write_conn(async |scope| {
            let mut sql = scope.sql("DELETE FROM calendar_feed_tokens WHERE user_id = ");
            sql.bind(Id(user_id));
            Ok(scope.execute(sql).await? > 0)
        })
        .await
    }

    /// Looks up a live calendar feed token by its lowercase hex SHA-256 digest and
    /// confirms the stored digest in constant time, returning `None` if no token matches
    /// or if the owning account is deactivated, erased, or processing-suspended.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    pub async fn live_calendar_feed_token(
        &self,
        token_hash: &str,
    ) -> Result<Option<LiveCalendarFeedToken>, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope.sql(
                "SELECT cft.user_id, cft.token_hash, COALESCE(us.time_zone, 'auto'), \
                 COALESCE(NULLIF(u.display_name, ''), u.username), \
                 cft.created_at, cft.last_used_at \
                 FROM calendar_feed_tokens AS cft \
                 JOIN users AS u ON u.id = cft.user_id \
                 LEFT JOIN user_settings AS us ON us.user_id = u.id \
                 WHERE cft.token_hash = ",
            );
            sql.bind(token_hash)
                .push(" AND u.deleted_at IS NULL")
                .push(" AND u.erased_at IS NULL")
                .push(" AND u.processing_suspended_at IS NULL");
            let Some(row) = scope.fetch_optional(sql).await? else {
                return Ok(None);
            };
            let stored_hash = row.text(1)?;
            if !bool::from(stored_hash.as_bytes().ct_eq(token_hash.as_bytes())) {
                return Ok(None);
            }
            Ok(Some(LiveCalendarFeedToken {
                user_id: row.id(0)?,
                time_zone: row.text(2)?,
                owner_name: row.text(3)?,
                created_at: row.time(4)?,
                last_used_at: row.opt_time(5)?,
            }))
        })
        .await
    }

    /// Records that the calendar feed token matching `(user_id, token_hash)` was fetched
    /// at `now`. Matching `token_hash` ensures a concurrent rotation is never overwritten
    /// by a stale fetch, and an older timestamp never moves `last_used_at` backwards.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the statement fails.
    pub async fn record_calendar_feed_use(
        &self,
        user_id: &str,
        token_hash: &str,
        now: i64,
    ) -> Result<(), StoreError> {
        if !is_id(user_id) {
            return Ok(());
        }
        self.with_write_conn(async |scope| {
            let mut sql = scope.sql("UPDATE calendar_feed_tokens SET last_used_at = ");
            sql.bind(Time(now))
                .push_bind(" WHERE user_id = ", Id(user_id))
                .push_bind(" AND token_hash = ", token_hash)
                .push_bind(" AND (last_used_at IS NULL OR last_used_at < ", Time(now))
                .push(")");
            scope.execute(sql).await?;
            Ok(())
        })
        .await
    }
}
