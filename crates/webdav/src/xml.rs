//! The XML of WebDAV: request bodies read namespace-exact by one bounded reader, and the
//! bodies of answers written with `quick-xml`'s writer. No text of XML is searched or
//! taken apart by any other means.

mod error;
mod live;
mod name;
mod read;
mod request;
mod response;
mod scope;
mod value;
mod write;

pub use error::{BodyError, Malformed, Unexpected};
pub use live::{ActiveLock, HttpTime, LiveName, LiveProperty, LockScope, ResourceKind, TimeError};
pub use name::PropertyName;
pub use request::{
    LockInfo, LockRequest, Mkcol, MkcolType, PropertyChange, PropertyUpdate, Propfind,
};
pub use response::{
    LockResponseError, MULTISTATUS_CLOSE, MULTISTATUS_OPEN, MultiStatus, MultiStatusTooLarge,
    Precondition, Prop, PropResult, ResponseTooLarge, Status, encode_properties_response,
    lock_response, mkcol_response,
};
pub use value::Property;

/// The most bytes of a request body that is read as XML. A route reads no more than
/// this of a body; a longer one is answered 413.
pub const MAX_BODY_BYTES: usize = 128 * 1024;

/// The deepest an element of a request body may stand, the root element at 1.
pub(crate) const MAX_DEPTH: usize = 32;

/// The most bytes the values read from one body may hold: its names, text, attribute
/// values, namespace declarations and stored dead properties together, each name
/// counted with the memory of its element. Eight bodies' worth: a body that holds
/// more is refused, however few bytes it was written in.
pub(crate) const MAX_HELD_BYTES: usize = 8 * MAX_BODY_BYTES;

/// The most bytes of one `207 Multi-Status` body: 256 request bodies' worth, 32 MiB.
/// A request is bounded and so is its answer, however many resources and names it
/// asks about; past this a [`MultiStatus`] gives [`MultiStatusTooLarge`], 507. The
/// bound holds as the body is written: the write that would cross it is refused, and
/// the buffer is never grown past it.
pub const MAX_MULTISTATUS_BYTES: usize = 256 * MAX_BODY_BYTES;

/// The most bytes of one dead property as the store keeps it: [`Property::as_xml`],
/// the property's element included. A lock's owner is held to the same.
pub const MAX_PROPERTY_BYTES: usize = 16 * 1024;

/// The most bytes of one streamed `<D:response>` chunk in a chunked `207 Multi-Status`
/// (`PROPFIND`). Sized to hold up to [`MAX_SHARED_LOCKS`] locks with full 16 KiB owners
/// plus dead properties, while keeping streaming memory strictly O(1) regardless of
/// collection size.
pub const MAX_RESPONSE_BYTES: usize = 2 * 1024 * 1024;

/// The most active shared locks a single resource may hold at once.
pub const MAX_SHARED_LOCKS: usize = 64;

/// The most bytes of a `LOCK` response (`<D:prop><D:lockdiscovery>…</D:lockdiscovery></D:prop>`).
pub const MAX_LOCK_RESPONSE_BYTES: usize = 2 * 1024 * 1024;

#[cfg(test)]
mod tests;
