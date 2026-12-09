//! The challenges of WebAuthn ceremonies: given out once, taken once.
//!
//! A challenge is 32 random bytes the server makes, and the row that keeps it says what
//! it is for: to sign in (nobody's yet), or to make a passkey or step up (the session's
//! that asked). Taking it deletes it (`DELETE ... RETURNING`), so that an answer sent
//! twice, or by two requests at once, finds it once; one that is past its five minutes
//! is taken as none. What is left of those nobody answered goes with the clean-up of
//! the sessions ([`Store::clean_up_sessions`]).

use crate::Store;
use crate::db::{Id, OptId, Param, Time};
use crate::error::StoreError;

/// What a challenge is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChallengePurpose {
    /// To make a passkey, for the session that asked.
    Register,
    /// To sign in with a passkey, whoever's it is.
    Login,
    /// To step up the session that asked.
    StepUp,
}

impl ChallengePurpose {
    /// The value of the `purpose` column.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Register => "register",
            Self::Login => "login",
            Self::StepUp => "step_up",
        }
    }
}

/// A challenge as it is given out.
#[derive(Debug, Clone, Copy)]
pub struct NewChallenge<'a> {
    /// Its 32 bytes.
    pub challenge: &'a [u8],
    /// What it is for.
    pub purpose: ChallengePurpose,
    /// The session that asked and its user: `None` for one to sign in.
    pub session: Option<ChallengeHolder<'a>>,
    /// When it was made.
    pub now: i64,
    /// When it ends: no more than five minutes after `now`.
    pub expires_at: i64,
}

/// The session a challenge is bound to, and its user.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChallengeHolder<'a> {
    /// The user.
    pub user_id: &'a str,
    /// The session.
    pub session_id: &'a str,
}

/// A challenge taken: whose it was, if anybody's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TakenChallenge {
    /// The user of the session it was given to.
    pub user_id: Option<String>,
    /// The session it was given to.
    pub session_id: Option<String>,
}

impl TakenChallenge {
    /// Whether it was given to the session `session_id` of `user_id`.
    #[must_use]
    pub fn is_of(&self, user_id: &str, session_id: &str) -> bool {
        self.user_id.as_deref() == Some(user_id) && self.session_id.as_deref() == Some(session_id)
    }
}

impl Store {
    /// Keeps a challenge given out.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the statement fails, also for a session that
    /// is gone and for the same bytes given out twice (2^-256).
    pub async fn give_webauthn_challenge(&self, new: NewChallenge<'_>) -> Result<(), StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope.sql(
                "INSERT INTO webauthn_challenges \
                 (id, challenge, purpose, user_id, session_id, created_at, expires_at) VALUES (",
            );
            let holder = new.session;
            sql.bind(Id(&fvoci_model::new_id()))
                .push_bind(", ", Param::Bytes(new.challenge.to_vec()))
                .push_bind(", ", new.purpose.as_str())
                .push_bind(", ", OptId(holder.map_or("", |held| held.user_id)))
                .push_bind(", ", OptId(holder.map_or("", |held| held.session_id)))
                .push_bind(", ", Time(new.now))
                .push_bind(", ", Time(new.expires_at))
                .push(")");
            scope.execute(sql).await?;
            Ok(())
        })
        .await
    }

    /// Takes the challenge `challenge` given out for `purpose`, if it was and has not
    /// ended at `now`: it is gone after, whatever it was. `None` for one that was never
    /// given, was taken before, or ended.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the statement fails.
    pub async fn take_webauthn_challenge(
        &self,
        challenge: &[u8],
        purpose: ChallengePurpose,
        now: i64,
    ) -> Result<Option<TakenChallenge>, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope.sql("DELETE FROM webauthn_challenges WHERE challenge = ");
            sql.bind(Param::Bytes(challenge.to_vec()))
                .push_bind(" AND purpose = ", purpose.as_str())
                .push(" RETURNING user_id, session_id, expires_at");
            let Some(row) = scope.fetch_optional(sql).await? else {
                return Ok(None);
            };
            if row.time(2)? <= now {
                return Ok(None);
            }
            Ok(Some(TakenChallenge {
                user_id: row.opt_id(0)?,
                session_id: row.opt_id(1)?,
            }))
        })
        .await
    }

    /// How many challenges to sign in are given out and not ended at `now`: what the
    /// server holds for nobody, which it bounds.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    pub async fn open_login_challenges(&self, now: i64) -> Result<i64, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope.sql(
                "SELECT count(*) FROM webauthn_challenges WHERE purpose = 'login' \
                 AND expires_at > ",
            );
            sql.bind(Time(now));
            scope.one(sql, "the count of challenges").await
        })
        .await
    }
}

/// Deletes the challenges that ended by `now`; says how many.
pub(crate) async fn delete_ended_challenges(
    scope: &mut crate::db::Scope<'_>,
    now: i64,
) -> Result<u64, StoreError> {
    let mut sql = scope.sql("DELETE FROM webauthn_challenges WHERE expires_at <= ");
    sql.bind(Time(now));
    scope.execute(sql).await
}
