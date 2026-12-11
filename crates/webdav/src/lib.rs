//! WebDAV as RFC 4918, RFC 4331 and RFC 5689 write it, without input or output.
//!
//! The server's `/dav/…` routes read a request through this crate and write their
//! answer with it; the store, the files and who may do what are theirs. Every item here
//! is one of those routes' calls:
//!
//! | Item | Where the server calls it |
//! |---|---|
//! | [`Method`], [`UnknownMethod`] | the `/dav/…` route parses the request method and dispatches; for a method it does not serve, and for `OPTIONS`, [`Method::ALL`] is `Allow` |
//! | [`Depth::for_method`] | `PROPFIND`, `COPY`, `MOVE`, `DELETE` and `LOCK`, once the target is found and its [`ResourceKind`] known |
//! | [`Overwrite::from_header`] | `COPY` and `MOVE` |
//! | [`Timeout`] | `LOCK`, new and refreshed |
//! | [`HeaderError`], [`Header`] | every header refused: [`HeaderError::status`] and [`HeaderError::precondition`] are the answer, [`Header`] names the header in it |
//! | [`LockToken`], [`StateToken`] | `LOCK` makes a token, `UNLOCK` reads `Lock-Token`, the store keeps [`LockToken::id`] |
//! | [`EntityTag`], [`EntityTagError`] | `ETag` of `GET`, `HEAD` and `PUT`, and `DAV:getetag`, made by [`EntityTag::strong`] from what the store keeps |
//! | [`IfHeader`], [`ResourceTag`], [`ResourceState`] | every method that changes something: the lock tokens it submits, then whether it holds, given the state of the request URI and of each tag the route resolves |
//! | [`Href`], [`HrefError`] | every `<D:href>` the server writes, and `Location`; an error is a name the store should not hold |
//! | [`DavSegment`], [`PathMode`], [`PathError`], [`parse_relative_path`] | percent-decoding, NFC canonicalization via [`fvoci_model::CleanFilename`], and Windows-projection refusal |
//! | [`Propfind`], [`PropertyUpdate`], [`LockRequest`], [`Mkcol`] | the bodies of `PROPFIND`, `PROPPATCH`, `LOCK` and extended `MKCOL` |
//! | [`PropertyChange`], [`LockInfo`], [`LockScope`], [`MkcolType`] | what those bodies hold, which the route applies |
//! | [`BodyError`], [`Malformed`], [`Unexpected`] | every body refused: [`BodyError::status`] and [`BodyError::precondition`] are the answer, 415 for a well-formed `MKCOL` body with a foreign (non-`DAV:`) root element; [`Malformed`] and [`Unexpected`] name each cause |
//! | [`PropertyName`] | the key the store keeps a dead property under ([`PropertyName::namespace`], [`PropertyName::local_name`]), and which names are live ([`PropertyName::live`]) |
//! | [`Property`] | a dead property, as `PROPPATCH` sets it, the store keeps it ([`Property::as_xml`], [`Property::from_xml`]) and `PROPFIND` gives it back; also the owner of a lock |
//! | [`MultiStatus`], [`encode_properties_response`], [`MULTISTATUS_OPEN`], [`MULTISTATUS_CLOSE`] | in-memory `207` for mutations and chunked per-response `207` streaming for `PROPFIND` |
//! | [`MultiStatusTooLarge`], [`ResponseTooLarge`], [`LockResponseError`] | response bounds ([`MAX_MULTISTATUS_BYTES`], [`MAX_RESPONSE_BYTES`], [`MAX_SHARED_LOCKS`], [`MAX_LOCK_RESPONSE_BYTES`]), each answering 507 |
//! | [`LiveProperty`], [`LiveName`], [`ActiveLock`], [`ResourceKind`] | the properties the server computes, RFC 4331's quota among them |
//! | [`HttpTime`], [`TimeError`] | `DAV:creationdate`, `DAV:getlastmodified` and `Last-Modified`, from the store's times |
//! | [`mkcol_response`], [`lock_response`] | the bodies of extended `MKCOL` and of `LOCK` |
//! | [`Precondition`], [`Status`] | `<D:error>` bodies, and the status of each error of this crate |
//! | [`MAX_BODY_BYTES`] | the most a route reads of a request body before it answers 413 |
//! | [`MAX_PROPERTY_BYTES`] | the bound of the store's column of dead properties and lock owners |
//!
//! Path segments pass through [`DavSegment`] (backed by [`fvoci_model::CleanFilename`])
//! for UTF-8 percent-decoding, NFC canonicalization and Windows-projection refusals;
//! [`Href`] writes RFC 3986 percent-encoded NFC paths.

mod condition;
mod header;
mod href;
mod method;
mod path;
mod token;
mod xml;

pub use condition::{IfHeader, ResourceState, ResourceTag};
pub use header::{Depth, Header, HeaderError, Overwrite, Timeout};
pub use href::{Href, HrefError};
pub use method::{Method, MethodAccess, UnknownMethod};
pub use path::{DavSegment, PathError, PathMode, parse_relative_path};
pub use token::{EntityTag, EntityTagError, LockToken, StateToken};
pub use xml::{
    ActiveLock, BodyError, HttpTime, LiveName, LiveProperty, LockInfo, LockRequest,
    LockResponseError, LockScope, MAX_BODY_BYTES, MAX_LOCK_RESPONSE_BYTES, MAX_MULTISTATUS_BYTES,
    MAX_PROPERTY_BYTES, MAX_RESPONSE_BYTES, MAX_SHARED_LOCKS, MULTISTATUS_CLOSE, MULTISTATUS_OPEN,
    Malformed, Mkcol, MkcolType, MultiStatus, MultiStatusTooLarge, Precondition, Prop, PropResult,
    Property, PropertyChange, PropertyName, PropertyUpdate, Propfind, ResourceKind,
    ResponseTooLarge, Status, TimeError, Unexpected, encode_properties_response, lock_response,
    mkcol_response,
};
