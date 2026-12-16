//! Password changes, session password confirmation, and bounded password hashing work.

use std::net::IpAddr;
use std::time::Instant;

use fvoci_model::{MAXIMUM_PASSWORD_BYTES, Session, User, check_new_password_for};
use fvoci_store::ConfirmedPassword;

use crate::app::App;
use crate::app::oidc_pending::require_fresh_sign_in;
use crate::auth::hash_queue::QueueError;
use crate::auth::limiter::{LimitSubject, RetryAfter};
use crate::auth::now_millis;
use crate::auth::password::{Verdict, hash_password, verify_password};
use crate::auth::secret::{new_secret, token_digest};
use crate::error::{AppError, Reason};

/// How a password that does not confirm the account is refused: in which words, and
/// naming which member of the request.
#[derive(Debug, Clone, Copy)]
pub(crate) struct WrongPassword {
    pub(crate) words: &'static str,
    pub(crate) field: &'static str,
}

/// Whose password is asked for: an account's, or a registration's that waits.
#[derive(Clone, Copy)]
pub(in crate::app) struct PasswordHolder<'a> {
    /// What its failed attempts are counted at, as the logins to it are: its email
    /// address, or the account's identifier where it has none
    /// ([`password_limit_subject`]).
    pub(in crate::app) limit_subject: LimitSubject<'a>,
    /// An Argon2id PHC string.
    pub(in crate::app) password_hash: &'a str,
    /// Whether the password is taken nowhere ([`User::password_locked_at`]).
    pub(in crate::app) locked: bool,
}

/// What the attempts at the password of `user` are counted at: the email address a login
/// gives, or the identifier of an account that has no address of its own (one made
/// through a provider, or whose address was taken back), which signs in by no password
/// until it has one. Not its handle: the account changes that at will, which would
/// start the count anew, and anybody can send a handle to the login as an address,
/// which would lock the account's own sessions out.
pub(crate) fn password_limit_subject(user: &User) -> LimitSubject<'_> {
    if user.email.is_empty() {
        LimitSubject::UserId(&user.id)
    } else {
        LimitSubject::Email(&user.email)
    }
}

impl App {
    /// Sets the password of the user with the given name, ends that user's sessions and
    /// closes their websocket connections, so that nobody stays signed in with the old
    /// password. For a password the server's operator sets, recorded as theirs in each
    /// organization of the user ([`fvoci_store::Store::reset_user_password`]), after
    /// validating `password` with [`check_new_password_for`].
    ///
    /// # Errors
    ///
    /// Returns a bad-request error if `password` violates the password creation rules, or
    /// a not-found error if no user has that name; neither the password nor any session
    /// changes then.
    pub async fn reset_user_password(
        &self,
        username: &str,
        password: &str,
    ) -> Result<(), AppError> {
        self.reset_user_password_with_audit(username, password, None)
            .await
    }

    /// Changes a user's password after checking the old one, and ends the user's other
    /// sessions: whoever else knew the old password is signed out. The session the
    /// change came through stays, under a new token, which is returned: what the session
    /// can do has changed, and the token it had is no longer accepted.
    ///
    /// # Errors
    ///
    /// Returns a 429 with the time to wait if the old password was got wrong too often,
    /// as for a login to the account at its address: a session is not the password, and
    /// whoever holds one must not get to guess at it without end. Returns a bad-request
    /// error if `new_password` violates [`check_new_password_for`] (`newPassword`) or if
    /// the old password is wrong, a not-found error if there is no such user, a conflict
    /// if the password was set anew while this change was under way, or the store's error.
    pub async fn change_password(
        &self,
        session: &Session,
        old_password: &str,
        new_password: &str,
        address: Option<IpAddr>,
    ) -> Result<String, AppError> {
        let user = self.store().get_user_by_id(&session.user_id).await?;
        check_new_password_for(new_password, Some(&user.username), Some(&user.email))
            .map_err(|error| error.about("newPassword"))?;
        self.confirm_password(
            &user,
            old_password,
            WrongPassword {
                words: "the old password is wrong",
                field: "oldPassword",
            },
            address,
        )
        .await?;
        let token = new_secret();
        let Some(ended) = self
            .store()
            .change_user_password(
                &user.id,
                &user.password_hash,
                &self.hash(new_password).await?,
                &session.id,
                &token_digest(&token),
            )
            .await
            .map_err(|error| AppError::from(error).context("unable to update password"))?
        else {
            // Hashing takes a while. The password that was checked above is not the
            // user's any more: an administrator set another one, or another request
            // changed it. This change must not undo that.
            return Err(AppError::conflict(
                "the password was changed in the meantime; sign in again",
            ));
        };
        self.ws().close(ended.into_scope());
        self.ws().session_goes_on_under(&session.id, &token);
        Ok(token)
    }

    /// Gives the account of `session`, which has no password, its first one, and ends
    /// the account's other sessions, as [`App::change_password`] does: the session it
    /// came through stays, under a new token, which is returned. There is no password
    /// to know: what is asked for is a session made through a provider no more than
    /// five minutes ago (`FRESH_SIGN_IN_MILLIS`). Checks `password` against the account
    /// with [`check_new_password_for`].
    ///
    /// # Errors
    ///
    /// Returns a conflict if the account has a password, also one set while this was
    /// under way: that one is changed by who knows it. Returns a 403 (reason
    /// `sign_in_again`) for a session that was not made through a provider just now, a
    /// bad-request error if `password` violates [`check_new_password_for`], a 429 if the
    /// server has too much password work to do, a not-found error if there is no such
    /// user, or the store's error.
    pub async fn set_password(
        &self,
        session: &Session,
        password: &str,
    ) -> Result<String, AppError> {
        let has_one =
            || AppError::conflict("the account has a password; change it by giving the old one");
        let user = self.store().get_user_by_id(&session.user_id).await?;
        // Asked before the hash is made, so that a request that is refused costs none.
        if !user.password_hash.is_empty() {
            return Err(has_one());
        }
        // The session vouches while it is the provider's word of a moment ago, as for
        // deleting such an account: a password outlives the session that sets it, ends
        // the account's other sessions and is the proof of what comes after.
        require_fresh_sign_in(session, now_millis(), "set a password")?;
        check_new_password_for(password, Some(&user.username), Some(&user.email))?;
        let token = new_secret();
        let Some(ended) = self
            .store()
            .change_user_password(
                &user.id,
                "",
                &self.hash(password).await?,
                &session.id,
                &token_digest(&token),
            )
            .await
            .map_err(|error| AppError::from(error).context("unable to set the password"))?
        else {
            return Err(has_one());
        };
        tracing::info!(user_id = %user.id, "an account without a password was given one");
        self.ws().close(ended.into_scope());
        self.ws().session_goes_on_under(&session.id, &token);
        self.shut_own_space_to(session).await;
        Ok(token)
    }

    /// Records that `session` gave the account's password, so that it opens the
    /// account's own space as a session made with the password does
    /// (`SessionTaken::opened_by`), and nothing else that it did not open. The session
    /// goes on under a new token, which is returned: it opens more than it did, and
    /// the token that opened less is taken by no request and no handshake from here
    /// on. Its websocket connections stay, marked as the session's that it is now
    /// (`Hub::session_gave_password`): they follow the space once they ask to, and no
    /// tab comes back under a cookie the answer has not replaced yet.
    ///
    /// # Errors
    ///
    /// Returns a conflict for an account that has no password, whose space takes any
    /// session, and for a password that was changed while this was under way. A wrong
    /// password and too many of them are refused as `App::confirm_password` refuses
    /// them, naming `password`: counted with the logins to the account at its address.
    /// Returns a not-found error if there is no such user, or the store's error.
    pub async fn confirm_session_password(
        &self,
        session: &Session,
        password: &str,
        address: Option<IpAddr>,
    ) -> Result<String, AppError> {
        let user = self.store().get_user_by_id(&session.user_id).await?;
        // Asked before the password is counted or checked: there is none to guess at.
        if user.password_hash.is_empty() {
            return Err(AppError::conflict(
                "the account has no password to confirm; its own space takes any session",
            ));
        }
        self.confirm_password(
            &user,
            password,
            WrongPassword {
                words: "the password is wrong",
                field: "password",
            },
            address,
        )
        .await?;
        let token = new_secret();
        let confirmed = ConfirmedPassword {
            session_id: &session.id,
            user_id: &user.id,
            seen_password_hash: &user.password_hash,
        };
        let recorded = self
            .store()
            .confirm_session_password(confirmed, &token_digest(&token), now_millis())
            .await
            .map_err(|error| AppError::from(error).context("unable to record the password"))?;
        if !recorded {
            // Checking a password takes a while: it was set anew meanwhile, which ended
            // this session or left it as one that has confirmed nothing.
            return Err(AppError::conflict(
                "the password was changed in the meantime; try again",
            ));
        }
        tracing::info!(user_id = %user.id, session_id = %session.id, "a session confirmed its account's password");
        self.ws().session_gave_password(&session.id, &token);
        Ok(token)
    }

    /// Checks that whoever holds a session of `user` knows the account's password,
    /// before something is done that the session alone is not to do.
    ///
    /// # Errors
    ///
    /// Returns a 429 with the time to wait if the password was got wrong too often, as
    /// for a login to the account at its address: a session is not the password, and
    /// whoever holds one must not get to guess at it without end. Returns 400 with the
    /// reason `invalid_credentials`, naming `wrong.field`, if the password is wrong.
    pub(crate) async fn confirm_password(
        &self,
        user: &User,
        password: &str,
        wrong: WrongPassword,
        address: Option<IpAddr>,
    ) -> Result<(), AppError> {
        // Counted with the logins to the account at its address, and one at a time from
        // an address, like them.
        let subject = password_limit_subject(user);
        let attempt = self
            .login_limiter()
            .admit_login(&[subject], address, Instant::now())
            .map_err(|RetryAfter(wait)| AppError::rate_limited(wait))?;
        let holder = PasswordHolder {
            limit_subject: subject,
            password_hash: &user.password_hash,
            locked: user.password_is_locked(),
        };
        if !self.is_password_of(holder, password, attempt).await? {
            tracing::debug!(user_id = %user.id, "invalid password for user");
            return Err(AppError::bad_request(wrong.words)
                .with_reason(Reason::InvalidCredentials)
                .with_field(wrong.field));
        }
        Ok(())
    }

    /// Whether `password` is the one of `holder`, which ends `attempt`, admitted at its
    /// name: a wrong one is a failure at the name, a right one ends the failures there.
    /// A locked password is a wrong one, found so after the same work.
    pub(in crate::app) async fn is_password_of(
        &self,
        holder: PasswordHolder<'_>,
        password: &str,
        attempt: crate::auth::limiter::Attempt,
    ) -> Result<bool, AppError> {
        let right = password.len() <= MAXIMUM_PASSWORD_BYTES
            && self.verify(holder.password_hash, password).await? != Verdict::Mismatch
            && !holder.locked;
        if right {
            attempt.succeeded(holder.limit_subject);
        } else {
            attempt.failed(Instant::now());
        }
        Ok(right)
    }

    /// Runs password work in the queue for it. What does not fit in the queue is
    /// answered 429.
    pub(super) async fn password_work<T: Send + 'static>(
        &self,
        work: impl FnOnce() -> T + Send + 'static,
    ) -> Result<T, AppError> {
        match self.inner_password_work().run(work).await {
            Ok(result) => Ok(result),
            Err(QueueError::Full(wait)) => Err(AppError::rate_limited(wait)),
            Err(QueueError::Failed) => Err(AppError::internal("password work did not finish")),
        }
    }

    pub(in crate::app) async fn hash(&self, password: &str) -> Result<String, AppError> {
        let password = password.to_owned();
        self.password_work(move || hash_password(&password))
            .await?
            .map_err(|error| AppError::internal(format_args!("{error}")))
    }

    pub(super) async fn verify(&self, hash: &str, password: &str) -> Result<Verdict, AppError> {
        let (hash, password) = (hash.to_owned(), password.to_owned());
        self.password_work(move || verify_password(&hash, &password))
            .await
    }
}
