//! Password changes, rehashes, locks, and operator resets.

use fvoci_model::User;

use super::Lookup;
use crate::Store;
use crate::db::{Id, Scope, Time};
use crate::error::StoreError;
use crate::password_reset;
use crate::sessions::{self, KeptSession, PasswordSet, SessionsEnded};

impl Store {
    /// Sets the password hash of the user with the given identifier and deletes their
    /// sessions, except the one named: the session the password was changed through
    /// stays, every other device has to sign in again with the new password. The
    /// session that stays is found under `kept_session_token_digest` from then on: what
    /// it could do has changed, so its old token is no longer accepted.
    ///
    /// The hash is replaced only while it is still `seen_password_hash`, the hash the
    /// old password was checked against, and is not locked (`lock_password`). Returns
    /// whether it was: `false` if the password was set anew or locked in the meantime,
    /// and nothing is changed then.
    ///
    /// All of it happens or none.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a statement fails.
    pub async fn change_user_password(
        &self,
        user_id: &str,
        seen_password_hash: &str,
        password_hash: &str,
        kept_session_id: &str,
        kept_session_token_digest: &str,
    ) -> Result<Option<SessionsEnded>, StoreError> {
        // A first password changes which sessions the account's own space takes
        // (`SessionTaken::of_space`): what was read of that is read again.
        let space = if seen_password_hash.is_empty() {
            self.space_of(user_id).await?
        } else {
            None
        };
        self.transaction(async |scope| {
            let now = scope.now_millis();
            let mut sql = scope.sql("UPDATE users SET ");
            sql.push_bind("password_hash = ", password_hash)
                .push_bind(", updated_at = ", Time(now))
                .push_bind(" WHERE deleted_at IS NULL AND id = ", Id(user_id))
                .push_bind(" AND password_hash = ", seen_password_hash)
                .push(" AND password_locked_at IS NULL");
            if scope.execute(sql).await? == 0 {
                return Ok(None);
            }
            if let Some(space) = &space {
                scope.invalidate_visibility_of(space)?;
            }
            let kept = KeptSession::Only(kept_session_id);
            let ended = sessions::end_sign_ins_of_user(scope, user_id, kept).await?;
            sessions::replace_token_digest(scope, kept_session_id, kept_session_token_digest)
                .await?;
            password_reset::end_links_of_user(scope, user_id).await?;
            Ok(Some(ended))
        })
        .await
    }

    /// Replaces a user's password hash by one made from the same password with other
    /// parameters, provided the stored hash is still `old_hash`. Sessions stay: the
    /// password did not change. Returns whether the hash was replaced; it is not if the
    /// password was changed in the meantime.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the statement fails.
    pub async fn replace_password_hash(
        &self,
        user_id: &str,
        old_hash: &str,
        new_hash: &str,
    ) -> Result<bool, StoreError> {
        self.with_write_conn(async |scope| {
            let mut sql = scope.sql("UPDATE users SET ");
            sql.push_bind("password_hash = ", new_hash)
                .push_bind(" WHERE id = ", Id(user_id))
                .push_bind(" AND password_hash = ", old_hash);
            Ok(scope.execute(sql).await? > 0)
        })
        .await
    }
}

/// Sets the password hash of the user that `lookup` selects, deleted or not, and ends
/// a lock on the password: the operator set it.
async fn update_password(
    scope: &mut Scope<'_>,
    lookup: Lookup<'_>,
    password_hash: &str,
) -> Result<(), StoreError> {
    let now = scope.now_millis();
    let mut sql = scope.sql("UPDATE users SET ");
    sql.push_bind("password_hash = ", password_hash)
        .push(", password_locked_at = NULL")
        .push_bind(", updated_at = ", Time(now))
        .push(" WHERE ");
    lookup.push_condition(&mut sql);
    if scope.execute(sql).await? == 0 {
        let (Lookup::Id(user) | Lookup::Username(user) | Lookup::Email(user)) = lookup;
        return Err(StoreError::UserNotFound(user.to_owned()));
    }
    Ok(())
}

/// Locks the password of the account at `now`, if it has one: it is taken nowhere, as
/// the proof of a login or of anything a session asks, until a new one is set through a
/// reset link or by the operator. The hash stays, so the account still has a password:
/// a session made through a provider opens no more of it than it did.
pub(crate) async fn lock_password(
    scope: &mut Scope<'_>,
    user_id: &str,
    now: i64,
) -> Result<(), StoreError> {
    let mut sql = scope.sql("UPDATE users SET password_locked_at = ");
    sql.bind(Time(now))
        .push_bind(", updated_at = ", Time(now))
        .push_bind(" WHERE password_hash <> '' AND id = ", Id(user_id));
    scope.execute(sql).await?;
    Ok(())
}

/// Whether the account `user_id` has a password to sign in with, by the same rule as
/// [`User::has_password`].
pub(crate) async fn has_password(scope: &mut Scope<'_>, user_id: &str) -> Result<bool, StoreError> {
    let mut sql = scope.sql("SELECT password_hash FROM users WHERE id = ");
    sql.bind(Id(user_id));
    match scope.fetch_optional(sql).await? {
        Some(row) => Ok(User::has_password_hash(&row.text(0)?)),
        None => Ok(false),
    }
}

/// Sets the password hash of the user with the given name, in any letter case, and
/// deletes their sessions; returns that user and the sessions that ended.
///
/// # Errors
///
/// Returns [`StoreError::UserNotFound`] if no user has that name.
pub(crate) async fn reset_password(
    scope: &mut Scope<'_>,
    username: &str,
    password_hash: &str,
) -> Result<PasswordSet, StoreError> {
    let lookup = Lookup::Username(username);
    update_password(scope, lookup, password_hash).await?;
    let mut sql = scope.sql("SELECT id FROM users WHERE ");
    lookup.push_condition(&mut sql);
    let row = scope
        .fetch_optional(sql)
        .await?
        .ok_or_else(|| StoreError::UserNotFound(username.to_owned()))?;
    let user_id = row.id(0)?;
    let ended = sessions::end_sign_ins_of_user(scope, &user_id, KeptSession::None).await?;
    password_reset::end_links_of_user(scope, &user_id).await?;
    Ok(PasswordSet { user_id, ended })
}
