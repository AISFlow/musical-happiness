//! Why a request body is refused: one variant for each cause, and the status each is
//! answered with.

use super::{
    MAX_BODY_BYTES, MAX_DEPTH, MAX_HELD_BYTES, MAX_PROPERTY_BYTES, Precondition, PropertyName,
    Status,
};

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
    NotWellFormed(#[from] Malformed),
    /// A property, or the owner of a lock, whose stored form is over
    /// [`MAX_PROPERTY_BYTES`]. A `PROPPATCH` does not fail whole for one: its
    /// [`PropertyChange::TooLarge`](crate::PropertyChange::TooLarge) answers 507 for
    /// that property alone.
    #[error("the property {0} is over {MAX_PROPERTY_BYTES} bytes as stored")]
    PropertyTooLarge(PropertyName),
    /// Well-formed, but not what the method takes.
    #[error("the body is not what the method takes: {0}")]
    Invalid(#[from] Unexpected),
    /// A well-formed extended `MKCOL` body whose root is in a foreign (non-`DAV:`)
    /// namespace: a media format the server does not understand, 415 (RFC 5689 §3),
    /// whereas malformed XML or another `DAV:` root element is 400.
    #[error("the body of the MKCOL has a foreign root element")]
    NotMkcol,
}

impl BodyError {
    /// The status to answer the request with.
    pub fn status(&self) -> Status {
        match self {
            BodyError::TooLarge | BodyError::TooMuchToHold => Status::PayloadTooLarge,
            BodyError::PropertyTooLarge(_) => Status::InsufficientStorage,
            BodyError::DocumentType => Status::Forbidden,
            BodyError::NotMkcol => Status::UnsupportedMediaType,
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
            | BodyError::Invalid(_)
            | BodyError::NotMkcol => None,
        }
    }
}

/// What XML 1.0 and Namespaces in XML refuse that `quick-xml` reads: why a body is
/// [`BodyError::NotWellFormed`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Malformed {
    /// No element at all.
    #[error("no root element")]
    NoRoot,
    /// An element after the root element closed.
    #[error("a second root element")]
    SecondRoot,
    /// Text, a reference or a CDATA section before or after the root element.
    #[error("text outside the root element")]
    TextOutsideRoot,
    /// The body ends inside an element.
    #[error("an element that is not closed")]
    Unclosed,
    /// An XML declaration that is not the first thing in the body.
    #[error("an XML declaration after the start")]
    LateDeclaration,
    /// An XML declaration against its grammar: `version`, then `encoding` and
    /// `standalone` if they are there, each once, `standalone` `yes` or `no`.
    #[error("an XML declaration against its grammar")]
    Declaration,
    /// A reference to an entity other than the five XML predefines.
    #[error("an entity that is not declared")]
    UndeclaredEntity,
    /// A character XML 1.0 does not allow, written or referenced.
    #[error("a character XML does not allow")]
    Character,
    /// A name, its prefix or its local part, that is not a name of XML (an `NCName`).
    #[error("a name that is not a name of XML")]
    Name,
    /// An attribute given twice on an element, by name as written or as resolved.
    #[error("an attribute given twice")]
    AttributeTwice,
    /// A prefix with no declaration in scope.
    #[error("a prefix that is not declared")]
    UndeclaredPrefix,
    /// A prefix declared to the empty namespace name (`xmlns:p=""`).
    #[error("a prefix declared to no namespace")]
    PrefixToNoNamespace,
    /// A declaration Namespaces in XML reserves: `xml` to another namespace,
    /// `xmlns` at all, or either namespace to another prefix.
    #[error("a namespace declared against its rules")]
    ReservedNamespace,
}

/// What a well-formed body may not hold for its method: why it is
/// [`BodyError::Invalid`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Unexpected {
    /// An XML declaration of a version other than 1.0.
    #[error("an XML version other than 1.0")]
    XmlVersion,
    /// An XML declaration of an encoding other than UTF-8.
    #[error("an encoding other than UTF-8")]
    Encoding,
    /// A root element other than the method's: `DAV:propfind`, `DAV:propertyupdate`,
    /// `DAV:lockinfo`, or another `DAV:` root for `MKCOL` (a foreign-namespace `MKCOL`
    /// root is [`BodyError::NotMkcol`]).
    #[error("a root element other than the method's")]
    Root,
    /// A `DAV:propfind` without `prop`, `propname` or `allprop`.
    #[error("a propfind without prop, propname or allprop")]
    NothingAsked,
    /// A `DAV:propfind` with two of `prop`, `propname` and `allprop`, or one twice.
    #[error("a propfind that asks twice")]
    AskedTwice,
    /// A `DAV:propfind` with two `include`s.
    #[error("a propfind with two includes")]
    TwoIncludes,
    /// A `DAV:propfind` with an `include` but no `allprop`.
    #[error("include without allprop")]
    IncludeWithoutAllprop,
    /// A `DAV:propertyupdate` or `DAV:mkcol` without a `set` or `remove`.
    #[error("a body without set or remove")]
    NoInstruction,
    /// A `DAV:remove` in a `DAV:mkcol`, which sets alone.
    #[error("a remove where only set is taken")]
    RemoveInMkcol,
    /// A `set` or `remove` without a `DAV:prop`.
    #[error("a set or remove without a prop")]
    NoProp,
    /// A `set` or `remove` with two `DAV:prop`s.
    #[error("a set or remove with two props")]
    TwoProps,
    /// A `DAV:lockinfo` without a `lockscope`.
    #[error("a lockinfo without a lockscope")]
    NoLockScope,
    /// A `DAV:lockinfo` with two `lockscope`s.
    #[error("a lockinfo with two lockscopes")]
    TwoLockScopes,
    /// A `DAV:lockscope` that is neither `exclusive` nor `shared`.
    #[error("a lockscope that is neither exclusive nor shared")]
    NoScope,
    /// A `DAV:lockscope` that is both `exclusive` and `shared`, or one twice.
    #[error("a lockscope with two scopes")]
    TwoScopes,
    /// A `DAV:lockinfo` without a `locktype`.
    #[error("a lockinfo without a locktype")]
    NoLockType,
    /// A `DAV:lockinfo` with two `locktype`s.
    #[error("a lockinfo with two locktypes")]
    TwoLockTypes,
    /// A `DAV:locktype` without `DAV:write` once: the only type there is.
    #[error("a lock type other than write")]
    NotWrite,
    /// A `DAV:lockinfo` with two `owner`s.
    #[error("a lockinfo with two owners")]
    TwoOwners,
}
