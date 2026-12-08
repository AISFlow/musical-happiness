//! The passkeys of the accounts (`user_passkeys`), and the sessions they open and step
//! up.
//!
//! A passkey is a person's alone, whichever organization they are in: the table is
//! global, as `users` is. Its row holds what the server checks an assertion with (the
//! credential's identifier, its COSE public key and its signature counter) and what its
//! person sees (a name, when it was made and last used). The ceremonies are checked by
//! the server (`auth::webauthn`); what is written here is what came of them.
//!
//! Every write that decides on what else the account has (how many passkeys, whether
//! one is the last way in) holds the account's row first (`LockRank::Users`, `FOR
//! UPDATE`): two removals at once cannot each find the other's passkey still there.

mod challenges;
mod standing;

use fvoci_model::passkey::{PASSKEYS_PER_ACCOUNT_MAX, Passkey, StepUpMethod};
use fvoci_model::{EndedSessionScope, MailKind};

pub(crate) use challenges::delete_ended_challenges;
pub use challenges::{ChallengeHolder, ChallengePurpose, NewChallenge, TakenChallenge};
pub use standing::PasskeyStanding;
pub(crate) use standing::{latest_created_at, remove_made_after};

use crate::Store;
use crate::db::{Id, Param, Row, RowLock, Scope, Time, to_json_text};
use crate::directory;
use crate::error::StoreError;
use crate::mail_outbox::{self, MailDraft};
use crate::sessions::{self, SessionsEnded};

/// The columns of a passkey read for [`Passkey`].
const PASSKEY_COLUMNS: &str =
    "id, label, created_at, last_used_at, backup_eligible, backup_state, transports";

/// A passkey as the server checks an assertion against it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredPasskey {
    /// The passkey's identifier.
    pub id: String,
    /// Its person's account.
    pub user_id: String,
    /// Its COSE public key.
    pub public_key: Vec<u8>,
    /// Its signature counter, as the last assertion left it.
    pub sign_count: u32,
    /// Whether it may be copied to other devices.
    pub backup_eligible: bool,
}

/// A passkey a registration made, to be stored.
#[derive(Debug, Clone, Copy)]
pub struct PasskeyToAdd<'a> {
    /// The account it is of.
    pub user_id: &'a str,
    /// The authorizing session, re-verified inside the account lock.
    pub session_id: &'a str,
    /// Maximum age (in ms) of a provider sign-in accepted for passwordless bootstrap.
    pub fresh_sign_in_millis: i64,
    /// The credential's identifier.
    pub credential_id: &'a [u8],
    /// Its COSE public key.
    pub public_key: &'a [u8],
    /// Its algorithm, as COSE numbers it.
    pub algorithm: i32,
    /// Its signature counter.
    pub sign_count: u32,
    /// Whether it may be copied to other devices.
    pub backup_eligible: bool,
    /// Whether it was.
    pub backed_up: bool,
    /// How the browser reaches its authenticator.
    pub transports: &'a [String],
    /// Its name.
    pub label: &'a str,
    /// When it was made.
    pub now: i64,
}

/// What came of adding a passkey.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PasskeyAdded {
    /// It was stored.
    Added(Passkey),
    /// The account has as many as one may.
    Limit,
    /// The credential is stored already, this account's or another's.
    Taken,
    /// The account is not in use.
    AccountGone,
    /// The authorizing session ended or expired before the passkey was stored.
    SessionEnded,
    /// The session no longer holds a recent step-up.
    StepUpRequired,
    /// The account already has a passkey (or its authorizing passkey is gone) and
    /// requires a recent passkey step-up.
    PasskeyStepUpRequired,
    /// A passwordless account without passkeys needs a fresh provider sign-in.
    SignInAgain,
}

/// What came of removing a passkey.
#[derive(Debug, PartialEq, Eq)]
pub enum PasskeyRemoved {
    /// It was removed, and the sessions made with it ended.
    Removed(SessionsEnded),
    /// The account has no such passkey.
    NotFound,
    /// It is the account's last way in: no password, no provider, no other passkey.
    LastWayIn,
}

/// An assertion a passkey answered, as it is recorded: its counter moves from
/// `seen_count` to `sign_count`, unless another assertion moved it first.
#[derive(Debug, Clone, Copy)]
pub struct PasskeyUse<'a> {
    /// The passkey.
    pub passkey_id: &'a str,
    /// Its counter as it was read before the assertion was checked.
    pub seen_count: u32,
    /// Its counter as the assertion wrote it.
    pub sign_count: u32,
    /// Whether it is copied to other devices now.
    pub backed_up: bool,
    /// When it was used.
    pub now: i64,
}

impl Store {
    /// The passkeys of an account, oldest first.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails, and [`StoreError::Corrupt`]
    /// for transports that are no list of names.
    pub async fn passkeys_of_user(&self, user_id: &str) -> Result<Vec<Passkey>, StoreError> {
        self.with_conn(async |scope| passkeys_of(scope, user_id).await)
            .await
    }

    /// The credentials of an account's passkeys and their transports, oldest first: what
    /// a ceremony names.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails, and [`StoreError::Corrupt`]
    /// for transports that are no list of names.
    pub async fn passkey_credentials_of_user(
        &self,
        user_id: &str,
    ) -> Result<Vec<(Vec<u8>, Vec<String>)>, StoreError> {
        self.with_conn(async |scope| {
            let mut sql =
                scope.sql("SELECT credential_id, transports FROM user_passkeys WHERE user_id = ");
            sql.bind(Id(user_id)).push(" ORDER BY created_at, id");
            scope
                .fetch_all(sql)
                .await?
                .iter()
                .map(|row| Ok((row.bytes(0)?, transports(row, 1)?)))
                .collect()
        })
        .await
    }

    /// The passkey of the credential `credential_id`, whoever's it is.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    pub async fn passkey_by_credential(
        &self,
        credential_id: &[u8],
    ) -> Result<Option<StoredPasskey>, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope.sql(
                "SELECT id, user_id, public_key, sign_count, backup_eligible \
                 FROM user_passkeys WHERE credential_id = ",
            );
            sql.bind(Param::Bytes(credential_id.to_vec()));
            let Some(row) = scope.fetch_optional(sql).await? else {
                return Ok(None);
            };
            Ok(Some(StoredPasskey {
                id: row.id(0)?,
                user_id: row.id(1)?,
                public_key: row.bytes(2)?,
                sign_count: u32::try_from(row.int(3)?).map_err(|error| StoreError::Corrupt {
                    column: "sign_count",
                    reason: error.to_string(),
                })?,
                backup_eligible: row.bool(4)?,
            }))
        })
        .await
    }

    /// Stores a passkey a registration made, if the account is in use and has fewer
    /// than [`PASSKEYS_PER_ACCOUNT_MAX`], queueing `notice` in the same transaction when
    /// the account has an email address.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a statement fails.
    pub async fn add_passkey(
        &self,
        new: PasskeyToAdd<'_>,
        notice: Option<MailDraft<'_>>,
    ) -> Result<PasskeyAdded, StoreError> {
        self.transaction(async |scope| {
            let Some(account) = standing::hold_account(scope, new.user_id, RowLock::Update).await?
            else {
                return Ok(PasskeyAdded::AccountGone);
            };
            let existing = passkeys_of(scope, new.user_id).await?;
            let created = crate::email_revert::after_latest(scope, new.user_id, new.now).await?;
            let made_by = match standing::authorize_registration(
                scope,
                &new,
                &account,
                existing.len(),
                created,
            )
            .await?
            {
                Ok(made_by) => made_by,
                Err(refused) => return Ok(refused),
            };
            if existing.len() >= PASSKEYS_PER_ACCOUNT_MAX {
                return Ok(PasskeyAdded::Limit);
            }
            let id = fvoci_model::new_id();
            let transports = to_json_text(&new.transports)?;
            let mut sql = scope.sql(
                "INSERT INTO user_passkeys (id, user_id, credential_id, public_key, algorithm, \
                 sign_count, transports, label, backup_eligible, backup_state, made_by_step_up, \
                 created_at) VALUES (",
            );
            sql.bind(Id(&id))
                .push_bind(", ", Id(new.user_id))
                .push_bind(", ", Param::Bytes(new.credential_id.to_vec()))
                .push_bind(", ", Param::Bytes(new.public_key.to_vec()))
                .push_bind(", ", Param::Int(i64::from(new.algorithm)))
                .push_bind(", ", Param::Int(i64::from(new.sign_count)))
                .push_bind(", ", Param::Jsonb(transports))
                .push_bind(", ", new.label)
                .push_bind(", ", Param::Bool(new.backup_eligible))
                .push_bind(", ", Param::Bool(new.backed_up))
                .push_bind(", ", made_by.as_str())
                .push_bind(", ", Time(created))
                .push(") ON CONFLICT (credential_id) DO NOTHING");
            if scope.execute(sql).await? == 0 {
                return Ok(PasskeyAdded::Taken);
            }
            if let Some(notice) = notice.filter(|_| !account.email.is_empty()) {
                let mail = notice.to(MailKind::PasskeyAdded, &account.email, new.user_id, created);
                mail_outbox::insert_mail(scope, &mail).await?;
            }
            Ok(PasskeyAdded::Added(Passkey {
                id,
                label: new.label.to_owned(),
                created_at: created,
                last_used_at: None,
                backup_eligible: new.backup_eligible,
                backed_up: new.backed_up,
                transports: new.transports.to_vec(),
            }))
        })
        .await
    }

    /// Gives an account's passkey another name; says whether it has one of that
    /// identifier.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the statement fails.
    pub async fn rename_passkey(
        &self,
        user_id: &str,
        passkey_id: &str,
        label: &str,
    ) -> Result<bool, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope.sql("UPDATE user_passkeys SET label = ");
            sql.bind(label)
                .push_bind(" WHERE id = ", Id(passkey_id))
                .push_bind(" AND user_id = ", Id(user_id));
            Ok(scope.execute(sql).await? > 0)
        })
        .await
    }

    /// Removes an account's passkey and ends the sessions made with it, unless it is the
    /// account's last way in.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a statement fails.
    pub async fn remove_passkey(
        &self,
        user_id: &str,
        passkey_id: &str,
    ) -> Result<PasskeyRemoved, StoreError> {
        self.transaction(async |scope| {
            let held_oidc = directory::hold_active_oidc_providers(scope, user_id).await?;
            if !hold_account(scope, user_id, RowLock::Update).await? {
                return Ok(PasskeyRemoved::NotFound);
            }
            let passkeys = passkeys_of(scope, user_id).await?;
            if !passkeys.iter().any(|passkey| passkey.id == passkey_id) {
                return Ok(PasskeyRemoved::NotFound);
            }
            if passkeys.len() == 1 && !has_other_way_in(scope, user_id, &held_oidc).await? {
                return Ok(PasskeyRemoved::LastWayIn);
            }
            let mut sql = scope.sql("DELETE FROM sessions WHERE login_passkey_id = ");
            sql.bind(Id(passkey_id))
                .push_bind(" AND user_id = ", Id(user_id))
                .push(" RETURNING id")
                .of_account(user_id);
            let ended: Vec<String> = scope.all(sql).await?;
            standing::clear_step_up_of_passkey(scope, user_id, passkey_id).await?;
            let mut sql = scope.sql("DELETE FROM user_passkeys WHERE id = ");
            sql.bind(Id(passkey_id))
                .push_bind(" AND user_id = ", Id(user_id));
            scope.execute(sql).await?;
            Ok(PasskeyRemoved::Removed(if ended.is_empty() {
                SessionsEnded::none()
            } else {
                SessionsEnded::new(EndedSessionScope::Sessions(ended))
            }))
        })
        .await
    }

    /// Stores `session` under `token_digest` as one a passkey signed in, and stepped up
    /// at `used.now`, recording the passkey's use: if its account is one that can be
    /// signed in to and the counter is still the one the assertion was checked against.
    /// Says whether it was stored.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a statement fails.
    pub async fn sign_in_with_passkey(
        &self,
        session: &fvoci_model::Session,
        token_digest: &str,
        used: PasskeyUse<'_>,
    ) -> Result<bool, StoreError> {
        self.transaction(async |scope| {
            if !hold_account(scope, &session.user_id, RowLock::Share).await?
                || !record_use(scope, &session.user_id, used).await?
            {
                return Ok(false);
            }
            sessions::insert_session(scope, session, token_digest).await?;
            mark_stepped_up(scope, &session.id, &session.user_id, used, None).await?;
            let mut sql = scope.sql("UPDATE sessions SET login_passkey_id = ");
            sql.bind(Id(used.passkey_id))
                .push_bind(" WHERE id = ", Id(&session.id))
                .of_account(&session.user_id);
            scope.execute(sql).await?;
            Ok(true)
        })
        .await
    }

    /// Records that the session `session_id` of `user_id` stepped up with its account's
    /// passkey at `used.now`, and the passkey's use; the session goes on under the token
    /// of `token_digest`, as one that showed its password does. Says whether it was
    /// recorded: not
    /// for a session or a passkey that is gone, another account's passkey, or a counter
    /// another assertion moved first.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a statement fails.
    pub async fn step_up_with_passkey(
        &self,
        session_id: &str,
        user_id: &str,
        used: PasskeyUse<'_>,
        token_digest: &str,
    ) -> Result<bool, StoreError> {
        self.transaction(async |scope| {
            if !hold_account(scope, user_id, RowLock::Share).await?
                || !record_use(scope, user_id, used).await?
            {
                return Ok(false);
            }
            mark_stepped_up(scope, session_id, user_id, used, Some(token_digest)).await
        })
        .await
    }
}

/// Holds the row of an account that can be signed in to with `lock`; says whether one
/// exists.
async fn hold_account(
    scope: &mut Scope<'_>,
    user_id: &str,
    lock: RowLock,
) -> Result<bool, StoreError> {
    Ok(standing::hold_account(scope, user_id, lock)
        .await?
        .is_some())
}

/// Whether the account signs in by another way than its passkeys: a password that is
/// not locked, or an OIDC identity backed by one of `held_oidc` that still admits it.
async fn has_other_way_in(
    scope: &mut Scope<'_>,
    user_id: &str,
    held_oidc: &directory::HeldOidcProviders,
) -> Result<bool, StoreError> {
    let mut sql = scope.sql(
        "SELECT 1 FROM users WHERE password_hash <> '' AND password_locked_at IS NULL \
         AND id = ",
    );
    sql.bind(Id(user_id));
    if scope.exists(sql).await? {
        return Ok(true);
    }
    directory::has_active_oidc_identity(scope, user_id, held_oidc).await
}

/// Moves the passkey's counter on, if it is the account's and its counter is still the
/// one seen; says whether it did.
async fn record_use(
    scope: &mut Scope<'_>,
    user_id: &str,
    used: PasskeyUse<'_>,
) -> Result<bool, StoreError> {
    let mut sql = scope.sql("UPDATE user_passkeys SET sign_count = ");
    sql.bind(Param::Int(i64::from(used.sign_count)))
        .push_bind(", backup_state = ", Param::Bool(used.backed_up))
        .push_bind(", last_used_at = ", Time(used.now))
        .push_bind(" WHERE id = ", Id(used.passkey_id))
        .push_bind(" AND user_id = ", Id(user_id))
        .push_bind(" AND sign_count = ", Param::Int(i64::from(used.seen_count)));
    Ok(scope.execute(sql).await? > 0)
}

/// Records that the session stepped up with a passkey at `used.now`.
async fn mark_stepped_up(
    scope: &mut Scope<'_>,
    session_id: &str,
    user_id: &str,
    used: PasskeyUse<'_>,
    rotated_to: Option<&str>,
) -> Result<bool, StoreError> {
    let mut sql = scope.sql("UPDATE sessions SET stepped_up_at = ");
    sql.bind(Time(used.now))
        .push_bind(", step_up_method = ", StepUpMethod::Passkey.as_str())
        .push_bind(", step_up_passkey_id = ", Id(used.passkey_id));
    if let Some(token_digest) = rotated_to {
        sql.push_bind(", token_hash = ", token_digest);
    }
    sql.push_bind(" WHERE id = ", Id(session_id))
        .push_bind(" AND user_id = ", Id(user_id))
        .of_account(user_id);
    Ok(scope.execute(sql).await? > 0)
}

/// The passkeys of an account, oldest first.
async fn passkeys_of(scope: &mut Scope<'_>, user_id: &str) -> Result<Vec<Passkey>, StoreError> {
    let mut sql = scope.sql([
        "SELECT ",
        PASSKEY_COLUMNS,
        " FROM user_passkeys WHERE user_id = ",
    ]);
    sql.bind(Id(user_id)).push(" ORDER BY created_at, id");
    scope.fetch_all(sql).await?.iter().map(passkey).collect()
}

fn transports(row: &Row, index: usize) -> Result<Vec<String>, StoreError> {
    serde_json::from_value(row.json(index, "transports")?).map_err(|error| StoreError::Corrupt {
        column: "transports",
        reason: error.to_string(),
    })
}

fn passkey(row: &Row) -> Result<Passkey, StoreError> {
    let transports = transports(row, 6)?;
    Ok(Passkey {
        id: row.id(0)?,
        label: row.text(1)?,
        created_at: row.time(2)?,
        last_used_at: row.opt_time(3)?,
        backup_eligible: row.bool(4)?,
        backed_up: row.bool(5)?,
        transports,
    })
}
