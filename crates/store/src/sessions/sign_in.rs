//! Signing in: the account is held as the password or the provider's word found it, and its
//! session is stored in the same step.

use fvoci_model::Session;

use super::insert_session;
use crate::Store;
use crate::db::{Id, LockRank, RowLock, Scope};
use crate::error::StoreError;

impl Store {
    /// Stores a new session under the digest of its token, provided the password hash of
    /// its user is still `seen_password_hash`: the hash the password was checked
    /// against. Returns whether the session was stored. Its `last_used_at` is stored as
    /// its `created_at`. One of an account that waits to be deleted is stored too: it
    /// opens the way back and nothing else ([`Store::leaving_session`]).
    ///
    /// Checking a password takes a while. If the password is set anew in that time, the
    /// reset ends the user's sessions, and a session opened with the old password must
    /// not appear after it. The check and the insertion are one step, and a reset that
    /// is under way is waited for.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidId`] if the session's identifier is not one, and
    /// [`StoreError::Database`] if a session with the same identifier or the same token
    /// digest exists. A user that does not exist, also one named by text that is no
    /// identifier, has no password hash to be the seen one: the answer is `false`.
    pub async fn create_session(
        &self,
        session: &Session,
        token_digest: &str,
        seen_password_hash: &str,
    ) -> Result<bool, StoreError> {
        self.transaction(async |scope| {
            if hold_unchanged_account(scope, &session.user_id, seen_password_hash)
                .await?
                .is_none()
            {
                return Ok(false);
            }
            insert_session(scope, session, token_digest).await?;
            Ok(true)
        })
        .await
    }
}

/// What the account somebody signs in to is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SignedInto {
    /// In use: the session opens what is the account's.
    InUse,
    /// Waiting to be deleted: the session opens the way back and nothing else.
    Waiting,
    /// Processing-suspended: the session opens personal-data inspection and self-deletion
    /// without mutating memberships or discarding pending signups.
    Suspended,
}

/// What a sign-in that holds an account was proved by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Proof {
    /// The account's password, which a locked one is not.
    Password,
    /// A provider's word, which a lock on the password does not reach.
    Provider,
}

/// Holds the row of an account somebody can sign in to (one in use, or one that waits
/// to be deleted) whose password hash is still `seen_password_hash`, till the end of
/// the transaction, and says which of the two it is; `None` for anybody else, and for
/// an account whose password is locked: the password was what proved it. A reset of
/// the password waits for this, or this for it, and so does the link that locks it.
pub(crate) async fn hold_unchanged_account(
    scope: &mut Scope<'_>,
    user_id: &str,
    seen_password_hash: &str,
) -> Result<Option<SignedInto>, StoreError> {
    hold_account_proved_by(scope, user_id, seen_password_hash, Proof::Password).await
}

/// As [`hold_unchanged_account`], for a sign-in through a provider: a locked password
/// is no part of what proved it.
pub(crate) async fn hold_unchanged_account_for_provider(
    scope: &mut Scope<'_>,
    user_id: &str,
    seen_password_hash: &str,
) -> Result<Option<SignedInto>, StoreError> {
    hold_account_proved_by(scope, user_id, seen_password_hash, Proof::Provider).await
}

async fn hold_account_proved_by(
    scope: &mut Scope<'_>,
    user_id: &str,
    seen_password_hash: &str,
    proof: Proof,
) -> Result<Option<SignedInto>, StoreError> {
    let mut sql = scope.sql([
        "SELECT password_hash, deleted_at, password_locked_at, processing_suspended_at \
         FROM users WHERE (deleted_at IS NULL OR (",
        crate::users::WAITS,
        ")) AND id = ",
    ]);
    sql.bind(Id(user_id));
    sql.push_lock(scope.row_lock(LockRank::Users, user_id, RowLock::Share));
    let Some(row) = scope.fetch_optional(sql).await? else {
        return Ok(None);
    };
    if row.text(0)? != seen_password_hash
        || (proof == Proof::Password && row.opt_time(2)?.is_some())
    {
        return Ok(None);
    }
    Ok(Some(if row.opt_time(1)?.is_some() {
        SignedInto::Waiting
    } else if row.opt_time(3)?.is_some() {
        SignedInto::Suspended
    } else {
        SignedInto::InUse
    }))
}
