//! The descriptions of the problems of the statuses: an error without a reason.

use crate::error::ErrorKind;

/// What an error of `kind` without a reason means, and what a client can do about it.
pub(super) fn describe_kind(kind: ErrorKind) -> &'static str {
    match kind {
        ErrorKind::BadRequest => {
            "The request is malformed or asks for what cannot be: a body that is not the JSON \
             the operation takes, or a member, a parameter or a header with a value it cannot \
             have. Where the refusal is about something of the request, `errors` lists it; a \
             check of the request's shape lists everything it refuses at once."
        }
        ErrorKind::Unauthorized => {
            "The request has no session, or its session is over: sign in and send the request \
             again. The websocket endpoint answers so to a handshake that has no `Origin` \
             header and no bearer token. A shared board's link needs no session: what it does \
             not open is not found."
        }
        ErrorKind::Forbidden => {
            "The user can see what the request is about, but may not do this with it."
        }
        ErrorKind::NotFound => {
            "What the request is about does not exist, or the user may not know that it does: \
             the two are answered alike. A path that is no operation of the API is answered so \
             as well."
        }
        ErrorKind::MethodNotAllowed => {
            "The path exists, but not with this method. The `Allow` header lists the methods \
             it has."
        }
        ErrorKind::RequestTimeout => {
            "The request did not come in time, and nothing was done. The reason says how: \
             `request_too_slow` for a JSON body that paused for more than 5 seconds, did \
             not pass 64 KiB within 11 seconds, or once past 64 KiB fell behind 64 KiB a \
             second."
        }
        ErrorKind::Conflict => {
            "The request is fine, but the state of things is against it: what it would make is \
             there already, or what it changes has changed since it was read. Read again and \
             decide anew."
        }
        ErrorKind::PreconditionFailed => {
            "A condition the request sets in its headers does not hold. The download of a \
             file answers so to an `If-Match` that does not name the file's `ETag`, and, \
             without one, to an `If-Unmodified-Since` before the time of the answer."
        }
        ErrorKind::PayloadTooLarge => {
            "The body of the request, or what the request names, is larger than the server \
             takes. `limit` is the most it takes."
        }
        ErrorKind::RangeNotSatisfiable => {
            "The `Range` header of the request is no range of bytes, or the range is not in \
             the file. For a range that is not in the file, the `Content-Range` header of the \
             answer tells the file's length."
        }
        ErrorKind::UnprocessableEntity => {
            "The request is well-formed, but the uploaded file cannot be processed: for \
             example, an encrypted, unsupported, corrupt, or unsafe document sent to import \
             as a wiki page, or a spreadsheet sent to import as the cards of a board that \
             cannot be read or is past a bound."
        }
        ErrorKind::RateLimited => {
            "Too many attempts. `retryAfter`, and the `Retry-After` header, say how many \
             seconds to wait before trying again."
        }
        ErrorKind::ChecksumMismatch => {
            "The uploaded TUS PATCH body did not match its `Upload-Checksum` SHA-256 header."
        }
        ErrorKind::Internal => {
            "The server failed. The answer does not say how; `requestId` is the name of the \
             request in the server's log."
        }
        ErrorKind::ServiceUnavailable => {
            "The server cannot serve for now: what it depends on does not answer. The \
             readiness check (`GET /api/v1/ready`) answers so while the database or the \
             file storage cannot be used; `detail` names which."
        }
        ErrorKind::InsufficientStorage => {
            "The organization's logical storage quota is full (`limit`, in bytes)."
        }
    }
}
