//! The bodies of answers: `207 Multi-Status` with its `propstat`s (RFC 4918 §13–14),
//! `<D:error>` preconditions (§16, RFC 4331 §6, RFC 5689 §3.3), and the bodies of
//! extended `MKCOL` and of `LOCK`.

use super::live::{ActiveLock, LiveProperty};
use super::name::{DAV, PropertyName};
use super::value::{Prefixes, Property};
use super::write::{D, Xml};
use super::{MAX_LOCK_RESPONSE_BYTES, MAX_MULTISTATUS_BYTES, MAX_RESPONSE_BYTES, MAX_SHARED_LOCKS};
use crate::href::Href;

/// A status an answer or one of its parts carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Status {
    /// 200
    Ok,
    /// 400
    BadRequest,
    /// 403
    Forbidden,
    /// 404
    NotFound,
    /// 409
    Conflict,
    /// 412
    PreconditionFailed,
    /// 413
    PayloadTooLarge,
    /// 415
    UnsupportedMediaType,
    /// 423
    Locked,
    /// 424
    FailedDependency,
    /// 507
    InsufficientStorage,
}

impl Status {
    /// The code, for the route to answer with.
    pub fn code(self) -> u16 {
        match self {
            Status::Ok => 200,
            Status::BadRequest => 400,
            Status::Forbidden => 403,
            Status::NotFound => 404,
            Status::Conflict => 409,
            Status::PreconditionFailed => 412,
            Status::PayloadTooLarge => 413,
            Status::UnsupportedMediaType => 415,
            Status::Locked => 423,
            Status::FailedDependency => 424,
            Status::InsufficientStorage => 507,
        }
    }

    fn reason(self) -> &'static str {
        match self {
            Status::Ok => "OK",
            Status::BadRequest => "Bad Request",
            Status::Forbidden => "Forbidden",
            Status::NotFound => "Not Found",
            Status::Conflict => "Conflict",
            Status::PreconditionFailed => "Precondition Failed",
            Status::PayloadTooLarge => "Content Too Large",
            Status::UnsupportedMediaType => "Unsupported Media Type",
            Status::Locked => "Locked",
            Status::FailedDependency => "Failed Dependency",
            Status::InsufficientStorage => "Insufficient Storage",
        }
    }

    /// `HTTP/1.1 424 Failed Dependency`, as `<D:status>` writes it.
    fn line(self) -> String {
        format!("HTTP/1.1 {} {}", self.code(), self.reason())
    }
}

/// A precondition or postcondition a request failed, written in `<D:error>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Precondition {
    /// 409 of `UNLOCK`: the token is not of a lock on the request URI.
    LockTokenMatchesRequestUri,
    /// 423: the resource, locked, whose token was not submitted.
    LockTokenSubmitted(Href),
    /// 423 of `LOCK`: a lock is in the way, the root of which is named when it may be.
    NoConflictingLock(Option<Href>),
    /// 403: the body declared a document type ([`crate::BodyError::DocumentType`]).
    NoExternalEntities,
    /// 403 of `PROPFIND` with `Depth: infinity`.
    PropfindFiniteDepth,
    /// 403 for a property of `PROPPATCH` the server computes.
    CannotModifyProtectedProperty,
    /// 403 of extended `MKCOL` for a `DAV:resourcetype` the server does not make.
    ValidResourceType,
    /// 507: the quota of the collection would be exceeded (RFC 4331 §6).
    QuotaNotExceeded,
    /// 507: there is no room left, quota or not (RFC 4331 §6).
    SufficientDiskSpace,
}

impl Precondition {
    fn local(&self) -> &'static str {
        match self {
            Precondition::LockTokenMatchesRequestUri => "lock-token-matches-request-uri",
            Precondition::LockTokenSubmitted(_) => "lock-token-submitted",
            Precondition::NoConflictingLock(_) => "no-conflicting-lock",
            Precondition::NoExternalEntities => "no-external-entities",
            Precondition::PropfindFiniteDepth => "propfind-finite-depth",
            Precondition::CannotModifyProtectedProperty => "cannot-modify-protected-property",
            Precondition::ValidResourceType => "valid-resourcetype",
            Precondition::QuotaNotExceeded => "quota-not-exceeded",
            Precondition::SufficientDiskSpace => "sufficient-disk-space",
        }
    }

    /// The body of an answer that failed this condition: `<D:error>` and the condition.
    pub fn to_body(&self) -> Vec<u8> {
        let mut xml = Xml::document();
        xml.start(&format!("{D}:error"), &[(&format!("xmlns:{D}"), DAV)]);
        self.write_condition(&mut xml);
        xml.end(&format!("{D}:error"));
        xml.into_bytes()
    }

    fn write(&self, xml: &mut Xml) {
        let name = format!("{D}:error");
        xml.start(&name, &[]);
        self.write_condition(xml);
        xml.end(&name);
    }

    fn write_condition(&self, xml: &mut Xml) {
        let (Precondition::LockTokenSubmitted(href) | Precondition::NoConflictingLock(Some(href))) =
            self
        else {
            xml.dav_empty(self.local());
            return;
        };
        let name = format!("{D}:{}", self.local());
        xml.start(&name, &[]);
        xml.dav_text("href", href.as_str());
        xml.end(&name);
    }
}

/// A property in an answer.
#[derive(Debug, Clone, Copy)]
pub enum Prop<'a> {
    /// A live property with its value.
    Live(LiveProperty<'a>),
    /// A dead property with its value.
    Dead(&'a Property),
    /// The name alone: for `propname`, a property that is not there, and the outcome
    /// of a `PROPPATCH`.
    Name(&'a PropertyName),
}

impl Prop<'_> {
    /// Writes the property. A name alone is written with the prefix `names` gives its
    /// namespace, declared once on the element that holds the `propstat`s: a body that
    /// asks for thousands of names in one long namespace gets it back once. A value is
    /// written as the store keeps it, its namespaces declared on it.
    fn write(&self, xml: &mut Xml, names: &Prefixes<'_>) {
        match self {
            Prop::Live(live) => live.write(xml),
            Prop::Dead(property) => property.write(xml),
            Prop::Name(name) if name.namespace() == DAV => xml.dav_empty(name.local_name()),
            Prop::Name(name) => xml.empty(&names.qualified(name), &[]),
        }
    }
}

/// The prefixes `n0`, `n1`, … of the namespaces of the names alone in `results`.
fn names<'a>(results: &[PropResult<'a>]) -> Prefixes<'a> {
    let mut names = Prefixes::new("n");
    for result in results {
        if let Prop::Name(name) = result.prop
            && name.namespace() != DAV
        {
            names.add(name);
        }
    }
    names
}

/// The opening bytes of a streamed `207 Multi-Status` body: XML declaration and
/// `<D:multistatus xmlns:D="DAV:">`. Follow with chunks from
/// [`encode_properties_response`] and end with [`MULTISTATUS_CLOSE`].
pub const MULTISTATUS_OPEN: &[u8] =
    br#"<?xml version="1.0" encoding="utf-8"?><D:multistatus xmlns:D="DAV:">"#;

/// The closing bytes of a streamed `207 Multi-Status` body (`</D:multistatus>`).
pub const MULTISTATUS_CLOSE: &[u8] = b"</D:multistatus>";

/// A single `<D:response>` longer than [`MAX_RESPONSE_BYTES`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("a multi-status response entry would be longer than {MAX_RESPONSE_BYTES} bytes")]
pub struct ResponseTooLarge;

impl ResponseTooLarge {
    /// 507: the server cannot hold the response entry (RFC 4918 §11.5).
    pub fn status(self) -> Status {
        Status::InsufficientStorage
    }
}

/// Why a `LOCK` response (`DAV:lockdiscovery`) cannot be written within bounds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum LockResponseError {
    /// More than [`MAX_SHARED_LOCKS`] active locks on the resource.
    #[error("a resource may hold at most {MAX_SHARED_LOCKS} active locks")]
    TooManyLocks,
    /// Serialized `DAV:lockdiscovery` would exceed [`MAX_LOCK_RESPONSE_BYTES`].
    #[error("the lock response body would be longer than {MAX_LOCK_RESPONSE_BYTES} bytes")]
    TooLarge,
}

impl LockResponseError {
    /// 507: the server cannot represent the lock discovery body.
    pub fn status(self) -> Status {
        Status::InsufficientStorage
    }
}

/// Encodes one `<D:response>` chunk for a streamed `207 Multi-Status` (`PROPFIND`),
/// bounded to [`MAX_RESPONSE_BYTES`] so collection listings stream in O(1) memory.
///
/// # Errors
///
/// [`ResponseTooLarge`] if this single `<D:response>` exceeds [`MAX_RESPONSE_BYTES`].
pub fn encode_properties_response(
    href: &Href,
    results: &[PropResult<'_>],
) -> Result<Vec<u8>, ResponseTooLarge> {
    let mut xml = Xml::fragment_within(MAX_RESPONSE_BYTES);
    write_properties_response(&mut xml, href, results);
    if xml.is_full() {
        Err(ResponseTooLarge)
    } else {
        Ok(xml.into_bytes())
    }
}

/// A `207` longer than [`MAX_MULTISTATUS_BYTES`]: what one request asks of the store is
/// more than one answer holds. Answered as its [`status`](Self::status), 507, and the
/// body written is not sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("the multi-status body would be longer than {MAX_MULTISTATUS_BYTES} bytes")]
pub struct MultiStatusTooLarge;

impl MultiStatusTooLarge {
    /// 507: the server cannot hold the answer (RFC 4918 §11.5).
    pub fn status(self) -> Status {
        Status::InsufficientStorage
    }
}

/// What became of one property of a resource.
#[derive(Debug, Clone)]
pub struct PropResult<'a> {
    /// The property, with its value or by its name.
    pub prop: Prop<'a>,
    /// What became of it.
    pub status: Status,
    /// A condition the property failed, written in its `propstat`.
    pub error: Option<Precondition>,
}

/// A `207 Multi-Status` body being written, a `response` at a time (§13).
#[derive(Debug)]
pub struct MultiStatus {
    xml: Xml,
}

impl Default for MultiStatus {
    fn default() -> Self {
        MultiStatus::new()
    }
}

impl MultiStatus {
    /// A body with no response yet.
    pub fn new() -> MultiStatus {
        let mut xml = Xml::document_within(MAX_MULTISTATUS_BYTES);
        xml.start(&format!("{D}:multistatus"), &[(&format!("xmlns:{D}"), DAV)]);
        MultiStatus { xml }
    }

    /// The `response` of a resource's properties: one `propstat` for each status and
    /// error, in the order of their codes, each property in the order given. A
    /// resource with no result gets one empty `propstat` of 200 (`PROPFIND` of an empty
    /// `prop`).
    ///
    /// The namespaces of the names alone are declared once, on the `response`.
    ///
    /// # Errors
    ///
    /// [`MultiStatusTooLarge`] once the body is longer than [`MAX_MULTISTATUS_BYTES`].
    pub fn properties(
        &mut self,
        href: &Href,
        results: &[PropResult<'_>],
    ) -> Result<(), MultiStatusTooLarge> {
        write_properties_response(&mut self.xml, href, results);
        self.within_bound()
    }

    /// The `response` of a resource that has a status as a whole: a member that could
    /// not be deleted, copied, moved or locked (§9.6.1, §9.8.5, §9.10.6).
    ///
    /// # Errors
    ///
    /// [`MultiStatusTooLarge`] once the body is longer than [`MAX_MULTISTATUS_BYTES`].
    pub fn status(
        &mut self,
        href: &Href,
        status: Status,
        error: Option<&Precondition>,
    ) -> Result<(), MultiStatusTooLarge> {
        let name = format!("{D}:response");
        self.xml.start(&name, &[]);
        self.xml.dav_text("href", href.as_str());
        self.xml.dav_text("status", &status.line());
        if let Some(error) = error {
            error.write(&mut self.xml);
        }
        self.xml.end(&name);
        self.within_bound()
    }

    /// The body is written into memory that refuses what would take it past
    /// [`MAX_MULTISTATUS_BYTES`], as it is written: a `response` that would cross the
    /// bound stops there, not once it is done.
    fn within_bound(&self) -> Result<(), MultiStatusTooLarge> {
        if self.xml.is_full() {
            Err(MultiStatusTooLarge)
        } else {
            Ok(())
        }
    }

    /// The closed `207` body, or [`MultiStatusTooLarge`] if any write crossed
    /// [`MAX_MULTISTATUS_BYTES`]. Consumes `self` so a truncated `207` can never be
    /// retrieved or sent. The closing tag is reserved exactly so a body ending near
    /// the bound never doubles its buffer capacity.
    ///
    /// # Errors
    ///
    /// [`MultiStatusTooLarge`] if the writer hit its bound.
    pub fn finish(mut self) -> Result<Vec<u8>, MultiStatusTooLarge> {
        if self.xml.is_full() {
            return Err(MultiStatusTooLarge);
        }
        self.xml.end_root(&format!("{D}:multistatus"));
        Ok(self.xml.into_bytes())
    }
}

/// The body of an extended `MKCOL` that failed a property, or of one that succeeded
/// and says so for each (RFC 5689 §3, §5.2).
pub fn mkcol_response(results: &[PropResult<'_>]) -> Vec<u8> {
    let name = format!("{D}:mkcol-response");
    let names = names(results);
    let mut declarations = vec![(format!("xmlns:{D}"), DAV)];
    declarations.extend(names.declarations());
    let mut xml = Xml::document();
    xml.start(&name, &attributes(&declarations));
    write_propstats(&mut xml, results, &names);
    xml.end(&name);
    xml.into_bytes()
}

/// The body of a `LOCK` that took or refreshed a lock: `DAV:lockdiscovery` of the
/// resource, every lock on it (§9.10.1), written through a bounded sink.
///
/// # Errors
///
/// [`LockResponseError::TooManyLocks`] if `locks.len() > MAX_SHARED_LOCKS`, or
/// [`LockResponseError::TooLarge`] if the serialized body exceeds
/// [`MAX_LOCK_RESPONSE_BYTES`].
pub fn lock_response(locks: &[ActiveLock<'_>]) -> Result<Vec<u8>, LockResponseError> {
    if locks.len() > MAX_SHARED_LOCKS {
        return Err(LockResponseError::TooManyLocks);
    }
    let name = format!("{D}:prop");
    let mut xml = Xml::document_within(MAX_LOCK_RESPONSE_BYTES);
    xml.start(&name, &[(&format!("xmlns:{D}"), DAV)]);
    LiveProperty::LockDiscovery(locks).write(&mut xml);
    if xml.is_full() {
        return Err(LockResponseError::TooLarge);
    }
    xml.end_root(&name);
    Ok(xml.into_bytes())
}

fn write_properties_response(xml: &mut Xml, href: &Href, results: &[PropResult<'_>]) {
    let name = format!("{D}:response");
    let names = names(results);
    let declarations = names.declarations();
    xml.start(&name, &attributes(&declarations));
    xml.dav_text("href", href.as_str());
    write_propstats(xml, results, &names);
    xml.end(&name);
}

/// Declarations as the attributes of a start tag.
fn attributes<'d>(declarations: &'d [(String, &'d str)]) -> Vec<(&'d str, &'d str)> {
    (declarations.iter())
        .map(|(key, namespace)| (key.as_str(), *namespace))
        .collect()
}

/// The `propstat`s of `results`, grouped by status and error, each name alone written
/// with its prefix in `names`.
fn write_propstats(xml: &mut Xml, results: &[PropResult<'_>], names: &Prefixes<'_>) {
    let mut groups: Vec<(Status, Option<&Precondition>, Vec<&Prop<'_>>)> = Vec::new();
    for result in results {
        let key = (result.status, result.error.as_ref());
        match groups
            .iter_mut()
            .find(|(status, error, _)| (*status, *error) == key)
        {
            Some((_, _, props)) => props.push(&result.prop),
            None => groups.push((key.0, key.1, vec![&result.prop])),
        }
    }
    if groups.is_empty() {
        groups.push((Status::Ok, None, Vec::new()));
    }
    groups.sort_by_key(|(status, _, _)| *status);
    for (status, error, props) in groups {
        let propstat = format!("{D}:propstat");
        let prop = format!("{D}:prop");
        xml.start(&propstat, &[]);
        if props.is_empty() {
            xml.empty(&prop, &[]);
        } else {
            xml.start(&prop, &[]);
            for each in props {
                if xml.is_full() {
                    return;
                }
                each.write(xml, names);
            }
            xml.end(&prop);
        }
        xml.dav_text("status", &status.line());
        if let Some(error) = error {
            error.write(xml);
        }
        xml.end(&propstat);
    }
}

#[cfg(test)]
mod tests;
