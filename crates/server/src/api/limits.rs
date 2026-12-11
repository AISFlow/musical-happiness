//! Limits on the size of request bodies.
//!
//! A body over the limit is refused with 413, the limit and the reason
//! `request_too_large`, before any handler runs and without being kept in memory. A body
//! of an account's, to a route that takes a session, takes a permit as what it has sent
//! passes 64 KiB, and must keep a pace below that line and past it
//! ([`large_bodies`](super::large_bodies)).

use std::sync::Arc;
use std::time::Duration;

use axum::body::{Body, BodyDataStream, HttpBody as _};
use axum::extract::{Request, State};
use axum::http::header::{CONNECTION, CONTENT_LENGTH, EXPECT};
use axum::http::{Extensions, HeaderMap, HeaderValue, Version};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use bytes::{Bytes, BytesMut};
use futures_util::StreamExt as _;

use super::ClientGone;
use super::large_bodies::{AccountBody, Cut, LargeBodies};
use super::session::{claims_session, session_of};
use crate::app::App;
use crate::auth::api_token;
use crate::client_address::ClientAddress;
use crate::error::{AppError, Reason};
use crate::http_credentials::bearer_token;

/// The largest body of a request to a route that needs no session: the login and the
/// registration. Anyone can send these, so they get no more room than they need; the
/// largest measured was 115 bytes.
pub(crate) const UNAUTHENTICATED_BODY_LIMIT: BodyLimit = BodyLimit(64 * 1024);

/// The largest text message a websocket connection may send: the commands are a few
/// hundred bytes of JSON.
pub(crate) const WEBSOCKET_MESSAGE_LIMIT: usize = 64 * 1024;

/// How much of a refused body is read and thrown away, before the refusal is sent or,
/// for a refusal of the large bodies' bound, behind it ([`Refused`]).
///
/// A client that is still sending its body when the answer comes, and finds the
/// connection closed under it, may never read the answer: in the tests one request in
/// nine over the JSON limit ended in a broken pipe instead of a 413. So the rest of the
/// body is taken off the wire, without keeping it, up to this much and for at most
/// [`DISCARD_TIMEOUT`]. What is longer or slower is cut off.
const DISCARD_LIMIT: u64 = 16 * 1024 * 1024;

/// How long a refused body is read for before the refusal is sent regardless.
pub(crate) const DISCARD_TIMEOUT: Duration = Duration::from_secs(5);

/// The largest request body, in bytes, that the routes behind [`limit_request_body`]
/// read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct BodyLimit(pub(crate) u64);

/// The limit of the routes that take a session, with what it takes to tell whether a
/// request has one, and the permits its large bodies take.
#[derive(Clone)]
pub(crate) struct SessionBodyLimit {
    pub(crate) app: App,
    pub(crate) limit: BodyLimit,
    pub(crate) large_bodies: Arc<LargeBodies>,
}

impl SessionBodyLimit {
    /// The limit of `app`'s configuration, with the permits of its large bodies.
    pub(crate) fn new(app: &App) -> Self {
        Self {
            app: app.clone(),
            limit: BodyLimit(app.config().max_request_bytes),
            large_bodies: Arc::new(LargeBodies::new(app.config().large_bodies)),
        }
    }
}

/// [`limit_request_body`] for the routes that take a session: the room beyond that of
/// the routes without one is for requests of a session only.
///
/// A request whose body is, or may be, larger than the small limit is asked for its
/// session before the body is read, or for its personal API token: a token that
/// writes has the room of a session, one that reads only the small limit. A token that
/// is no session's (or no token's) is answered as the route would answer it (401), with
/// nothing of the body kept: a made-up token does not buy the larger allowance.
/// Smaller requests are not looked up here; the route does that.
///
/// A body that then passes the small limit takes a permit of its account's as it does:
/// the session's user, or the token's ([`large_bodies`](super::large_bodies)).
pub(crate) async fn limit_session_request_body(
    State(SessionBodyLimit {
        app,
        limit,
        large_bodies,
    }): State<SessionBodyLimit>,
    request: Request,
    next: Next,
) -> Response {
    // A request that claims no session gets the room of the routes that need none: the
    // body is read before anyone looks at who sends it, and "anyone" should not be able
    // to make the server hold more than that. One that sends no more needs no more.
    let small = BodyLimit(limit.0.min(UNAUTHENTICATED_BODY_LIMIT.0));
    let largest = declared_length(&request).or_else(|| request.body().size_hint().upper());
    let claims = claims_session(&app, request.headers());
    if !claims || largest.is_some_and(|length| length <= small.0) {
        return limit_request_body(State(small), request, next).await;
    }
    let account = match room_of(&app, request.headers(), request.extensions()).await {
        Ok(Room::Large(account)) => account,
        Ok(Room::Small) => return limit_request_body(State(small), request, next).await,
        Err(error) => {
            let (parts, body) = request.into_parts();
            if !waits_to_send(&parts.headers) {
                discard(body.into_data_stream(), 0).await;
            }
            return error.into_response();
        }
    };
    limit_account_body(
        AccountBody::new(large_bodies, account),
        limit,
        request,
        next,
    )
    .await
}

/// [`limit_request_body`] for a request of an account that may send a body up to
/// `limit`: one that passes [`UNAUTHENTICATED_BODY_LIMIT`] takes the account's permit as
/// it does, and holds it until the handler has answered
/// ([`large_bodies`](super::large_bodies)).
pub(super) async fn limit_account_body(
    mut large: AccountBody,
    BodyLimit(limit): BodyLimit,
    request: Request,
    next: Next,
) -> Response {
    let (parts, body) = request.into_parts();
    if let Some(gone) = parts.extensions.get::<ClientGone>() {
        large.watch(gone);
    }
    match read_body(&parts.headers, body, limit, Some(&mut large)).await {
        Ok(read) => {
            let answer = next.run(Request::from_parts(parts, Body::from(read))).await;
            drop(large);
            answer
        }
        Err(refused) => refused.answer(parts.version),
    }
}

/// How large a body whoever sends a request may send to the routes that take a session.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Room {
    /// A session, or a personal API token that writes: up to the limit, by the account
    /// of this user's identifier.
    Large(String),
    /// A token that reads only: no more than a request without a session.
    Small,
}

/// The room of a request that claims a session: of its personal API token if it sends
/// one in its `Authorization` header, else of its session.
///
/// # Errors
///
/// Returns what the route would answer for a credential that stands for nobody.
async fn room_of(
    app: &App,
    headers: &HeaderMap,
    extensions: &Extensions,
) -> Result<Room, AppError> {
    if let Some(token) = bearer_token(headers)
        && api_token::is_api_token(token)
    {
        let address = extensions
            .get::<ClientAddress>()
            .and_then(|ClientAddress(address)| *address);
        return Ok(match app.token_writer(token, address).await? {
            Some(user_id) => Room::Large(user_id),
            None => Room::Small,
        });
    }
    if let Some(token) = bearer_token(headers)
        && token.starts_with(fvoci_model::dav::DAV_TOKEN_PREFIX)
    {
        let address = extensions
            .get::<ClientAddress>()
            .and_then(|ClientAddress(address)| *address);
        let verified = app
            .verify_dav_token(token, fvoci_model::dav::DavTokenScope::LibrarySync, address)
            .await?;
        return Ok(Room::Large(verified.user_id));
    }
    let session = session_of(app, headers, extensions).await?;
    Ok(Room::Large(session.user_id))
}

/// The length declared by `Content-Length`, if present and valid.
fn declared_header_length(headers: &HeaderMap) -> Option<u64> {
    headers
        .get(CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<u64>().ok())
}

/// The length a request declares for its body, if it does.
fn declared_length(request: &Request) -> Option<u64> {
    declared_header_length(request.headers())
}

/// Streams a request body into memory up to `limit` bytes, returning `413`
/// (`request_too_large`) without allocating beyond `limit` when exceeded.
pub(crate) async fn read_bounded_body(
    headers: &HeaderMap,
    body: Body,
    limit: u64,
) -> Result<Vec<u8>, AppError> {
    let declared = declared_header_length(headers);
    let mut stream = body.into_data_stream();
    if declared.is_some_and(|length| length > limit) {
        if !waits_to_send(headers) {
            discard(stream, 0).await;
        }
        return Err(too_large(limit));
    }
    let capacity = usize::try_from(declared.unwrap_or(0).min(limit)).unwrap_or(0);
    let mut read = Vec::with_capacity(capacity);
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|error| {
            tracing::debug!(%error, "a request body could not be read");
            AppError::bad_request("the request body could not be read")
        })?;
        if byte_count(read.len()).saturating_add(byte_count(chunk.len())) > limit {
            drop(read);
            discard(stream, byte_count(chunk.len())).await;
            return Err(too_large(limit));
        }
        read.extend_from_slice(&chunk);
    }
    Ok(read)
}

/// Reads the request body up to the limit and hands the request on with it, or answers
/// 413 with the limit.
///
/// A body that declares more than the limit is refused without any of it being kept.
/// One that declares nothing, or less than it sends, is refused as soon as it passes the
/// limit.
pub(crate) async fn limit_request_body(
    State(BodyLimit(limit)): State<BodyLimit>,
    request: Request,
    next: Next,
) -> Response {
    let (parts, body) = request.into_parts();
    match read_body(&parts.headers, body, limit, None).await {
        Ok(read) => next.run(Request::from_parts(parts, Body::from(read))).await,
        Err(refused) => refused.answer(parts.version),
    }
}

/// A body refused while it was read, and whether the answer goes before what is left of
/// it.
///
/// A refusal for its size comes after the rest is read and thrown away ([`discard`]).
/// One of the large bodies' bound (429, 408) comes once 64 KiB have passed, while the
/// client may have megabytes still to send: read first, the rest could outlast
/// [`DISCARD_TIMEOUT`], and the connection would then close with what is unread, which
/// the client can get as a reset in place of the answer. So that answer goes at once.
/// On HTTP/1 it closes the connection after it (`Connection: close`), while what is left
/// is read and thrown away behind it, within the same bound, so that the client reads
/// the answer while it still sends.
struct Refused {
    error: AppError,
    /// Whether the answer goes first, and the connection closes after it.
    at_once: bool,
}

impl From<AppError> for Refused {
    fn from(error: AppError) -> Self {
        Self {
            error,
            at_once: false,
        }
    }
}

impl Refused {
    /// The answer to a request of `version`. HTTP/2 closes a stream, not the connection,
    /// and refuses a `Connection` header.
    fn answer(self, version: Version) -> Response {
        let mut response = self.error.into_response();
        if self.at_once && version < Version::HTTP_2 {
            response
                .headers_mut()
                .insert(CONNECTION, HeaderValue::from_static("close"));
        }
        response
    }
}

/// Reads a request body of at most `limit` bytes. Where `large` is given, the body must
/// keep its pace until it has arrived whole, and takes its permit as it passes
/// [`UNAUTHENTICATED_BODY_LIMIT`] ([`large_bodies`](super::large_bodies)).
///
/// # Errors
///
/// Returns 413 (`request_too_large`) for a body over the limit, 429
/// (`large_bodies_busy`) where no permit is free, 408 (`request_too_slow`) for a body
/// that fell behind its pace, and 400 for a body that cannot be read or whose client is
/// gone. What is left of a body refused for its size, a permit or its pace is read and
/// thrown away ([`discard`]), unless the client waits to send it, and without its
/// permit: first for its size, behind the answer for a permit or its pace ([`Refused`]).
async fn read_body(
    headers: &HeaderMap,
    body: Body,
    limit: u64,
    mut large: Option<&mut AccountBody>,
) -> Result<Bytes, Refused> {
    let declared = declared_header_length(headers);
    let mut stream = body.into_data_stream();
    if declared.is_some_and(|length| length > limit) {
        if !waits_to_send(headers) {
            discard(stream, 0).await;
        }
        return Err(too_large(limit).into());
    }
    // A length a body declares buys it no memory before it has sent that much: no more
    // than a small body's until it passes the small limit (and takes its permit).
    let small = UNAUTHENTICATED_BODY_LIMIT.0;
    let room = |length: u64| usize::try_from(length.min(limit)).unwrap_or(0);
    let mut read = BytesMut::with_capacity(room(declared.unwrap_or(0).min(small)));
    let (refused, discarded, at_once) = loop {
        let next = match large.as_deref_mut() {
            Some(large) => large.wait_for(stream.next()).await,
            None => Ok(stream.next().await),
        };
        let chunk = match next {
            Ok(Some(chunk)) => chunk.map_err(|error| {
                tracing::debug!(%error, "a request body could not be read");
                AppError::bad_request("the request body could not be read")
            })?,
            Ok(None) => {
                if let Some(large) = large.as_deref_mut() {
                    large.arrived();
                }
                return Ok(read.freeze());
            }
            Err(Cut::Slow) => break (AppError::from(Cut::Slow), 0, true),
            Err(cut @ Cut::Gone) => return Err(AppError::from(cut).into()),
        };
        let length = byte_count(read.len()).saturating_add(byte_count(chunk.len()));
        let refused = match large.as_deref_mut() {
            _ if length > limit => Some((too_large(limit), false)),
            Some(large) => large.read_up_to(length).err().map(|busy| (busy, true)),
            None => None,
        };
        if let Some((error, at_once)) = refused {
            break (error, byte_count(chunk.len()), at_once);
        }
        if let Some(declared) = declared.filter(|_| length > small) {
            read.reserve(room(declared).saturating_sub(read.len()));
        }
        read.extend_from_slice(&chunk);
    };
    if let Some(large) = large {
        large.give_back();
    }
    drop(read);
    if at_once {
        tokio::spawn(discard(stream, discarded));
    } else {
        discard(stream, discarded).await;
    }
    Err(Refused {
        error: refused,
        at_once,
    })
}

/// The refusal of a body of more than `limit` bytes.
fn too_large(limit: u64) -> AppError {
    AppError::payload_too_large(limit).with_reason(Reason::RequestTooLarge)
}

/// A length in memory as a number of bytes of a body. A `usize` fits everywhere this
/// server runs; where it would not, the length counts as more than any limit.
fn byte_count(length: usize) -> u64 {
    u64::try_from(length).unwrap_or(u64::MAX)
}

/// Whether the client waits for `100 Continue` before it sends the body (RFC 9110
/// §10.1.1): it has sent nothing yet, and reading the body would invite it to, so a
/// refusal is answered at once, without [`discard`].
pub(crate) fn waits_to_send(headers: &HeaderMap) -> bool {
    headers
        .get(EXPECT)
        .is_some_and(|value| value.as_bytes().eq_ignore_ascii_case(b"100-continue"))
}

/// What is left of a refused request, read piece by piece to be thrown away.
pub(crate) trait Leftover {
    /// Reads the next piece and says how many bytes it held, reading not much more than
    /// `allowance` of it; `None` at the end of the request, or where it cannot be read.
    async fn next_piece(&mut self, allowance: u64) -> Option<u64>;
}

impl Leftover for BodyDataStream {
    async fn next_piece(&mut self, _allowance: u64) -> Option<u64> {
        match self.next().await {
            Some(Ok(chunk)) => Some(byte_count(chunk.len())),
            Some(Err(_)) | None => None,
        }
    }
}

/// Reads what is left of a refused request and throws it away, so that the client can
/// finish sending and read the refusal: up to [`DISCARD_LIMIT`] past the `discarded`
/// bytes thrown away already, and for at most [`DISCARD_TIMEOUT`]. What was read and
/// kept before the request passed its limit does not count, so up to the limit plus
/// [`DISCARD_LIMIT`] is read of one request.
pub(crate) async fn discard(mut leftover: impl Leftover, mut discarded: u64) {
    let reading = async {
        while discarded <= DISCARD_LIMIT {
            match leftover.next_piece(DISCARD_LIMIT - discarded).await {
                Some(length) => discarded = discarded.saturating_add(length),
                None => break,
            }
        }
    };
    // Whether the request ended, was too long or too slow makes no difference to the
    // answer.
    let _ = tokio::time::timeout(DISCARD_TIMEOUT, reading).await;
}

#[cfg(test)]
mod tests;
