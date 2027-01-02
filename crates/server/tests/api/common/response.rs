//! What a test server answered, and the checks of it.

use std::fmt::{self, Display};

use reqwest::{Method, StatusCode};
use serde::de::DeserializeOwned;
use serde_json::Value;

/// Between the path that was asked for and the one that a redirect led to, in
/// [`ApiResponse::path`]. No path of a URL has a blank in it.
pub(super) const LED_TO: &str = " -> ";

/// What the server answered.
#[derive(Clone, Debug)]
pub(crate) struct ApiResponse {
    /// The method the request was sent with.
    pub(crate) method: Method,
    /// The path the request was sent to, the server's base path first; and where the
    /// client followed a redirect, [`LED_TO`] and the path that answered.
    pub(crate) path: String,
    pub(crate) status: StatusCode,
    pub(crate) headers: reqwest::header::HeaderMap,
    pub(crate) body: Vec<u8>,
}

impl ApiResponse {
    /// What was asked, as a failed check names it: `GET /api/v1/users/me`. It is
    /// written out only where a check fails.
    fn asked(&self) -> impl Display {
        fmt::from_fn(|f| write!(f, "{} {}", self.method, self.path))
    }

    /// The path that answered: the one asked for, or the one a redirect led to.
    fn answered_at(&self) -> &str {
        let led = self.path.rsplit_once(LED_TO);
        led.map_or(&self.path, |(_, answered_at)| answered_at)
    }

    /// The values of the `Set-Cookie` headers of the answer.
    pub(crate) fn set_cookies(&self) -> Vec<&str> {
        self.headers
            .get_all(reqwest::header::SET_COOKIE)
            .iter()
            .filter_map(|value| value.to_str().ok())
            .collect()
    }

    /// The session token the answer sets in the session cookie, under either of its
    /// names; `None` if the answer sets none. The token is empty where the cookie is
    /// cleared.
    pub(crate) fn session_cookie(&self) -> Option<String> {
        self.set_cookies().into_iter().find_map(|cookie| {
            let (pair, _attributes) = cookie.split_once(';').unwrap_or((cookie, ""));
            let (name, value) = pair.split_once('=')?;
            matches!(name, "fvoci_session" | "__Host-fvoci_session").then(|| value.to_owned())
        })
    }

    /// The body as text.
    pub(crate) fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    /// The body decoded from JSON.
    #[track_caller]
    pub(crate) fn json<T: DeserializeOwned>(&self) -> T {
        serde_json::from_slice(&self.body).unwrap_or_else(|error| {
            panic!(
                "{}: the body is not the expected JSON ({error}): {}",
                self.asked(),
                self.text()
            )
        })
    }

    /// The body as loosely typed JSON, for checking the exact wire format.
    #[track_caller]
    pub(crate) fn value(&self) -> Value {
        self.json()
    }

    /// The answer without the two members that name the request (`instance`,
    /// `requestId`): the status and what is left of the body, `null` for a body that
    /// is no JSON. Two answers that are equal by it tell their asker the same.
    pub(crate) fn problem(&self) -> (StatusCode, Value) {
        let mut body: Value = serde_json::from_slice(&self.body).unwrap_or(Value::Null);
        if let Some(object) = body.as_object_mut() {
            object.remove("instance");
            object.remove("requestId");
        }
        (self.status, body)
    }

    /// The detail of an error answer: English text for developers.
    #[track_caller]
    pub(crate) fn error_message(&self) -> String {
        self.error_member("detail")
    }

    /// The type of an error answer, such as `/problems/not-found`.
    #[track_caller]
    pub(crate) fn problem_type(&self) -> String {
        self.error_member("type")
    }

    /// Where in the request the one thing is that an error answer refused: the JSON
    /// Pointer of a member of the body as it is, `parameter <name>` or `header <name>`.
    /// `None` if the answer has no `errors`.
    ///
    /// # Panics
    ///
    /// Panics if `errors` has more than one entry, or the entry not exactly one place.
    #[track_caller]
    pub(crate) fn refused_place(&self) -> Option<String> {
        let mut places = self.refused_places();
        assert!(
            places.len() <= 1,
            "{}: one thing is refused: {}",
            self.asked(),
            self.text()
        );
        places.pop()
    }

    /// As [`ApiResponse::refused_place`], for an answer that refuses something.
    #[track_caller]
    pub(crate) fn refused_at(&self) -> String {
        self.refused_place().unwrap_or_else(|| {
            panic!(
                "{}: the answer names nothing it refused: {}",
                self.asked(),
                self.text()
            )
        })
    }

    /// Where each thing is that an error answer refused, in the order of `errors`, as
    /// [`ApiResponse::refused_place`] writes it.
    #[track_caller]
    pub(crate) fn refused_places(&self) -> Vec<String> {
        let body = self.value();
        let Some(errors) = body.get("errors") else {
            return Vec::new();
        };
        let asked = self.asked();
        let errors = errors.as_array();
        let errors = errors.unwrap_or_else(|| panic!("{asked}: errors is a list: {body}"));
        assert!(
            !errors.is_empty(),
            "{asked}: errors is left out when it is empty"
        );
        errors
            .iter()
            .map(|entry| {
                let reason = entry["reason"].as_str().unwrap_or_default();
                assert!(
                    !reason.is_empty(),
                    "{asked}: an entry has its reason: {entry}"
                );
                assert!(
                    entry.get("detail").is_none(),
                    "{asked}: no prose detail: {entry}"
                );
                let places: Vec<String> = [
                    ("pointer", ""),
                    ("parameter", "parameter "),
                    ("header", "header "),
                ]
                .into_iter()
                .filter_map(|(member, prefix)| {
                    let place = entry.get(member)?.as_str();
                    let place =
                        place.unwrap_or_else(|| panic!("{asked}: a place is text: {entry}"));
                    Some(format!("{prefix}{place}"))
                })
                .collect();
                assert_eq!(
                    places.len(),
                    1,
                    "{asked}: an entry is in one place: {entry}"
                );
                places.into_iter().next().unwrap_or_default()
            })
            .collect()
    }

    /// The stable reason of an error answer, such as `last_admin`; empty if none.
    #[track_caller]
    pub(crate) fn error_reason(&self) -> String {
        self.error_member("reason")
    }

    /// Checks that the answer is the error with this status and this stable reason.
    #[track_caller]
    pub(crate) fn check_reason(&self, status: StatusCode, reason: &str) {
        self.check_status(status);
        let (asked, text) = (self.asked(), self.text());
        assert_eq!(self.error_reason(), reason, "{asked}: the reason: {text}");
    }

    #[track_caller]
    fn error_member(&self, member: &str) -> String {
        self.value()[member].as_str().unwrap_or_default().to_owned()
    }

    /// Checks that the answer is the error with this status and detail, in the one
    /// format of the API's errors ([`ApiResponse::check_problem`]).
    #[track_caller]
    pub(crate) fn check_error(&self, status: StatusCode, message: &str) {
        self.check_status(status);
        let body = self.check_problem();
        let asked = self.asked();
        assert_eq!(body["detail"], message, "{asked}: the detail: {body}");
    }

    /// Checks that the answer is a problem of RFC 9457 as the API sends it, and returns
    /// it: `application/problem+json`, the status repeated in the body, the `type` of
    /// the `reason` or else of the status, its title, and the identifier of the
    /// request, which `instance` and the response header repeat.
    #[track_caller]
    pub(crate) fn check_problem(&self) -> Value {
        let asked = self.asked();
        assert_eq!(
            self.header("content-type"),
            "application/problem+json",
            "{asked}: the content type of an error: {}",
            self.text()
        );
        let body = self.value();
        assert_eq!(
            body["status"],
            self.status.as_u16(),
            "{asked}: the status: {body}"
        );
        let of_status = match self.status.as_u16() {
            400 => "bad-request",
            401 => "unauthorized",
            403 => "forbidden",
            404 => "not-found",
            405 => "method-not-allowed",
            409 => "conflict",
            412 => "precondition-failed",
            413 => "payload-too-large",
            416 => "range-not-satisfiable",
            422 => "unprocessable-entity",
            429 => "rate-limited",
            460 => "checksum-mismatch",
            500 => "internal",
            503 => "service-unavailable",
            507 => "insufficient-storage",
            other => panic!("{asked}: status {other} is no error status of the API"),
        };
        let name = body.get("reason").map_or_else(
            || of_status.to_owned(),
            |r| r.as_str().expect("reason").replace('_', "-"),
        );
        let answered_at = self.answered_at();
        let base_path = ["/api/v1", "/problems"]
            .iter()
            .find_map(|marker| answered_at.find(marker))
            .map_or("", |at| &answered_at[..at]);
        assert_eq!(
            body["type"],
            format!("{base_path}/problems/{name}"),
            "{asked}: the type is of the reason, or else of the status: {body}"
        );
        let kind = fvoci_server::problems::find(&name);
        assert!(
            kind.is_some(),
            "{asked}: a kind of problem the server lists: {body}"
        );
        assert_eq!(
            body["title"],
            kind.map_or_default(|kind| kind.title),
            "{asked}: the title of the type: {body}"
        );
        assert!(body["detail"].is_string(), "{asked}: the detail: {body}");
        let request_id = body["requestId"].as_str().unwrap_or_default();
        assert!(
            !request_id.is_empty(),
            "{asked}: the request identifier: {body}"
        );
        assert_eq!(
            body["instance"],
            format!("urn:uuid:{request_id}"),
            "{asked}: the instance is the request: {body}"
        );
        assert_eq!(
            self.header("x-request-id"),
            request_id,
            "{asked}: the header repeats the identifier"
        );
        for old in ["error", "message", "field", "request_id", "retry_after"] {
            assert!(body.get(old).is_none(), "{asked}: no member {old}: {body}");
        }
        self.refused_places();
        body
    }

    /// Checks that the answer is the server error, which never says what went wrong.
    #[track_caller]
    pub(crate) fn check_internal_error(&self) {
        self.check_error(StatusCode::INTERNAL_SERVER_ERROR, "internal server error");
    }

    /// The value of a response header, or the empty string.
    pub(crate) fn header(&self, name: &str) -> String {
        self.headers
            .get(name)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
            .to_owned()
    }

    #[track_caller]
    pub(crate) fn check_status(&self, expected: StatusCode) {
        assert_eq!(
            self.status,
            expected,
            "{}: unexpected status; body: {}",
            self.asked(),
            self.text()
        );
        // Every error the API answers with is a problem, whatever the test is about.
        if expected.is_client_error() || expected.is_server_error() {
            self.check_problem();
        }
    }

    /// `CheckOK`.
    #[track_caller]
    pub(crate) fn check_ok(&self) {
        self.check_status(StatusCode::OK);
    }

    /// Checks for status 201, the answer of an operation that made something new.
    #[track_caller]
    pub(crate) fn check_created(&self) {
        self.check_status(StatusCode::CREATED);
    }

    /// Checks for status 204, the answer of an operation without a result, and for what
    /// belongs to it: no body, and no `Content-Type` for the body that is not there.
    #[track_caller]
    pub(crate) fn check_no_content(&self) {
        self.check_status(StatusCode::NO_CONTENT);
        assert!(
            self.body.is_empty(),
            "{}: a 204 has no body: {:?}",
            self.asked(),
            self.text()
        );
        assert!(
            !self.headers.contains_key(reqwest::header::CONTENT_TYPE),
            "{}: a 204 names no content type: {:?}",
            self.asked(),
            self.header("content-type")
        );
    }

    /// `CheckBadRequest`.
    #[track_caller]
    pub(crate) fn check_bad_request(&self) {
        self.check_status(StatusCode::BAD_REQUEST);
    }

    /// `CheckUnauthorized`.
    #[track_caller]
    pub(crate) fn check_unauthorized(&self) {
        self.check_status(StatusCode::UNAUTHORIZED);
    }

    /// `CheckForbidden`.
    #[track_caller]
    pub(crate) fn check_forbidden(&self) {
        self.check_status(StatusCode::FORBIDDEN);
    }

    /// `CheckNotFound`.
    #[track_caller]
    pub(crate) fn check_not_found(&self) {
        self.check_status(StatusCode::NOT_FOUND);
    }

    /// `CheckRequestEntityTooLarge`.
    #[track_caller]
    pub(crate) fn check_request_entity_too_large(&self) {
        self.check_status(StatusCode::PAYLOAD_TOO_LARGE);
    }

    /// `CheckNotImplemented`.
    #[track_caller]
    pub(crate) fn check_not_implemented(&self) {
        self.check_status(StatusCode::NOT_IMPLEMENTED);
    }

    /// Checks for status 200 and decodes the body.
    #[track_caller]
    pub(crate) fn ok_json<T: DeserializeOwned>(&self) -> T {
        self.check_ok();
        self.json()
    }

    /// Checks for status 201 and decodes the body: what the operation made.
    #[track_caller]
    pub(crate) fn created_json<T: DeserializeOwned>(&self) -> T {
        self.check_created();
        self.json()
    }
}
