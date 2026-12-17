//! Login, logout, registration and password changes.

mod password;
mod registration;

pub(super) use password::PasswordHolder;
pub(crate) use password::{WrongPassword, password_limit_subject};
pub(crate) use registration::account_error;

use std::net::IpAddr;
use std::time::Instant;

use fvoci_model::{MAXIMUM_PASSWORD_BYTES, Session, User, new_id};
use fvoci_store::SignupLookup;

use super::App;
use crate::auth::limiter::{LimitSubject, RetryAfter};
use crate::auth::now_millis;
use crate::auth::password::{Verdict, verify_against_no_account};
use crate::auth::secret::{new_secret, token_digest};
use crate::error::{AppError, ErrorKind, OrMissing, Reason};
use crate::metrics::{LoginOutcome, Metrics};

impl App {
    /// Checks a user's password and returns the token of a new session. The token is
    /// handed out here and nowhere else: the store keeps its digest only.
    ///
    /// The user is looked up by email address, without the white space around it and in
    /// any letter case: an account is signed in to by its address alone. `user_agent`
    /// is what the client said it is, kept with the session. `address` is where the
    /// attempt comes from, for the limits on login attempts.
    ///
    /// A password that is right but stored with outdated hashing parameters is hashed
    /// anew and stored again.
    ///
    /// # Errors
    ///
    /// Returns a 429 with the time to wait if the attempt is one too many: for its
    /// address, for its address at this account, or for the account. Returns one and the
    /// same 401 if no account has the address (none given, or a user name in its place,
    /// included) or the password is wrong, after the same work.
    pub async fn login(
        &self,
        email: &str,
        password: &str,
        user_agent: &str,
        address: Option<IpAddr>,
    ) -> Result<String, AppError> {
        let mut ending = LoginEnding {
            metrics: self.metrics(),
            outcome: LoginOutcome::Abandoned,
        };
        let result = self
            .check_login(email.trim(), password, user_agent, address)
            .await;
        ending.outcome = login_outcome(&result);
        result
    }

    /// The work of [`App::login`], unmeasured.
    async fn check_login(
        &self,
        email: &str,
        password: &str,
        user_agent: &str,
        address: Option<IpAddr>,
    ) -> Result<String, AppError> {
        // The attempt is counted at the address it gives, and before it is looked up:
        // who has to wait must not depend on whether there is an account. One that
        // gives none is counted where it comes from only.
        let given: &[LimitSubject<'_>] = if email.is_empty() {
            &[]
        } else {
            &[LimitSubject::Email(email)]
        };
        let attempt = self
            .login_limiter()
            .admit_login(given, address, Instant::now())
            .map_err(|RetryAfter(wait)| AppError::rate_limited(wait))?;

        let user = self.find_account(email).await?;
        // Asked whatever was found: the work of a login must not tell whether there is
        // an account or a registration at the address.
        let signup = self.find_signup(SignupLookup::Email(email)).await?;

        // Nothing this long was ever set as a password; it is not worth a hash.
        if password.len() > MAXIMUM_PASSWORD_BYTES {
            attempt.failed(Instant::now());
            return Err(incorrect_login());
        }
        // One answer for an unknown user, for a wrong password and for an account that
        // has no password (one made through a provider), after the same work.
        let Some(user) = user.filter(|user| !user.password_hash.is_empty()) else {
            if let Some(signup) = signup {
                return Err(self.refuse_unconfirmed(&signup, password, attempt).await);
            }
            let password = password.to_owned();
            self.password_work(move || verify_against_no_account(&password))
                .await?;
            attempt.failed(Instant::now());
            return Err(incorrect_login());
        };
        let verdict = self.verify(&user.password_hash, password).await?;
        // A locked password is refused as a wrong one is, after the same work.
        if verdict == Verdict::Mismatch || user.password_is_locked() {
            tracing::debug!(user_id = %user.id, "invalid password for user");
            attempt.failed(Instant::now());
            return Err(incorrect_login());
        }

        let token = new_secret();
        let now = now_millis();
        let session = Session {
            id: new_id(),
            user_id: user.id.clone(),
            created_at: now,
            // The absolute limit: the session ends then, however much it is used.
            expires_at: now.saturating_add(self.config().session_max_millis()),
            user_agent: user_agent.to_owned(),
            ..Session::default()
        };
        // Checking a password takes a while. The session is stored only if the hash the
        // password was checked against is still the user's: if the password was set anew
        // in that time, a session opened with the old one must not appear after the
        // reset that ended the others.
        let stored = self
            .create_session(&session, &token, &user.password_hash)
            .await?
            || self
                .create_session_anew(&user.id, password, &session, &token)
                .await?;
        if !stored {
            return Err(incorrect_login());
        }

        attempt.succeeded(LimitSubject::Email(email));
        if verdict == Verdict::MatchWithOutdatedHash {
            self.store_current_hash(&user, password).await;
        }
        Ok(token)
    }

    /// The refusal of a login that names a registration whose address is not confirmed
    /// yet: told so to who knows its password, and to nobody else, after the work of
    /// any login.
    async fn refuse_unconfirmed(
        &self,
        signup: &fvoci_store::Signup,
        password: &str,
        attempt: crate::auth::limiter::Attempt,
    ) -> AppError {
        match self.verify(&signup.password_hash, password).await {
            Ok(Verdict::Mismatch) => {
                attempt.failed(Instant::now());
                incorrect_login()
            }
            Ok(_) => email_unverified(),
            Err(error) => error,
        }
    }

    /// Stores `session` under `token` for a login whose password was checked against a
    /// hash the account has no more. That is also what a login does that renews an
    /// outdated hash, at the same moment, for the same password: checked against the
    /// hash there is now, the password may still be right, and the session is stored
    /// under that one. Says whether it was; never for a password locked meanwhile.
    async fn create_session_anew(
        &self,
        user_id: &str,
        password: &str,
        session: &Session,
        token: &str,
    ) -> Result<bool, AppError> {
        let current = self.store().account_by_id(user_id).await.map_err(|error| {
            // Deactivated meanwhile: the login is refused as any other.
            if error.is_not_found() {
                incorrect_login()
            } else {
                AppError::from(error).context("reading the user after login")
            }
        })?;
        if self.verify(&current.password_hash, password).await? == Verdict::Mismatch
            || current.password_is_locked()
        {
            return Ok(false);
        }
        self.create_session(session, token, &current.password_hash)
            .await
    }

    /// Stores a session under its token if the user's password hash is still
    /// `seen_hash`; says whether it was stored.
    async fn create_session(
        &self,
        session: &Session,
        token: &str,
        seen_hash: &str,
    ) -> Result<bool, AppError> {
        self.store()
            .create_session(session, &token_digest(token), seen_hash)
            .await
            .map_err(|error| AppError::from(error).context("unable to create session"))
    }

    /// The account at the email address a login gives, in any letter case. The address
    /// is looked up whatever it is, an empty one or a user name in its place too, which
    /// no account has: the work of a login, which the metrics of the database count,
    /// must not tell what was sent.
    async fn find_account(&self, email: &str) -> Result<Option<User>, AppError> {
        self.find_user_for_login(Lookup::Email(email)).await
    }

    /// The registration whose address is not confirmed yet that `lookup` names (by its
    /// handle or its address, in any letter case), if it has not ended. A login asks it
    /// whatever its address is, as [`App::find_account`] asks of the accounts: no
    /// registration has an empty one.
    pub(super) async fn find_signup(
        &self,
        lookup: SignupLookup<'_>,
    ) -> Result<Option<fvoci_store::Signup>, AppError> {
        self.store()
            .live_signup(lookup, now_millis())
            .await
            .map_err(|error| AppError::from(error).context("looking up a registration"))
    }

    /// Looks a user up for a login; a user who is not there is `None`. An account that
    /// waits to be deleted is there: its person signs in to take the asking back, and
    /// its name and address are taken as any account's.
    async fn find_user_for_login(&self, lookup: Lookup<'_>) -> Result<Option<User>, AppError> {
        let found = match lookup {
            Lookup::Username(name) => self.store().account_by_username(name).await,
            Lookup::Email(email) => self.store().account_by_email(email).await,
        };
        found
            .found()
            .map_err(|error| error.context("looking up a user for login"))
    }

    /// Hashes the password a user just signed in with under the current parameters and
    /// stores that in place of the outdated hash. A failure is logged and the login
    /// stands: the old hash still verifies, and the next login tries again.
    async fn store_current_hash(&self, user: &User, password: &str) {
        let replaced = match self.hash(password).await {
            Ok(new_hash) => self
                .store()
                .replace_password_hash(&user.id, &user.password_hash, &new_hash)
                .await
                .map_err(AppError::from),
            Err(error) => Err(error),
        };
        match replaced {
            Ok(true) => {
                tracing::info!(user_id = %user.id, "stored a password hash with the current parameters");
            }
            // The password was changed in the meantime; the new one has a current hash.
            Ok(false) => {}
            Err(error) => {
                tracing::warn!(user_id = %user.id, %error, "could not renew the password hash");
            }
        }
    }

    /// Ends a session.
    ///
    /// # Errors
    ///
    /// Returns the store's error if the session cannot be deleted.
    pub async fn logout(&self, session_id: &str, user_id: &str) -> Result<(), AppError> {
        let ended = self
            .store()
            .delete_session(session_id, user_id)
            .await
            .map_err(|error| AppError::from(error).context("unable to delete the session"))?;
        self.ws().close(ended.into_scope());
        Ok(())
    }
}

/// What a login looks a user up by.
#[derive(Debug, Clone, Copy)]
enum Lookup<'a> {
    Username(&'a str),
    Email(&'a str),
}

/// How a login that answered `result` ended, for the metrics: by the kind of its error,
/// which is the same for an unknown account and a wrong password.
fn login_outcome<T>(result: &Result<T, AppError>) -> LoginOutcome {
    match result {
        Ok(_) => LoginOutcome::Succeeded,
        Err(error) if error.reason() == Some(Reason::EmailUnverified) => {
            LoginOutcome::EmailUnverified
        }
        Err(error) => match error.kind() {
            ErrorKind::Unauthorized => LoginOutcome::InvalidCredentials,
            ErrorKind::RateLimited => LoginOutcome::Limited,
            _ => LoginOutcome::Failed,
        },
    }
}

/// Counts a login into the metrics when it is dropped: as it ended, or as given up if
/// its task was stopped first (the server shut down).
struct LoginEnding<'m> {
    metrics: &'m Metrics,
    outcome: LoginOutcome,
}

impl Drop for LoginEnding<'_> {
    fn drop(&mut self) {
        self.metrics.login_ended(self.outcome);
    }
}

/// The refusal of a login, whatever was wrong.
pub(super) fn incorrect_login() -> AppError {
    AppError::unauthorized("incorrect login").with_reason(Reason::InvalidCredentials)
}

/// The refusal of a login whose password is right, of a registration whose address is
/// not confirmed yet.
fn email_unverified() -> AppError {
    AppError::forbidden("the email address is not confirmed yet")
        .with_reason(Reason::EmailUnverified)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_login_ends_in_one_of_five_outcomes_by_the_kind_of_its_error() {
        let ended = |result: Result<(), AppError>| login_outcome(&result);
        assert_eq!(ended(Ok(())), LoginOutcome::Succeeded);
        assert_eq!(
            ended(Err(incorrect_login())),
            LoginOutcome::InvalidCredentials
        );
        assert_eq!(
            ended(Err(email_unverified())),
            LoginOutcome::EmailUnverified
        );
        assert_eq!(
            ended(Err(AppError::rate_limited(std::time::Duration::from_secs(
                1
            )))),
            LoginOutcome::Limited
        );
        assert_eq!(
            ended(Err(AppError::internal("the database is gone"))),
            LoginOutcome::Failed
        );
    }
}
