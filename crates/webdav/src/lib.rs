//! WebDAV as RFC 4918, RFC 4331 and RFC 5689 write it, without input or output.
//!
//! The server's `/dav/…` routes read a request through this crate and write their
//! answer with it; the store, the files and who may do what are theirs. Every item here
//! is one of those routes' calls:
//!
//! | Item | Where the server calls it |
//! |---|---|
//! | [`Method`] | the `/dav/…` route parses the request method and dispatches; [`Method::ALL`] is `Allow` of `OPTIONS` and of a 405 |
//! | [`Depth::for_method`] | `PROPFIND`, `COPY`, `MOVE`, `DELETE` and `LOCK` |
//! | [`Overwrite::from_header`] | `COPY` and `MOVE` |
//! | [`Timeout`] | `LOCK`, new and refreshed |
//! | [`LockToken`], [`StateToken`] | `LOCK` makes a token, `UNLOCK` reads `Lock-Token`, the store keeps [`LockToken::id`] |
//! | [`EntityTag`] | `ETag` of `GET`, `HEAD` and `PUT`, and `DAV:getetag` |
//! | [`IfHeader`] | every method that changes something: the lock tokens it submits and whether it holds |
//! | [`Href`] | every `<D:href>` the server writes, and `Location` |
//! | [`Propfind`], [`PropertyUpdate`], [`LockRequest`], [`Mkcol`] | the bodies of `PROPFIND`, `PROPPATCH`, `LOCK` and extended `MKCOL` |
//! | [`Property`] | a dead property, as `PROPPATCH` sets it, the store keeps it ([`Property::as_xml`], [`Property::from_xml`]) and `PROPFIND` gives it back; also the owner of a lock |
//! | [`MultiStatus`], [`PropResult`], [`Prop`] | the `207` of `PROPFIND`, `PROPPATCH`, `DELETE`, `COPY`, `MOVE` and `LOCK` |
//! | [`LiveProperty`], [`LiveName`], [`ActiveLock`], [`HttpTime`] | the properties the server computes, RFC 4331's quota among them |
//! | [`mkcol_response`], [`lock_response`] | the bodies of extended `MKCOL` and of `LOCK` |
//! | [`Precondition`], [`Status`] | `<D:error>` bodies, and the status of each error of this crate |
//! | [`MAX_BODY_BYTES`] | the most a route reads of a request body before it answers 413 |
//! | [`MAX_PROPERTY_BYTES`] | the bound of the store's column of dead properties and lock owners |
//!
//! Names are not handled here: turning a request path or `Destination` into the names
//! of the store, and what a name may be, is the server's. [`Href`] only writes a path
//! whose names are already clean.

mod condition;
mod header;
mod href;
mod method;
mod token;
mod xml;

pub use condition::{IfHeader, ResourceState, ResourceTag};
pub use header::{Depth, Header, HeaderError, Overwrite, Timeout};
pub use href::{Href, HrefError};
pub use method::{Method, UnknownMethod};
pub use token::{EntityTag, EntityTagError, LockToken, StateToken};
pub use xml::{
    ActiveLock, BodyError, HttpTime, LiveName, LiveProperty, LockInfo, LockRequest, LockScope,
    MAX_BODY_BYTES, MAX_PROPERTY_BYTES, Mkcol, MkcolType, MultiStatus, Precondition, Prop,
    PropResult, Property, PropertyChange, PropertyName, PropertyUpdate, Propfind, ResourceKind,
    Status, TimeError, lock_response, mkcol_response,
};
