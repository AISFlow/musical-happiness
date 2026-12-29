//! The error type of the application and API layers.
//!
//! Every error answer of the API has one body, the [`Problem`] of RFC 9457, sent as
//! `application/problem+json`: a `type` that names the kind of problem and is the same
//! for every problem of the kind, its `title`, the `status`, a `detail` for developers,
//! and where a client needs them a `reason`, what of the request was refused (`errors`)
//! or the exceeded `limit`.
//!
//! Here is what an error is and what its body says. The answer it becomes, with its
//! status line and headers, is made in `error_response`: this module knows a status
//! as a number and nothing else of HTTP.

use fvoci_model::{BlockError, InvalidInput, Problem};
use fvoci_store::StoreError;

/// Where the server describes its kinds of problem: `/problems/<name>` is the `type`
/// of a problem, and the path of the page about it.
pub const PROBLEMS_PATH: &str = "/problems";

/// The `type` of the problems of the kind `name`, on a server at the root of its host:
/// the path of the page about the kind. A server under a base path has the base path
/// before it, which the request log adds.
pub fn type_reference(name: &str) -> String {
    format!("{PROBLEMS_PATH}/{name}")
}

/// The text every server error is answered with; what went wrong is in the log.
const INTERNAL_MESSAGE: &str = "internal server error";

/// The `reason` of what was refused when neither the error nor the check that refused
/// it tells a finer one.
const INVALID: &str = "invalid";

/// The most entries an answer lists of what a check refused: a request can be made to
/// have thousands of members that are wrong, and each entry repeats a name of the
/// client's own.
const MAX_ENTRIES: usize = 100;

/// Where in a request something that was refused is.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Place {
    /// In the body, at this JSON Pointer.
    Body(String),
    /// The parameter of this name, of the query or of the path.
    Parameter(String),
    /// The header of this name.
    Header(String),
}

/// What the store refused the members of.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Subject {
    /// The block with this identifier.
    Block(String),
    /// A board; the store does not say which.
    Board,
}

/// One thing of a request that was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Refused {
    place: Place,
    /// Why; the reason of the error, or [`INVALID`], if `None`.
    reason: Option<&'static str>,
}

/// An error of a request.
///
/// The message of every kind except [`ErrorKind::Internal`] is sent to the client.
#[derive(Debug)]
pub struct AppError {
    kind: ErrorKind,
    message: String,
    reason: Option<Reason>,
    /// What of the request was refused, where the error is about something of it.
    refused: Vec<Refused>,
    /// What the refused members are of, where the store refused a block or a board: a
    /// request with a list of them says with it which one, or that it cannot say
    /// ([`AppError::among_blocks`]). Never sent.
    subject: Option<Subject>,
    /// What few errors say besides: boxed, so that an error stays small to hand back.
    more: Option<Box<More>>,
    /// The cause of a server error, for the log.
    cause: Option<anyhow::Error>,
}

/// What few errors say besides their words and their reason.
#[derive(Debug, Default)]
struct More {
    /// The limit that was exceeded.
    limit: Option<u64>,
    /// How many seconds to wait before trying again.
    retry_after: Option<u64>,
    /// The organization to sign in to, where that is what the error asks for.
    org_id: Option<String>,
    /// What of its plan an organization may have no more of.
    capability: Option<fvoci_model::Capability>,
}

impl std::fmt::Display for AppError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.cause {
            Some(cause) => write!(formatter, "{cause:#}"),
            None => formatter.write_str(&self.message),
        }
    }
}

impl std::error::Error for AppError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        self.cause.as_ref().map(|cause| {
            let cause: &(dyn std::error::Error + Send + Sync + 'static) = cause.as_ref();
            let cause: &(dyn std::error::Error + 'static) = cause;
            cause
        })
    }
}

impl AppError {
    pub(crate) fn new(kind: ErrorKind, message: impl std::fmt::Display) -> Self {
        Self {
            kind,
            message: message.to_string(),
            reason: None,
            refused: Vec::new(),
            subject: None,
            more: None,
            cause: None,
        }
    }

    /// What few errors say besides, to be set.
    fn more(&mut self) -> &mut More {
        self.more.get_or_insert_default()
    }

    /// An error of the kind `kind`, for an answer that no code of this server made:
    /// `words` is what it tells the client, but for a server error, which says what
    /// every server error says.
    pub(crate) fn of_kind(kind: ErrorKind, words: &str) -> Self {
        Self::new(
            kind,
            if kind == ErrorKind::Internal {
                INTERNAL_MESSAGE
            } else {
                words
            },
        )
    }

    /// Says where the error came up, for the log. A server error carries it in its
    /// cause. What a client is told does not change: the words of the app layer about
    /// its own steps are not for clients.
    #[must_use]
    pub fn context(mut self, context: impl std::fmt::Display) -> Self {
        if let Some(cause) = self.cause.take() {
            self.cause = Some(cause.context(context.to_string()));
        } else {
            tracing::debug!(%context, error = %self.message, "API error");
        }
        self
    }

    /// The kind of this error.
    pub fn kind(&self) -> ErrorKind {
        self.kind
    }

    /// The reason a client can act on, if the error has one.
    pub fn reason(&self) -> Option<Reason> {
        self.reason
    }

    /// Returns `true` if this is a 404 error.
    pub fn is_not_found(&self) -> bool {
        self.kind == ErrorKind::NotFound
    }

    /// Returns `true` if this error refuses the requester (401, 403 or 404) rather than
    /// failing: what an access check answers to a user who may not do what they ask.
    pub fn is_refusal(&self) -> bool {
        matches!(
            self.kind,
            ErrorKind::NotFound | ErrorKind::Forbidden | ErrorKind::Unauthorized
        )
    }

    /// The HTTP status this error is reported with.
    pub fn status(&self) -> u16 {
        self.kind.status()
    }

    /// Returns `true` if the request is at fault and not the server: a status from 400
    /// to 499.
    pub fn is_client_error(&self) -> bool {
        (400..500).contains(&self.status())
    }

    /// Writes the error to the log as it is answered: a server error with its cause,
    /// which the client is not told; any other with its status and its message, for
    /// who debugs.
    pub(crate) fn log(&self) {
        if let Some(cause) = &self.cause {
            if self.reason == Some(Reason::DatabaseBusy) {
                // Of the moment, not of the server: told, and not as a failure.
                tracing::warn!(error = %format!("{cause:#}"), "the database was busy");
            } else {
                tracing::error!(error = %format!("{cause:#}"), "API error");
            }
        } else {
            tracing::debug!(status = self.status(), error = %self.message, "API error");
        }
    }

    /// The body this error is reported with, as it is before the request log has it:
    /// without the identifier of the request, and with its `type` as on a server at the
    /// root of its host.
    pub fn body(&self) -> Problem {
        let (name, title) = match self.reason {
            Some(reason) => (reason.name(), reason.title()),
            None => (self.kind.name().to_owned(), self.kind.title()),
        };
        let reason = self.reason.map(Reason::as_str);
        let errors = self
            .refused
            .iter()
            .map(|refused| {
                let mut input = InvalidInput {
                    reason: refused.reason.or(reason).unwrap_or(INVALID).to_owned(),
                    ..InvalidInput::default()
                };
                match &refused.place {
                    Place::Body(pointer) => input.pointer = Some(pointer.clone()),
                    Place::Parameter(name) => input.parameter = Some(name.clone()),
                    Place::Header(name) => input.header = Some(name.clone()),
                }
                input
            })
            .collect();
        let more = self.more.as_deref();
        Problem {
            problem_type: type_reference(&name),
            title: title.to_owned(),
            status: self.status(),
            detail: self.message.clone(),
            instance: None,
            reason: reason.map(str::to_owned),
            errors,
            limit: more.and_then(|more| more.limit),
            retry_after: more.and_then(|more| more.retry_after),
            request_id: None,
            org_id: more.and_then(|more| more.org_id.clone()),
            capability: more.and_then(|more| more.capability),
        }
    }
}

impl From<anyhow::Error> for AppError {
    fn from(cause: anyhow::Error) -> Self {
        // Nothing was wrong with the request, and nothing with the server but the
        // moment: the statement did nothing, and the next try may find the database
        // free. The store's error may have come the long way round, with words about
        // where.
        let busy = cause
            .chain()
            .filter_map(|cause| cause.downcast_ref::<StoreError>())
            .any(StoreError::is_busy);
        if busy {
            return Self {
                cause: Some(cause),
                ..Self::database_busy()
            };
        }
        Self {
            cause: Some(cause),
            ..Self::new(ErrorKind::Internal, INTERNAL_MESSAGE)
        }
    }
}

impl AppError {
    /// Maps a [`fvoci_model::BodyError`] at the named request field (`body` or
    /// `appendBody`) into a 400 Bad Request with the exact JSON Pointer.
    pub(crate) fn from_body_error(field: &str, error: fvoci_model::BodyError) -> Self {
        let (pointer, reason) = match &error {
            fvoci_model::BodyError::InvalidNode { path, .. } => (format!("/{field}{path}"), None),
            fvoci_model::BodyError::TableTooLarge { path } => {
                (format!("/{field}{path}"), Some(Reason::TableTooLarge))
            }
            _ => (format!("/{field}"), None),
        };
        let refused = Self::bad_request(error).with_pointer(pointer);
        match reason {
            Some(reason) => refused.with_reason(reason),
            None => refused,
        }
    }
}

impl From<StoreError> for AppError {
    fn from(error: StoreError) -> Self {
        match error {
            StoreError::TeamSelfJoining => {
                Self::forbidden(error).with_reason(Reason::TeamSelfJoining)
            }
            StoreError::GuestCannotJoinTeam => {
                Self::conflict(error).with_reason(Reason::GuestCannotJoinTeam)
            }
            StoreError::CopyOutDisabled => {
                Self::forbidden("copying containers outside this organization is disabled")
                    .with_reason(Reason::CopyOutDisabled)
            }
            StoreError::ConsentChanged(_) => {
                Self::conflict(error).with_reason(Reason::ConsentChanged)
            }
            StoreError::NotFound(_) | StoreError::NotAllFound { .. } | StoreError::NoRows => {
                tracing::debug!(%error, "not found in the store");
                Self::new(ErrorKind::NotFound, "not found")
            }
            StoreError::TooManyClientStateEntries { limit } => Self::bad_request(error)
                .with_field("updatedFields")
                .with_limit(u64::try_from(limit).unwrap_or(u64::MAX)),
            StoreError::NotFirstUser => Self::invitation_required(),
            StoreError::NoFirstUser => fvoci_model::RegisterRequest::organization_required().into(),
            StoreError::TooManyOrganizations { limit } => Self::too_many_organizations(limit),
            StoreError::UserNotFound(_) => {
                tracing::debug!(%error, "not found in the store");
                Self::not_found("user")
            }
            // What a client sent and the store refused.
            StoreError::DuplicateReorderId(_)
            | StoreError::InvalidBlock {
                source: BlockError::TitleSizeLimitExceeded | BlockError::FieldsSizeLimitExceeded,
                ..
            }
            | StoreError::InvalidContainersAndBlocks(_)
            | StoreError::BlockNotInDeletedContainers { .. }
            | StoreError::InvalidInput(_) => Self::bad_request(error),
            StoreError::InvalidCategory(refused) => Self::from(refused),
            StoreError::InvalidSubscription(refused) => Self::from(refused),
            StoreError::Refused(refused) => Self::from(refused),
            StoreError::InvalidContainer(refused) => Self::from_container_error(refused),
            // Other block refusals name the member and block; a missing/foreign parent
            // answers alike, and a block without a board is no request's mistake.
            StoreError::InvalidBlock { id, source }
                if !matches!(source, BlockError::EmptyContainerId) =>
            {
                let mut error = Self::from(source);
                error.subject = Some(Subject::Block(id));
                error
            }
            StoreError::InvalidBody { field, source } => Self::from_body_error(field, source),
            // What a request names by something that is no identifier does not exist.
            // The text is not echoed: it is the client's own, and it may be long.
            StoreError::InvalidId(_) => {
                tracing::debug!(%error, "a write named something that is no identifier");
                Self::bad_request("an identifier in the request is not a valid identifier")
            }
            StoreError::TimeOutOfRange(_) => {
                tracing::debug!(%error, "a request gave a time no database holds");
                Self::bad_request("a time in the request is out of range")
            }
            StoreError::Conflict(_) | StoreError::PairingsChanged => Self::conflict(error),
            StoreError::OverPlan(over) => Self::from(over),
            StoreError::NotRestorable {
                source: source @ BlockError::DayTaken { .. },
                ..
            } => Self::from(source),
            StoreError::NotRestorable { source, .. } => Self::conflict(format_args!(
                "the block cannot come back where it was: {source}"
            )),
            StoreError::StorageFull { limit } => {
                Self::storage_full(u64::try_from(limit).unwrap_or(u64::MAX))
            }
            StoreError::UploadOffsetConflict { expected, actual } => {
                Self::conflict(format_args!("Upload-Offset {actual} != {expected}"))
            }
            StoreError::UploadBusy => Self::conflict("another PATCH is active on this upload"),
            StoreError::Stale { .. } => {
                Self::conflict("the block has changed since it was read").context(error)
            }
            StoreError::DocumentWritten { .. } => Self::service_unavailable(
                "what is stored of the document was written since this server read it",
            )
            .with_reason(Reason::DocumentUnavailable)
            .context(error),
            other => Self::from(anyhow::Error::from(other)),
        }
    }
}

mod account_errors;
mod kind;
mod making;
mod model_errors;
mod or_missing;
mod plan_limit;
mod reason;
#[cfg(test)]
mod tests;

pub use kind::ErrorKind;
pub(crate) use or_missing::OrMissing;
pub use reason::Reason;
