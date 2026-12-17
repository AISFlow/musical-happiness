//! Users, their settings, and their client state.
//!
//! Accounts belong to the service. Workspace people are selected by membership and
//! visibility in `directory.rs`; these account operations do not choose a workspace.
//!
//! An account is made in `accounts.rs`.

use std::collections::BTreeMap;

use fvoci_model::{
    CLIENT_STATE_MAX_ENTRIES, ClientStatePatch, User, UserSettings, UserSettingsPatch,
};

use crate::Store;
use crate::db::{FromRow, Id, LockRank, OptTime, Param, Row, RowLock, Scope, Sql, Time};
use crate::error::{StoreError, Taken};
use crate::person_names;

mod admin;
mod lookup;
mod passwords;
mod preferences;

pub use admin::AdminChange;
pub(crate) use admin::{follow_org_role, has_another_active_admin, lock_instance};
pub(crate) use lookup::{
    account_by_id, get_user_by_id, has_address, search_users, user_row_exists,
};
pub(crate) use passwords::{has_password, lock_password, reset_password};
use preferences::upsert_user_settings;
pub(crate) use preferences::{get_client_state, patch_client_state, stored_settings};

/// The columns of a user, in the order [`User::from_row`] reads them.
pub(crate) const USER_COLUMNS: &str = concat!(
    "id, username, email, password_hash, password_locked_at, created_at, updated_at, deleted_at, \
     is_admin, display_name, email_verified_at, terms_version, terms_accepted_at, \
     privacy_version, privacy_accepted_at, age_confirmed_at, processing_suspended_at, \
     processing_suspended_reason, ",
    person_names::name_columns!()
);

/// The order of a list of users: by when their accounts were made, and by identifier
/// where that is the same.
const OLDEST_FIRST: &str = " ORDER BY created_at, id";

/// The condition that an account waits to be deleted: its person asked, and may still
/// take the asking back (`account_deletion.rs`). Not once its erasing began.
pub(crate) const WAITS: &str = "delete_after IS NOT NULL AND erase_started_at IS NULL";

/// The columns of `user_settings` read for [`UserSettings`].
const USER_SETTINGS_COLUMNS: &str = "language, theme, density, card_open, haptics, week_start, \
                                     hour_cycle, time_zone, notify_mentions, notify_assignments, \
                                     notify_comments, notify_due, notify_automations";

impl Store {
    /// Sets and removes entries of the bag of client state of a user and returns the
    /// bag as it is afterwards, keyed by entry name.
    ///
    /// A name that is both set and removed ends up removed. Either all changes are
    /// stored or none. Whether the names and values are ones the bag takes is the
    /// caller's to check; how many there are is checked here, with the change.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::TooManyClientStateEntries`] if the bag would hold more than
    /// `fvoci_model::CLIENT_STATE_MAX_ENTRIES` entries, and [`StoreError::UserNotFound`]
    /// if there is no such user; nothing is stored then.
    pub async fn patch_client_state(
        &self,
        user_id: &str,
        patch: &ClientStatePatch,
    ) -> Result<BTreeMap<String, String>, StoreError> {
        self.transaction(async |scope| patch_client_state(scope, user_id, patch).await)
            .await
    }

    /// Returns what the user has set about how things are shown to them; what was never
    /// set, and what this build cannot read, is at its default.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    pub async fn get_user_settings(&self, user_id: &str) -> Result<UserSettings, StoreError> {
        self.with_conn(async |scope| stored_settings(scope, user_id).await)
            .await
    }

    /// Changes the settings `patch` names and returns all of them as they are
    /// afterwards. All or nothing.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::UserNotFound`] if there is no such user.
    pub async fn patch_user_settings(
        &self,
        user_id: &str,
        patch: &UserSettingsPatch,
    ) -> Result<UserSettings, StoreError> {
        self.transaction(async |scope| {
            lock_user(scope, user_id).await?;
            upsert_user_settings(scope, user_id, patch).await?;
            stored_settings(scope, user_id).await
        })
        .await
    }

    /// Returns the bag of client state of a user, keyed by entry name.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    pub async fn get_client_state(
        &self,
        user_id: &str,
    ) -> Result<BTreeMap<String, String>, StoreError> {
        self.with_conn(async |scope| get_client_state(scope, user_id).await)
            .await
    }
}

/// Starts the query for the users that are not deleted; conditions follow with `AND`.
fn select_users(scope: &Scope<'_>) -> Sql {
    scope.sql([
        "SELECT ",
        USER_COLUMNS,
        " FROM users WHERE deleted_at IS NULL",
    ])
}

pub(crate) async fn fetch_users(scope: &mut Scope<'_>, sql: Sql) -> Result<Vec<User>, StoreError> {
    scope.all(sql).await
}

impl FromRow for User {
    fn from_row(row: &Row) -> Result<Self, StoreError> {
        Ok(User {
            id: row.id(0)?,
            username: row.text(1)?,
            email: row.text(2)?,
            password_hash: row.text(3)?,
            password_locked_at: row.opt_time(4)?,
            // What is left of an erased account has no times (`users_by_id.rs`): the
            // model says zero.
            created_at: row.opt_time(5)?.unwrap_or_default(),
            updated_at: row.opt_time(6)?.unwrap_or_default(),
            deleted_at: row.opt_time(7)?,
            is_admin: row.bool(8)?,
            display_name: row.text(9)?,
            email_verified_at: row.opt_time(10)?,
            terms_version: row.opt_text(11)?,
            terms_accepted_at: row.opt_time(12)?,
            privacy_version: row.opt_text(13)?,
            privacy_accepted_at: row.opt_time(14)?,
            age_confirmed_at: row.opt_time(15)?,
            processing_suspended_at: row.opt_time(16)?,
            processing_suspended_reason: row.opt_text(17)?,
            name: person_names::name_from_row(row, 18)?,
        })
    }
}

/// The error for a user that a read did not find (`user not found`).
pub(crate) fn user_not_found() -> StoreError {
    StoreError::not_found("user")
}

/// What a user is looked up by.
#[derive(Debug, Clone, Copy)]
enum Lookup<'a> {
    Id(&'a str),
    Username(&'a str),
    Email(&'a str),
}

impl Lookup<'_> {
    /// Appends the condition that selects the user.
    fn push_condition(self, sql: &mut Sql) {
        match self {
            Self::Id(id) => sql.push_bind("id = ", Id(id)),
            // An erased account has no name, and is found by none.
            Self::Username(name) => sql
                .push_bind("username <> '' AND lower(username) = lower(", name)
                .push(")"),
            // An account with no address of its own (one made through a provider) is
            // found by none, not even by an empty one.
            Self::Email(email) => sql
                .push_bind("email <> '' AND lower(email) = lower(", email)
                .push(")"),
        };
    }
}

/// Inserts the row of a user as it is, shown by the name its parts make
/// (`PersonName::shown`) whatever its `display_name` says; a name or an address that is
/// taken is a conflict.
pub(crate) async fn insert_user_row(scope: &mut Scope<'_>, user: &User) -> Result<(), StoreError> {
    let mut sql = scope.sql(["INSERT INTO users (", USER_COLUMNS, ") VALUES ("]);
    sql.bind(Id(&user.id))
        .push_bind(", ", &user.username)
        .push_bind(", ", &user.email)
        .push_bind(", ", &user.password_hash)
        .push_bind(", ", OptTime(user.password_locked_at))
        .push_bind(", ", Time(user.created_at))
        .push_bind(", ", Time(user.updated_at))
        .push_bind(", ", OptTime(user.deleted_at))
        .push_bind(", ", user.is_admin)
        .push_bind(", ", user.name.shown())
        .push_bind(", ", OptTime(user.email_verified_at))
        .push_bind(", ", Param::OptText(user.terms_version.clone()))
        .push_bind(", ", OptTime(user.terms_accepted_at))
        .push_bind(", ", Param::OptText(user.privacy_version.clone()))
        .push_bind(", ", OptTime(user.privacy_accepted_at))
        .push_bind(", ", OptTime(user.age_confirmed_at))
        .push_bind(", ", OptTime(user.processing_suspended_at))
        .push_bind(
            ", ",
            Param::OptText(user.processing_suspended_reason.clone()),
        );
    person_names::push_name_values(&mut sql, &user.name);
    sql.push(")");
    match scope.execute(sql).await {
        Ok(_) => Ok(()),
        Err(StoreError::Database(error)) => Err(unique_violation(error)),
        Err(error) => Err(error),
    }
}

/// Reads the violation of one of the two unique indexes of the users, or of the key of
/// their identities, as a conflict.
pub(crate) fn unique_violation(error: sqlx::Error) -> StoreError {
    let Some(database_error) = error.as_database_error() else {
        return StoreError::Database(error);
    };
    if !database_error.is_unique_violation() {
        return StoreError::Database(error);
    }
    // PostgreSQL names the index; the message stands in where it does not.
    let message = database_error.message();
    let of_index = database_error.constraint().unwrap_or(message);
    if of_index.contains("user_identities") {
        StoreError::Conflict(Taken::Identity)
    } else if of_index.contains("email") {
        StoreError::Conflict(Taken::Email)
    } else if of_index.contains("username") {
        StoreError::Conflict(Taken::Username)
    } else {
        StoreError::Database(error)
    }
}

/// Holds a user's row against other changes of what is the user's until the
/// transaction ends.
///
/// # Errors
///
/// Returns [`StoreError::UserNotFound`] if there is no such user.
pub(crate) async fn lock_user(scope: &mut Scope<'_>, user_id: &str) -> Result<(), StoreError> {
    let mut sql = scope.sql("SELECT id FROM users WHERE deleted_at IS NULL AND id = ");
    sql.bind(Id(user_id));
    sql.push_lock(scope.row_lock(LockRank::Users, user_id, RowLock::NoKeyUpdate));
    match scope.fetch_optional(sql).await? {
        Some(_) => Ok(()),
        None => Err(StoreError::UserNotFound(user_id.to_owned())),
    }
}

/// Holds the user's row (`FOR NO KEY UPDATE` on PostgreSQL) regardless of `deleted_at`,
/// serializing cleanup on organization departure or guest removal with concurrent
/// per-user writes.
pub(crate) async fn hold_user_for_cleanup(
    scope: &mut Scope<'_>,
    user_id: &str,
) -> Result<(), StoreError> {
    let mut sql = scope.sql("SELECT id FROM users WHERE id = ");
    sql.bind(Id(user_id));
    scope
        .hold(LockRank::Users, user_id, sql, RowLock::NoKeyUpdate)
        .await?;
    Ok(())
}

/// Holds the row of the account against being put out of use until the transaction
/// ends, and says whether it is in use: an asking to delete it waits for this, or
/// this finds it asked.
pub(crate) async fn hold_in_use(scope: &mut Scope<'_>, user_id: &str) -> Result<bool, StoreError> {
    let mut sql = scope.sql("SELECT id FROM users WHERE deleted_at IS NULL AND id = ");
    sql.bind(Id(user_id));
    sql.push_lock(scope.row_lock(LockRank::Users, user_id, RowLock::Share));
    scope.exists(sql).await
}
