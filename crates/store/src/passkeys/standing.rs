//! Passkey enrollment provenance (`made_by_step_up`) and email-revert cleanup.

use fvoci_model::passkey::{PASSKEY_PASSWORD_COOLDOWN_MILLIS, PasskeyMadeBy};

use crate::Store;
use crate::db::{Id, Scope, Time};
use crate::directory;
use crate::error::StoreError;

/// How and when a passkey was enrolled, used to enforce an organization's passkey
/// step-up policy cooldown for passkeys minted under a password step-up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PasskeyStanding {
    /// When the passkey was registered, in milliseconds since the Unix epoch.
    pub created_at: i64,
    /// How the account proved itself when registering the passkey.
    pub made_by: PasskeyMadeBy,
}

impl Store {
    /// Reads how and when `passkey_id` of `user_id` was registered; `None` if the user
    /// has no such passkey.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails, and [`StoreError::Corrupt`]
    /// if `made_by_step_up` holds an unknown value.
    pub async fn passkey_standing(
        &self,
        user_id: &str,
        passkey_id: &str,
    ) -> Result<Option<PasskeyStanding>, StoreError> {
        self.with_conn(async |scope| standing_of(scope, user_id, passkey_id).await)
            .await
    }
}

/// Reads the enrollment standing of `passkey_id` for `user_id` within `scope`.
pub(super) async fn standing_of(
    scope: &mut Scope<'_>,
    user_id: &str,
    passkey_id: &str,
) -> Result<Option<PasskeyStanding>, StoreError> {
    let mut sql = scope.sql("SELECT created_at, made_by_step_up FROM user_passkeys WHERE id = ");
    sql.bind(Id(passkey_id))
        .push_bind(" AND user_id = ", Id(user_id));
    let Some(row) = scope.fetch_optional(sql).await? else {
        return Ok(None);
    };
    let made_by = row
        .text(1)?
        .parse::<PasskeyMadeBy>()
        .map_err(|reason| StoreError::Corrupt {
            column: "made_by_step_up",
            reason,
        })?;
    Ok(Some(PasskeyStanding {
        created_at: row.time(0)?,
        made_by,
    }))
}

/// Resolves the `made_by_step_up` value stored for a newly registered passkey: a passkey
/// registered via a passkey step-up whose parent passkey is itself password-minted and
/// still in cooldown for a `require_passkey` organization the user administers inherits
/// [`PasskeyMadeBy::Password`] so a stolen password cannot launder a fresh passkey into
/// immediate `PasskeyOnly` trust.
pub(super) async fn effective_made_by(
    scope: &mut Scope<'_>,
    user_id: &str,
    requested: PasskeyMadeBy,
    step_up_passkey_id: Option<&str>,
    now: i64,
) -> Result<PasskeyMadeBy, StoreError> {
    if requested != PasskeyMadeBy::Passkey {
        return Ok(requested);
    }
    let Some(parent_id) = step_up_passkey_id else {
        return Ok(PasskeyMadeBy::Password);
    };
    let Some(parent) = standing_of(scope, user_id, parent_id).await? else {
        return Ok(PasskeyMadeBy::Password);
    };
    if parent.made_by == PasskeyMadeBy::Password
        && now.saturating_sub(parent.created_at) < PASSKEY_PASSWORD_COOLDOWN_MILLIS
        && directory::passkey_in_org_cooldown(scope, user_id, parent.created_at).await?
    {
        return Ok(PasskeyMadeBy::Password);
    }
    Ok(PasskeyMadeBy::Passkey)
}

/// The latest `created_at` among passkeys of `user_id`, if any exists.
pub(crate) async fn latest_created_at(
    scope: &mut Scope<'_>,
    user_id: &str,
) -> Result<Option<i64>, StoreError> {
    let mut latest = scope.sql("SELECT MAX(created_at) FROM user_passkeys WHERE user_id = ");
    latest.bind(Id(user_id));
    match scope.fetch_optional(latest).await? {
        Some(row) => row.opt_time(0),
        None => Ok(None),
    }
}

/// Removes every passkey of `user_id` registered strictly after `after` (milliseconds
/// since the Unix epoch) and returns how many were removed; passkeys created at or
/// before `after` stay.
pub(crate) async fn remove_made_after(
    scope: &mut Scope<'_>,
    user_id: &str,
    after: i64,
) -> Result<u64, StoreError> {
    let mut sql = scope.sql("DELETE FROM user_passkeys WHERE user_id = ");
    sql.bind(Id(user_id))
        .push_bind(" AND created_at > ", Time(after));
    scope.execute(sql).await
}

/// Clears passkey step-up state on any session of `user_id` that stepped up with
/// `passkey_id` before that passkey is deleted.
pub(super) async fn clear_step_up_of_passkey(
    scope: &mut Scope<'_>,
    user_id: &str,
    passkey_id: &str,
) -> Result<(), StoreError> {
    let mut sql = scope.sql(
        "UPDATE sessions SET stepped_up_at = NULL, step_up_method = NULL, \
         step_up_passkey_id = NULL WHERE step_up_passkey_id = ",
    );
    sql.bind(Id(passkey_id))
        .push_bind(" AND user_id = ", Id(user_id))
        .of_account(user_id);
    scope.execute(sql).await?;
    Ok(())
}
