//! Accepting an invitation: by an account that is there, or by one made for it, and what is
//! told of who was let in.

use std::net::IpAddr;

use fvoci_model::User;
use fvoci_model::{AcceptedInvitation, CheckedAccount, ContainerKind, Invitation};
use fvoci_store::{Acceptance, Accepted, Acceptor, Inviter, Signup, StoreError, Taken};

use super::super::auth::account_error;
use super::super::language::Language;
use super::super::signups::{Confirmation, SignupMarker};
use super::super::{App, Asker, Device};
use super::{ATTEMPTS, LOG_TARGET, mailed_to};
use crate::auth::now_millis;
use crate::auth::secret::token_digest;
use crate::collab::AccessScope;
use crate::error::AppError;

/// Who accepts a link.
#[derive(Debug, Clone, Copy)]
pub enum Accepting<'a> {
    /// The user of the request's session, and the provider it was made through.
    SignedIn(Asker<'a>),
    /// Somebody without an account, who asks for this one, from a screen in
    /// `language`.
    NewAccount {
        /// The account asked for.
        account: &'a CheckedAccount,
        /// The language tag of the screen, for the mail that confirms its address.
        language: &'a str,
        /// The secret of the browser's cookie, if it has one of a registration that
        /// waits ([`SignupMarker`]): this account replaces that registration.
        browser: Option<&'a str>,
    },
}

impl App {
    /// Lets somebody in by the link `token` is of, and says where: the user of a
    /// session, or a new account that is made with it, in one transaction with the
    /// counting of the use. An account that has all the link gives already is let in
    /// again, and uses nothing of the link.
    ///
    /// The maker of the link is looked at again where the acceptance is written, once
    /// the link is held: a link whose maker was taken out of the workspace while the
    /// acceptance waited lets nobody in, as a look at it says by then.
    ///
    /// A new account from the browser of a registration that waits for its address
    /// replaces that registration, in the same transaction: its name and address are
    /// free for the account, and the use it took of a link is given back, of this link
    /// too. An acceptance that is refused replaces nothing.
    ///
    /// `address` is where the request comes from: acceptances are counted against it
    /// as registrations are, and one of an address is under way at a time.
    ///
    /// An account that comes into the workspace as a member by it is given its welcome
    /// board there, if it was given none before (`App::welcome_member`): in the
    /// language of the account's settings; where they name none, in the language of
    /// the screen a new account was made on, if the server writes in it, or else the
    /// one the `Accept-Language` of `device` prefers; its days are those of the time
    /// zone of the account's settings, or else of the one `device` says it is in.
    ///
    /// # Errors
    ///
    /// Returns one and the same 404 (reason `invitation_unavailable`) for a token that
    /// lets nobody in, whatever is wrong with it; a conflict error if the name or the
    /// email address of a new account is taken; a 429 if there are too many attempts
    /// from the address; and the store's error if nothing could be stored.
    pub async fn accept_invitation(
        &self,
        token: &str,
        accepting: Accepting<'_>,
        address: Option<IpAddr>,
        device: &Device,
    ) -> Result<Admission, AppError> {
        let attempt = self.admit_registration(address)?;
        let mut new_user = None;
        let mut pending_signup = None;
        let mut settled = None;
        for _ in 0..ATTEMPTS {
            match self
                .try_accepting(token, accepting, &mut new_user, &mut pending_signup)
                .await
            {
                Ok(Tried::Settled(found)) => {
                    let Settled {
                        app,
                        accepted,
                        waiting,
                    } = *found;
                    settled = Some((app, accepted, waiting));
                    break;
                }
                // Whether the maker may still invite is asked again, of what they are now.
                Ok(Tried::Again) => {}
                Err(error) => {
                    self.give_back_unsent_verification(pending_signup);
                    return Err(error);
                }
            }
        }
        // Its maker was changed every time it was tried: as good as no link.
        let Some((app, accepted, waiting)) = settled else {
            self.give_back_unsent_verification(pending_signup);
            return Err(AppError::invitation_unavailable());
        };
        if let Some(pending) = waiting {
            tracing::info!(
                target: LOG_TARGET,
                signup_id = %pending.signup.id,
                workspace_id = %accepted.workspace_id,
                "an invitation was accepted by a registration that waits for its address"
            );
            if pending.confirmation.is_some() {
                self.wake_mail();
            }
            return Ok(Admission::Waiting(pending.browser));
        }
        if new_user.is_some() {
            self.metrics().registered();
        }
        app.announce_admission(&accepted).await;
        // A guest's link names a board; a link for members names none.
        if accepted.used && accepted.container_id.is_none() {
            // The acceptance is done with: another from the address waits no longer.
            drop(attempt);
            // An account made here is written to in the language of the screen it was
            // made on, as one whose address is confirmed first is, if the server
            // writes in it: or else as the header has it.
            let language = match accepting {
                Accepting::NewAccount { language, .. } => {
                    Language::written_in(language).map(Language::tag)
                }
                Accepting::SignedIn(_) => None,
            };
            app.welcome_member(
                &accepted.user_id,
                &accepted.workspace_id,
                &device.written_to_in(language),
            )
            .await;
        }
        tracing::info!(
            target: LOG_TARGET,
            user_id = %accepted.user_id,
            workspace_id = %accepted.workspace_id,
            new_account = new_user.is_some(),
            used = accepted.used,
            "an invitation was accepted"
        );
        let container_kind = app.kind_of_admitted(accepted.container_id.as_deref()).await;
        Ok(Admission::LetIn(AcceptedInvitation {
            workspace_id: accepted.workspace_id,
            container_id: accepted.container_id,
            container_kind,
        }))
    }

    /// Whether what a guest was let onto is a board or a wiki, which says the address
    /// they go to; asked of the organization this handle is of. One gone meanwhile has
    /// no kind, and neither has one that could not be read: the board's address tells
    /// them so.
    pub(in crate::app) async fn kind_of_admitted(
        &self,
        container_id: Option<&str>,
    ) -> Option<ContainerKind> {
        let container_id = container_id?;
        match self.store().get_container(container_id).await {
            Ok(container) => Some(container.kind),
            Err(error) if error.is_not_found() => None,
            Err(error) => {
                tracing::warn!(
                    target: LOG_TARGET,
                    %container_id,
                    %error,
                    "the kind of the board or wiki somebody was let onto was not read"
                );
                None
            }
        }
    }

    /// Returns a verification quota slot taken by a prepared registration that was
    /// never committed.
    fn give_back_unsent_verification(&self, pending: Option<PendingSignup>) {
        if let Some(unsent) = pending
            && let Some(reservation) = unsent
                .confirmation
                .as_ref()
                .and_then(Confirmation::reservation)
        {
            self.inner
                .mail
                .give_back_verification(&unsent.signup.email, reservation);
        }
    }

    /// One attempt of [`App::accept_invitation`]: settled, or to be tried again for a
    /// maker who changed meanwhile. A new account is hashed once, into `new_user`, and
    /// a pending registration is prepared once, into `pending_signup`, so retries do
    /// not spend extra verification quota.
    async fn try_accepting(
        &self,
        token: &str,
        accepting: Accepting<'_>,
        new_user: &mut Option<User>,
        pending_signup: &mut Option<PendingSignup>,
    ) -> Result<Tried, AppError> {
        let replacing = match accepting {
            Accepting::NewAccount { browser, .. } => self.replaced_by(browser),
            Accepting::SignedIn(_) => None,
        };
        let replacing = replacing.as_deref();
        let usable = self.usable_invitation(token, replacing);
        let Some((app, invitation, maker)) = usable.await? else {
            return Err(AppError::invitation_unavailable());
        };
        let inviter = maker.inviter(&invitation.created_by);
        let digest = token_digest(token);
        let now = now_millis();
        // Only now, for a link that is there, is a password hashed, and once.
        let (acceptance, is_waiting) = match accepting {
            Accepting::SignedIn(asker) => {
                // Who holds the link knows the organization it leads into: a session
                // that organization does not take is told so, and let in nowhere.
                app.require_session_opens_organization(asker).await?;
                let acceptor = Acceptor::Account(asker.user_id);
                let result = app
                    .store()
                    .accept_invitation(&digest, acceptor, now, inviter)
                    .await;
                (result, false)
            }
            Accepting::NewAccount {
                account, language, ..
            } => {
                let link = LinkAttempt {
                    invitation: &invitation,
                    digest: &digest,
                    now,
                    inviter,
                    replacing,
                };
                app.accept_new_account(link, account, language, new_user, pending_signup)
                    .await?
            }
        };
        let acceptance = acceptance.map_err(|error| match error {
            // Used up after all, by the time the acceptance was written.
            StoreError::Conflict(Taken::LinkUse) => AppError::invitation_unavailable(),
            error @ StoreError::Conflict(_) => account_error(error),
            error => AppError::from(error).context("unable to accept an invitation"),
        })?;
        match acceptance {
            Acceptance::Accepted(accepted) => {
                let waiting = is_waiting.then(|| pending_signup.take()).flatten();
                if waiting.is_none() {
                    app.collab()
                        .recheck_access(
                            &app,
                            AccessScope::workspace(&accepted.workspace_id)
                                .of_user(&accepted.user_id),
                        )
                        .await;
                }
                Ok(Tried::Settled(Box::new(Settled {
                    app,
                    accepted,
                    waiting,
                })))
            }
            // Ended, used up or revoked since it was read.
            Acceptance::Unavailable => Err(AppError::invitation_unavailable()),
            Acceptance::InviterChanged => Ok(Tried::Again),
        }
    }

    /// Accepts or reserves `link` for a new account, hashing `new_user` and preparing
    /// `pending_signup` at most once across retries.
    async fn accept_new_account(
        &self,
        link: LinkAttempt<'_>,
        account: &CheckedAccount,
        language: &str,
        new_user: &mut Option<User>,
        pending_signup: &mut Option<PendingSignup>,
    ) -> Result<(Result<Acceptance, StoreError>, bool), AppError> {
        let user = match new_user {
            Some(user) => user,
            empty => empty.insert(self.new_account(account, link.replacing).await?),
        };
        let skip_handle = account.skipped_handle();
        let skip_handle = skip_handle.as_deref();
        if self.verifies_email() && !mailed_to(link.invitation, &user.email) {
            let pending = match pending_signup {
                Some(pending) => pending,
                empty => {
                    let (signup, browser, confirmation) = self
                        .signup_by_link(user, &link.invitation.id, language, link.now)
                        .await?;
                    empty.insert(PendingSignup {
                        signup,
                        browser,
                        confirmation,
                    })
                }
            };
            let reserved = self
                .store()
                .reserve_invitation(
                    link.digest,
                    &mut pending.signup,
                    link.replacing,
                    link.now,
                    link.inviter,
                    skip_handle,
                    pending
                        .confirmation
                        .as_ref()
                        .map(|mail| mail.mail(link.now))
                        .as_ref(),
                )
                .await;
            return Ok((reserved, true));
        }
        let acceptor = match link.replacing {
            Some(browser) => Acceptor::Replacing {
                user,
                skip_handle,
                browser,
            },
            None => Acceptor::NewAccount { user, skip_handle },
        };
        let accepted = self
            .store()
            .accept_invitation(link.digest, acceptor, link.now, link.inviter)
            .await;
        Ok((accepted, false))
    }

    /// Shows who came in by a guest's link to whoever is on its board.
    pub(in crate::app) async fn announce_admission(&self, accepted: &Accepted) {
        let (true, Some(container_id)) = (accepted.used, &accepted.container_id) else {
            return;
        };
        match self
            .store()
            .get_member_for_container(container_id, &accepted.user_id)
            .await
        {
            Ok(member) => {
                self.broadcast_member_change_in_background(accepted.workspace_id.clone(), member);
            }
            Err(error) => tracing::warn!(
                target: LOG_TARGET,
                %error,
                container_id,
                "a guest who came in was not announced to the board"
            ),
        }
    }
}

/// Where an acceptance let somebody in, or that it waits for an address.
#[derive(Debug, Clone)]
pub enum Admission {
    /// Somebody was let in, here.
    LetIn(AcceptedInvitation),
    /// A registration waits for its address to be confirmed by the link mailed to it:
    /// nobody is let in until then. The marker is for the cookie of the browser it was
    /// made from.
    Waiting(SignupMarker),
}

/// The link context of one acceptance attempt.
struct LinkAttempt<'a> {
    invitation: &'a Invitation,
    digest: &'a str,
    now: i64,
    inviter: Inviter<'a>,
    replacing: Option<&'a str>,
}

/// A registration prepared for an acceptance that waits for its address, kept across
/// retries on `InviterChanged` so its verification quota slot is taken once.
struct PendingSignup {
    signup: Signup,
    browser: SignupMarker,
    confirmation: Option<Confirmation>,
}

/// An acceptance that was written.
struct Settled {
    /// The application behind the wall of the link's organization.
    app: App,
    accepted: Accepted,
    /// The registration that waits for its address, where a new account waits, and
    /// the marker of the browser it was made from.
    waiting: Option<PendingSignup>,
}

/// What an attempt to accept came to.
enum Tried {
    /// Accepted, by an account or by a registration that waits.
    Settled(Box<Settled>),
    /// The maker of the link changed meanwhile.
    Again,
}
