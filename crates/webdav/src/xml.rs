//! The XML of WebDAV: request bodies read namespace-exact by one bounded reader, and the
//! bodies of answers written with `quick-xml`'s writer. No text of XML is searched or
//! taken apart by any other means.

mod live;
mod name;
mod read;
mod request;
mod response;
mod scope;
mod value;
mod write;

pub use live::{ActiveLock, HttpTime, LiveName, LiveProperty, LockScope, ResourceKind, TimeError};
pub use name::PropertyName;
pub use request::{
    LockInfo, LockRequest, Mkcol, MkcolType, PropertyChange, PropertyUpdate, Propfind,
};
pub use response::{
    MultiStatus, MultiStatusTooLarge, Precondition, Prop, PropResult, Status, lock_response,
    mkcol_response,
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
/// buffer it is written in doubles as it grows, so writing up to it takes as much as
/// three times this for a moment.
pub const MAX_MULTISTATUS_BYTES: usize = 256 * MAX_BODY_BYTES;

/// The most bytes of one dead property as the store keeps it: [`Property::as_xml`],
/// the property's element included. A lock's owner is held to the same.
pub const MAX_PROPERTY_BYTES: usize = 16 * 1024;

/// Why a request body is refused.
#[derive(Debug, thiserror::Error)]
pub enum BodyError {
    /// Over [`MAX_BODY_BYTES`].
    #[error("the body is over {MAX_BODY_BYTES} bytes")]
    TooLarge,
    /// A document type declaration, the only place an entity is declared: none is read
    /// (RFC 4918 §20.6), so neither external entities nor nested internal ones are.
    #[error("the body declares a document type")]
    DocumentType,
    /// Values that would hold more than eight times [`MAX_BODY_BYTES`] once read: a
    /// few bytes of a body can make many (a long namespace URI or `xml:lang` that every
    /// property it applies to is stored with).
    #[error("the body would hold more than {MAX_HELD_BYTES} bytes once read")]
    TooMuchToHold,
    /// An element nested deeper than 32 levels, the root at 1.
    #[error("the body nests elements deeper than {MAX_DEPTH}")]
    TooDeep,
    /// What `quick-xml` refuses as it reads.
    #[error("the body is not XML")]
    Syntax(#[from] quick_xml::Error),
    /// What `quick-xml` reads but XML 1.0 with namespaces refuses.
    #[error("the body is not well-formed: {0}")]
    NotWellFormed(&'static str),
    /// A property, or the owner of a lock, whose stored form is over
    /// [`MAX_PROPERTY_BYTES`]. A `PROPPATCH` does not fail whole for one: its
    /// [`PropertyChange::TooLarge`] answers 507 for that property alone.
    #[error("the property {0} is over {MAX_PROPERTY_BYTES} bytes as stored")]
    PropertyTooLarge(PropertyName),
    /// Well-formed, but not what the method takes.
    #[error("the body is not what the method takes: {0}")]
    Invalid(&'static str),
}

impl BodyError {
    /// The status to answer the request with.
    pub fn status(&self) -> Status {
        match self {
            BodyError::TooLarge | BodyError::TooMuchToHold => Status::PayloadTooLarge,
            BodyError::PropertyTooLarge(_) => Status::InsufficientStorage,
            BodyError::DocumentType => Status::Forbidden,
            BodyError::TooDeep
            | BodyError::Syntax(_)
            | BodyError::NotWellFormed(_)
            | BodyError::Invalid(_) => Status::BadRequest,
        }
    }

    /// The `<D:error>` body that goes with [`status`](Self::status), if any: RFC 4918
    /// §16's `no-external-entities` for a document type, which may declare one.
    pub fn precondition(&self) -> Option<Precondition> {
        match self {
            BodyError::DocumentType => Some(Precondition::NoExternalEntities),
            BodyError::TooLarge
            | BodyError::TooMuchToHold
            | BodyError::PropertyTooLarge(_)
            | BodyError::TooDeep
            | BodyError::Syntax(_)
            | BodyError::NotWellFormed(_)
            | BodyError::Invalid(_) => None,
        }
    }
}

#[cfg(test)]
mod tests;
