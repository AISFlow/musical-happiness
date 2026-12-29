//! Making an error: one of each kind, as the API answers it, and what is said of where
//! the request was refused.

use fvoci_model::json_pointer;

use super::{AppError, ErrorKind, Place, Reason, Refused, Subject};

impl AppError {
    /// A 503 error: the server cannot serve for now. `message` is sent to the client: it
    /// says what is not there in words of the server's, never a cause.
    pub fn service_unavailable(message: &'static str) -> Self {
        Self::new(ErrorKind::ServiceUnavailable, message)
    }

    /// A 503 error for a statement the database did not take in its time
    /// ([`StoreError::is_busy`]).
    ///
    /// [`StoreError::is_busy`]: fvoci_store::StoreError::is_busy
    pub(super) fn database_busy() -> Self {
        Self::service_unavailable("the database is busy; try again")
            .with_reason(Reason::DatabaseBusy)
    }

    /// A 429 error: too many attempts, try again after `wait`. The wait is told in
    /// whole seconds, rounded up, in the `Retry-After` header and in the body.
    pub fn rate_limited(wait: std::time::Duration) -> Self {
        let seconds = wait.as_secs() + u64::from(wait.subsec_nanos() > 0);
        let mut error = Self::new(ErrorKind::RateLimited, "too many attempts; try again later");
        error.more().retry_after = Some(seconds.max(1));
        error
    }

    /// A 429 error for a quota of what is done within a time: `message` says which, and
    /// `wait` is told as [`AppError::rate_limited`] tells it.
    pub fn quota_reached(
        message: impl std::fmt::Display,
        reason: Reason,
        wait: std::time::Duration,
    ) -> Self {
        let mut error = Self::rate_limited(wait).with_reason(reason);
        error.message = message.to_string();
        error
    }

    /// A 400 error for an account that made as many organizations as one may, which
    /// `limit` is.
    pub(super) fn too_many_organizations(limit: u32) -> Self {
        Self::bad_request(format_args!(
            "an account starts at most {limit} organizations"
        ))
        .with_reason(Reason::TooManyOrganizations)
        .with_limit(u64::from(limit))
    }

    /// A 400 error for an account that holds as many personal API tokens that open
    /// anything as one may, which `limit` is.
    pub(crate) fn too_many_api_tokens(limit: usize) -> Self {
        Self::bad_request(format_args!(
            "an account holds at most {limit} personal API tokens in use: take one back first"
        ))
        .with_reason(Reason::TooManyApiTokens)
        .with_limit(u64::try_from(limit).unwrap_or(u64::MAX))
    }

    /// A 429 error for a limit on what is held at once, rather than on attempts: no
    /// wait is told, since what frees room is the client's own doing or another's.
    pub fn limited(message: impl std::fmt::Display, reason: Reason) -> Self {
        Self::new(ErrorKind::RateLimited, message).with_reason(reason)
    }

    /// A 400 error with the given message.
    pub fn bad_request(message: impl std::fmt::Display) -> Self {
        Self::new(ErrorKind::BadRequest, message)
    }

    /// A 401 error with the given message.
    pub fn unauthorized(message: impl std::fmt::Display) -> Self {
        Self::new(ErrorKind::Unauthorized, message)
    }

    /// A 403 error requiring recent password confirmation before operator endpoints.
    pub fn password_confirmation_required() -> Self {
        Self::forbidden("recent password confirmation is required for operator actions")
            .with_reason(Reason::PasswordConfirmationRequired)
    }

    /// A 403 error when personal data processing is suspended for the account (PIPA Art. 37).
    pub fn processing_suspended() -> Self {
        Self::forbidden("personal data processing is suspended for this account")
            .with_reason(Reason::ProcessingSuspended)
    }

    /// The 401 of a session that is good and does not open what is the organization
    /// `org_id`'s: that one takes only sessions made through its provider. The answer
    /// names the organization, which the sign-in that opens it is started for.
    pub fn sso_required(org_id: &str) -> Self {
        let mut error = Self::new(
            ErrorKind::Unauthorized,
            "sign in through the organization's provider to open this",
        )
        .with_reason(Reason::SsoRequired);
        error.more().org_id = Some(org_id.to_owned());
        error
    }

    /// The 401 of a session that is good and does not open the user's own space: the
    /// account has a password, and the space takes only sessions that showed it.
    pub fn password_sign_in_required() -> Self {
        Self::new(
            ErrorKind::Unauthorized,
            "give the account's password to open this",
        )
        .with_reason(Reason::PasswordSignInRequired)
    }

    /// A 403 error with the given message.
    pub fn forbidden(message: impl std::fmt::Display) -> Self {
        Self::new(ErrorKind::Forbidden, message)
    }

    /// A 404 error for a kind of thing, such as `board`: `board not found`.
    ///
    /// The message names the kind and nothing else, so that it is the same for a thing
    /// that does not exist and for one the requester may not know about.
    pub fn not_found(what: impl std::fmt::Display) -> Self {
        Self::new(ErrorKind::NotFound, format_args!("{what} not found"))
    }

    /// The 403 error of a registration on a server that has its organization: who is not its
    /// first user gets in by an invitation.
    pub fn invitation_required() -> Self {
        Self::forbidden("this server has its organization; an invitation lets you in")
            .with_reason(Reason::InvitationRequired)
    }

    /// The 404 error of a link that lets nobody in, whatever is wrong with it: no such
    /// link, one that ended, one that was used up, one that was revoked.
    pub fn invitation_unavailable() -> Self {
        Self::not_found("invitation").with_reason(Reason::InvitationUnavailable)
    }

    /// A 405 error.
    pub fn method_not_allowed() -> Self {
        Self::new(ErrorKind::MethodNotAllowed, "method not allowed")
    }

    /// A 409 error with the given message.
    pub fn conflict(message: impl std::fmt::Display) -> Self {
        Self::new(ErrorKind::Conflict, message)
    }

    /// The 409 of a session made through the organization's provider as it was before it
    /// was removed, switched off or changed: the session stays signed in, and what it
    /// asked waits for one made through the provider as it is now.
    pub fn provider_changed() -> Self {
        Self::conflict(
            "the organization's provider has changed since this session was made through it: \
             sign in through it again to make a token",
        )
        .with_reason(Reason::ProviderChanged)
    }

    /// A 412 error with the given message.
    pub fn precondition_failed(message: impl std::fmt::Display) -> Self {
        Self::new(ErrorKind::PreconditionFailed, message)
    }

    /// A 416 error with the given message.
    pub fn range_not_satisfiable(message: impl std::fmt::Display) -> Self {
        Self::new(ErrorKind::RangeNotSatisfiable, message)
    }

    /// A 422 error with the given message.
    pub fn unprocessable_entity(message: impl std::fmt::Display) -> Self {
        Self::new(ErrorKind::UnprocessableEntity, message)
    }

    /// A 413 error that names the limit, in bytes, that the request body exceeds.
    pub fn payload_too_large(limit: u64) -> Self {
        let mut error = Self::new(
            ErrorKind::PayloadTooLarge,
            format_args!("the request body is larger than {limit} bytes"),
        );
        error.more().limit = Some(limit);
        error
    }

    /// A 413 error for what the request names, not its body, being over `limit`.
    pub fn too_large(message: impl std::fmt::Display, limit: u64) -> Self {
        let mut error = Self::new(ErrorKind::PayloadTooLarge, message);
        error.more().limit = Some(limit);
        error
    }

    /// A 500 error with the given cause, which is logged and not sent to the client.
    pub fn internal(cause: impl std::fmt::Display) -> Self {
        Self::from(anyhow::anyhow!("{cause}"))
    }

    /// Adds the stable reason a client can act on.
    #[must_use]
    pub fn with_reason(mut self, reason: Reason) -> Self {
        self.reason = Some(reason);
        self
    }

    /// Names the member of the request body that was refused, by its name: a member of
    /// the object the body is.
    #[must_use]
    pub fn with_field(self, field: &str) -> Self {
        self.with_pointer(json_pointer(field))
    }

    /// Names what of the request body was refused by a JSON Pointer to it, for what is
    /// deeper than a member of the body: `/blocks/0/title`.
    #[must_use]
    pub fn with_pointer(self, pointer: impl Into<String>) -> Self {
        self.refusing(Place::Body(pointer.into()))
    }

    /// Names the parameter of the query or of the path that was refused.
    #[must_use]
    pub fn with_parameter(self, name: &str) -> Self {
        self.refusing(Place::Parameter(name.to_owned()))
    }

    /// Names the request header that was refused.
    #[must_use]
    pub fn with_header(self, name: &str) -> Self {
        self.refusing(Place::Header(name.to_owned()))
    }

    /// One error for what this one and `other` refuse, where a check looks at two
    /// things and has an error for each that names what it refuses: the entries of
    /// both, each with the words and the reason of its own error. The error is of this
    /// one's kind and says how many things were refused.
    #[must_use]
    pub fn and(self, other: Self) -> Self {
        debug_assert!(
            self.kind == other.kind && !self.refused.is_empty() && !other.refused.is_empty(),
            "two errors of one kind that each name what they refuse"
        );
        let kind = self.kind;
        let refused: Vec<Refused> = self.settled().chain(other.settled()).collect();
        let mut error = Self::new(
            kind,
            format_args!("{} things of the request were refused", refused.len()),
        );
        error.refused = refused;
        error
    }

    /// What the error refuses, each entry with the error's reason where it has none of
    /// its own.
    fn settled(self) -> impl Iterator<Item = Refused> {
        let reason = self.reason.map(Reason::as_str);
        self.refused.into_iter().map(move |refused| Refused {
            reason: refused.reason.or(reason),
            ..refused
        })
    }

    /// Says that what was refused in the body is under `prefix`, a JSON Pointer: for a
    /// request that carries a list of what the error is about, `/blocks/2`.
    #[must_use]
    pub fn under(mut self, prefix: &str) -> Self {
        for refused in &mut self.refused {
            if let Place::Body(pointer) = &mut refused.place {
                pointer.insert_str(0, prefix);
            }
        }
        self
    }

    /// Says where in a request with a list of blocks the members are that the store
    /// refused of one of them: under `list` (a JSON Pointer, empty if the body is the
    /// list) at the place its identifier has among `ids`. A refusal of a block that is
    /// not among them, or of one of the request's boards, names no member: where it is
    /// cannot be said. Any other error is left as it is.
    #[must_use]
    pub fn among_blocks<'a>(mut self, ids: impl IntoIterator<Item = &'a str>, list: &str) -> Self {
        let index = match self.subject.take() {
            None => return self,
            Some(Subject::Block(block)) => ids.into_iter().position(|id| id == block),
            Some(Subject::Board) => None,
        };
        if let Some(index) = index {
            return self.under(&format!("{list}/{index}"));
        }
        self.refused
            .retain(|refused| !matches!(refused.place, Place::Body(_)));
        self
    }

    /// Says that the members the store refused of the block `block_id` are under `at`, a
    /// JSON Pointer: for a request that carries one block apart from the rest, as a
    /// board's first view. Any other error is left as it is.
    #[must_use]
    pub fn of_block(mut self, block_id: &str, at: &str) -> Self {
        if matches!(&self.subject, Some(Subject::Block(block)) if block == block_id) {
            self.subject = None;
            return self.under(at);
        }
        self
    }

    /// Says that what was refused is no member of the request body: for what is
    /// checked of something the request only names, as an archive is by its upload.
    /// The words of the error still say what is wrong.
    #[must_use]
    pub fn outside_the_request(mut self) -> Self {
        self.subject = None;
        self.refused
            .retain(|refused| !matches!(refused.place, Place::Body(_)));
        self
    }

    /// Says that what was refused at the JSON Pointer `from` (or a member below it) is at
    /// `to` in the request: for a request that names a member otherwise than what it
    /// changes does, as a patch's `updatedProperties` are a board's `properties`.
    #[must_use]
    pub fn moved(mut self, from: &str, to: &str) -> Self {
        for refused in &mut self.refused {
            let Place::Body(pointer) = &mut refused.place else {
                continue;
            };
            if pointer == from {
                to.clone_into(pointer);
            } else if let Some(rest) = pointer.strip_prefix(from)
                && rest.starts_with('/')
            {
                *pointer = format!("{to}{rest}");
            }
        }
        self
    }

    fn refusing(mut self, place: Place) -> Self {
        self.refused.push(Refused {
            place,
            reason: None,
        });
        self
    }

    /// Names the limit the request went over: bytes for a body, a count for a
    /// collection.
    #[must_use]
    pub fn with_limit(mut self, limit: u64) -> Self {
        self.more().limit = Some(limit);
        self
    }
}
