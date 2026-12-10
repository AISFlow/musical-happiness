//! What kind of error a request ended with, and the status it is answered with.

/// What kind of error a request ended with. The HTTP status follows from it, and the
/// `type` of the problem where the error has no [`Reason`](super::Reason).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorKind {
    /// The request is malformed or asks for something invalid: 400.
    BadRequest,
    /// The request carries no valid session, or the login failed: 401.
    Unauthorized,
    /// The user can see the thing but may not do this with it: 403.
    Forbidden,
    /// The thing does not exist, or the user may not know that it does: 404.
    NotFound,
    /// The path exists but not with this method: 405.
    MethodNotAllowed,
    /// The request did not come in time: its body stopped coming, or fell behind: 408.
    RequestTimeout,
    /// The request is fine but the state is against it: 409.
    Conflict,
    /// A condition the request set on what it asks for does not hold: 412.
    PreconditionFailed,
    /// The request body is larger than allowed: 413.
    PayloadTooLarge,
    /// The range the request asks for is not in what it asks for: 416.
    RangeNotSatisfiable,
    /// The request is well-formed, but the uploaded entity cannot be processed: 422.
    UnprocessableEntity,
    /// Too many attempts; try again later: 429.
    RateLimited,
    /// A TUS `PATCH` body did not match its `Upload-Checksum` header: 460.
    ChecksumMismatch,
    /// The server's own fault: 500. The cause is logged and not sent to the client.
    Internal,
    /// The server cannot serve for now, through no fault of the request's: 503.
    ServiceUnavailable,
    /// The organization's logical storage quota is full: 507.
    InsufficientStorage,
}

impl ErrorKind {
    /// The HTTP status of this kind of error.
    pub fn status(self) -> u16 {
        match self {
            Self::BadRequest => 400,
            Self::Unauthorized => 401,
            Self::Forbidden => 403,
            Self::NotFound => 404,
            Self::MethodNotAllowed => 405,
            Self::RequestTimeout => 408,
            Self::Conflict => 409,
            Self::PreconditionFailed => 412,
            Self::PayloadTooLarge => 413,
            Self::RangeNotSatisfiable => 416,
            Self::UnprocessableEntity => 422,
            Self::RateLimited => 429,
            Self::ChecksumMismatch => 460,
            Self::Internal => 500,
            Self::ServiceUnavailable => 503,
            Self::InsufficientStorage => 507,
        }
    }

    /// Every kind, in the order of the statuses.
    pub const ALL: [Self; 16] = [
        Self::BadRequest,
        Self::Unauthorized,
        Self::Forbidden,
        Self::NotFound,
        Self::MethodNotAllowed,
        Self::RequestTimeout,
        Self::Conflict,
        Self::PreconditionFailed,
        Self::PayloadTooLarge,
        Self::RangeNotSatisfiable,
        Self::UnprocessableEntity,
        Self::RateLimited,
        Self::ChecksumMismatch,
        Self::Internal,
        Self::ServiceUnavailable,
        Self::InsufficientStorage,
    ];

    /// The kind of error a status is of; `None` for a status the API does not answer
    /// with.
    pub fn of_status(status: u16) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.status() == status)
    }

    /// The name of the problem an error of this kind is when it has no reason: the
    /// last part of its `type`.
    pub fn name(self) -> &'static str {
        match self {
            Self::BadRequest => "bad-request",
            Self::Unauthorized => "unauthorized",
            Self::Forbidden => "forbidden",
            Self::NotFound => "not-found",
            Self::MethodNotAllowed => "method-not-allowed",
            Self::RequestTimeout => "request-timeout",
            Self::Conflict => "conflict",
            Self::PreconditionFailed => "precondition-failed",
            Self::PayloadTooLarge => "payload-too-large",
            Self::RangeNotSatisfiable => "range-not-satisfiable",
            Self::UnprocessableEntity => "unprocessable-entity",
            Self::RateLimited => "rate-limited",
            Self::ChecksumMismatch => "checksum-mismatch",
            Self::Internal => "internal",
            Self::ServiceUnavailable => "service-unavailable",
            Self::InsufficientStorage => "insufficient-storage",
        }
    }

    /// The `title` of that problem.
    pub fn title(self) -> &'static str {
        match self {
            Self::BadRequest => "Bad request",
            Self::Unauthorized => "No valid session",
            Self::Forbidden => "Forbidden",
            Self::NotFound => "Not found",
            Self::MethodNotAllowed => "Method not allowed",
            Self::RequestTimeout => "Request timeout",
            Self::Conflict => "Conflict",
            Self::PreconditionFailed => "Precondition failed",
            Self::PayloadTooLarge => "Payload too large",
            Self::RangeNotSatisfiable => "Range not satisfiable",
            Self::UnprocessableEntity => "Unprocessable entity",
            Self::RateLimited => "Too many requests",
            Self::ChecksumMismatch => "Checksum mismatch",
            Self::Internal => "Internal server error",
            Self::ServiceUnavailable => "Service unavailable",
            Self::InsufficientStorage => "Insufficient storage",
        }
    }
}
