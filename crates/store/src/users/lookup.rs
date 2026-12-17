//! User and account lookups, counts, and case-insensitive search.

use fvoci_model::User;

use super::{Lookup, OLDEST_FIRST, USER_COLUMNS, WAITS, fetch_users, select_users, user_not_found};
use crate::Store;
use crate::db::{Id, Scope, Sql};
use crate::error::StoreError;
use crate::person_names;

/// The most users a search returns.
const SEARCH_LIMIT: usize = 10;

impl Store {
    /// Returns the number of users that are not deleted.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    pub async fn get_registered_user_count(&self) -> Result<i64, StoreError> {
        self.with_conn(async |scope| {
            let sql = scope.sql("SELECT COUNT(*) FROM users WHERE deleted_at IS NULL");
            Ok(scope.first(sql).await?.unwrap_or(0))
        })
        .await
    }

    /// Returns the user with the given identifier, unless deleted.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if there is no such user.
    pub async fn get_user_by_id(&self, user_id: &str) -> Result<User, StoreError> {
        self.with_conn(async |scope| get_user_by_id(scope, user_id).await)
            .await
    }

    /// The identifier of the account with the login name, in any letter case, whatever
    /// its state: in use, out of use, waiting to be deleted or being erased. `None` if
    /// there is none: an account that was erased has no name. For the server's
    /// operator, who erases an account by its name.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    pub async fn account_id_by_username(
        &self,
        username: &str,
    ) -> Result<Option<String>, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope.sql("SELECT id FROM users WHERE erased_at IS NULL AND ");
            Lookup::Username(username).push_condition(&mut sql);
            scope.first(sql).await
        })
        .await
    }

    /// Returns the users with the given identifiers, oldest first.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if none of the users exists and
    /// [`StoreError::NotAllFound`] unless exactly one user is found per identifier.
    #[cfg(any(test, feature = "test-util"))]
    pub async fn get_users_list(&self, user_ids: &[String]) -> Result<Vec<User>, StoreError> {
        self.with_conn(async |scope| {
            crate::users_by_id::users_by_ids(scope, user_ids, |_, _| ()).await
        })
        .await
    }

    /// Returns the user with the given email address, unless deleted.
    ///
    /// The address is compared without regard to case, as the unique index on it is
    /// (`lower`, every letter). It is the account's own
    /// address: an account made through a provider has none, and the address the
    /// provider gave for it finds nothing here.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if there is no such user.
    pub async fn get_user_by_email(&self, email: &str) -> Result<User, StoreError> {
        self.with_conn(async |scope| find_user(scope, Lookup::Email(email)).await)
            .await
    }

    /// Returns the user with the given name, unless deleted.
    ///
    /// The name is compared without regard to case, as the unique index on it is
    /// (`lower`, every letter).
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if there is no such user.
    pub async fn get_user_by_username(&self, username: &str) -> Result<User, StoreError> {
        self.with_conn(async |scope| find_user(scope, Lookup::Username(username)).await)
            .await
    }

    /// Returns the account with the given identifier that somebody can sign in to: one
    /// in use, or one that waits to be deleted (its `deleted_at` is set then),
    /// whose session opens the way back and nothing else.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if there is no such account.
    pub async fn account_by_id(&self, user_id: &str) -> Result<User, StoreError> {
        self.with_conn(async |scope| account_by_id(scope, user_id).await)
            .await
    }

    /// Returns the account with the given name, in any letter case, that somebody can
    /// sign in to, as [`Store::account_by_id`] has it.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if there is no such account.
    pub async fn account_by_username(&self, username: &str) -> Result<User, StoreError> {
        self.with_conn(async |scope| find_account(scope, Lookup::Username(username)).await)
            .await
    }

    /// Returns the account with the given email address as its own, in any letter case,
    /// that somebody can sign in to, as [`Store::account_by_id`] has it.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if there is no such account.
    pub async fn account_by_email(&self, email: &str) -> Result<User, StoreError> {
        self.with_conn(async |scope| find_account(scope, Lookup::Email(email)).await)
            .await
    }

    /// Returns every user that is not deleted, oldest first.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    #[cfg(any(test, feature = "test-util"))]
    pub async fn get_users_by_workspace(&self) -> Result<Vec<User>, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = select_users(scope);
            sql.push(OLDEST_FIRST);
            fetch_users(scope, sql).await
        })
        .await
    }
}

/// The ten oldest users among those `narrow` keeps, oldest first, whose login name or
/// name (`PersonName::contains`) contains `search_query`, ignoring case; the ten oldest
/// of them for an empty query.
///
/// Compared here rather than in SQL, so that every letter folds as Rust folds it
/// whatever the database's collation, and `%` and `_` are treated as literal characters.
///
/// # Errors
///
/// Returns [`StoreError::Database`] if a query fails.
pub(crate) async fn search_users(
    scope: &mut Scope<'_>,
    search_query: &str,
    narrow: impl Fn(&mut Sql, &Scope<'_>),
) -> Result<Vec<User>, StoreError> {
    let limit = i64::try_from(SEARCH_LIMIT).unwrap_or(i64::MAX);
    if search_query.is_empty() {
        let mut sql = select_users(scope);
        narrow(&mut sql, scope);
        sql.push(OLDEST_FIRST).push_bind(" LIMIT ", limit);
        return fetch_users(scope, sql).await;
    }
    // The names only, matched here; then the users that matched, read whole.
    let wanted = search_query.to_lowercase();
    let mut sql = scope.sql(concat!(
        "SELECT id, username, ",
        person_names::name_columns!(),
        " FROM users WHERE deleted_at IS NULL"
    ));
    narrow(&mut sql, scope);
    sql.push(OLDEST_FIRST);
    let mut matched = Vec::with_capacity(SEARCH_LIMIT);
    for row in scope.fetch_all(sql).await? {
        let found = row.text(1)?.to_lowercase().contains(&wanted)
            || person_names::name_from_row(&row, 2)?.contains(&wanted);
        if found {
            matched.push(row.id(0)?);
            if matched.len() == SEARCH_LIMIT {
                break;
            }
        }
    }
    if matched.is_empty() {
        return Ok(Vec::new());
    }
    let mut sql = select_users(scope);
    sql.push(" AND id IN (")
        .bind_list(matched.iter().map(|id| Id(id)))
        .push(")")
        .push(OLDEST_FIRST);
    fetch_users(scope, sql).await
}

/// Returns the user that is not deleted and that `lookup` selects.
async fn find_user(scope: &mut Scope<'_>, lookup: Lookup<'_>) -> Result<User, StoreError> {
    let mut sql = select_users(scope);
    sql.push(" AND ");
    lookup.push_condition(&mut sql);
    fetch_users(scope, sql)
        .await?
        .into_iter()
        .next()
        .ok_or_else(user_not_found)
}

/// The account with the identifier that somebody can sign in to, as
/// [`Store::account_by_id`] has it.
pub(crate) async fn account_by_id(
    scope: &mut Scope<'_>,
    user_id: &str,
) -> Result<User, StoreError> {
    find_account(scope, Lookup::Id(user_id)).await
}

/// Returns the account `lookup` selects that somebody can sign in to: in use, or
/// waiting to be deleted ([`WAITS`]).
async fn find_account(scope: &mut Scope<'_>, lookup: Lookup<'_>) -> Result<User, StoreError> {
    let mut sql = scope.sql([
        "SELECT ",
        USER_COLUMNS,
        " FROM users WHERE (deleted_at IS NULL OR (",
        WAITS,
        ")) AND ",
    ]);
    lookup.push_condition(&mut sql);
    fetch_users(scope, sql)
        .await?
        .into_iter()
        .next()
        .ok_or_else(user_not_found)
}

/// Whether an account in use, one that waits to be deleted, or one that is being
/// erased (its row has the address until the erasing ends) has the verified address
/// `email` as its own, in any letter case. Unverified addresses entered while mail is
/// disabled (`email_verified_at IS NULL`) do not reserve the address against verified OIDC
/// sign-in (`H-3`).
pub(crate) async fn has_address(scope: &mut Scope<'_>, email: &str) -> Result<bool, StoreError> {
    let mut sql = scope.sql([
        "SELECT 1 FROM users \
         WHERE email_verified_at IS NOT NULL \
         AND (deleted_at IS NULL OR (",
        WAITS,
        ") OR (erase_started_at IS NOT NULL AND erased_at IS NULL)) AND ",
    ]);
    Lookup::Email(email).push_condition(&mut sql);
    scope.exists(sql).await
}

/// Whether there is a user row with the identifier, deactivated or not: whether a row
/// that refers to the user can be stored.
pub(crate) async fn user_row_exists(
    scope: &mut Scope<'_>,
    user_id: &str,
) -> Result<bool, StoreError> {
    let mut sql = scope.sql("SELECT 1 FROM users WHERE id = ");
    sql.bind(Id(user_id));
    scope.exists(sql).await
}

pub(crate) async fn get_user_by_id(
    scope: &mut Scope<'_>,
    user_id: &str,
) -> Result<User, StoreError> {
    find_user(scope, Lookup::Id(user_id)).await
}
