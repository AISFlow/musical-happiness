//! The request bodies of `PROPFIND`, `PROPPATCH`, `LOCK` and extended `MKCOL`
//! (RFC 4918 §14, RFC 5689 §5.1), read namespace-exact. An element of another namespace
//! or name than the method's is passed over where it stands (RFC 4918 §17).

use super::live::LockScope;
use super::name::{DAV, PropertyName};
use super::read::{Reader, Start};
use super::value::{Node, Property};
use super::{BodyError, MAX_PROPERTY_BYTES, Unexpected};

/// What a `PROPFIND` asks for (§9.1, §14.20).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Propfind {
    /// The dead properties and the live ones RFC 4918 defines, with `include`'s too.
    AllProp {
        /// The extra properties `include` names.
        include: Vec<PropertyName>,
    },
    /// The names of every property, without values.
    PropName,
    /// These properties, in this order.
    Prop(Vec<PropertyName>),
}

impl Propfind {
    /// Reads the body of a `PROPFIND`; an empty one asks for `allprop` (§9.1).
    ///
    /// # Errors
    ///
    /// A [`BodyError`]: [`BodyError::Invalid`] for a root other than `DAV:propfind`, or
    /// one without exactly one of `prop`, `propname` and `allprop`.
    pub fn parse(body: &[u8]) -> Result<Propfind, BodyError> {
        if body.is_empty() {
            return Ok(Propfind::AllProp {
                include: Vec::new(),
            });
        }
        let mut reader = Reader::new(body)?;
        expect_root(&mut reader, "propfind")?;
        let mut asked = None;
        let mut include = None;
        while let Some(child) = reader.child()? {
            let read = if child.name.is_dav("prop") {
                Propfind::Prop(names(&mut reader)?)
            } else if child.name.is_dav("propname") {
                reader.skip()?;
                Propfind::PropName
            } else if child.name.is_dav("allprop") {
                reader.skip()?;
                Propfind::AllProp {
                    include: Vec::new(),
                }
            } else if child.name.is_dav("include") {
                if include.replace(names(&mut reader)?).is_some() {
                    return Err(BodyError::Invalid(Unexpected::TwoIncludes));
                }
                continue;
            } else {
                reader.skip()?;
                continue;
            };
            if asked.replace(read).is_some() {
                return Err(BodyError::Invalid(Unexpected::AskedTwice));
            }
        }
        reader.finish()?;
        match (asked, include) {
            (Some(Propfind::AllProp { .. }), include) => Ok(Propfind::AllProp {
                include: include.unwrap_or_default(),
            }),
            (Some(asked), None) => Ok(asked),
            (Some(_), Some(_)) => Err(BodyError::Invalid(Unexpected::IncludeWithoutAllprop)),
            (None, _) => Err(BodyError::Invalid(Unexpected::NothingAsked)),
        }
    }
}

/// One instruction of a `PROPPATCH` or an extended `MKCOL`, in document order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PropertyChange {
    /// Set the property to the value it carries.
    Set(Property),
    /// Remove the property; removing one that is not there succeeds (§14.23).
    Remove(PropertyName),
    /// A set whose property is over [`MAX_PROPERTY_BYTES`](crate::MAX_PROPERTY_BYTES)
    /// as stored: it fails with 507, and so the whole request does.
    TooLarge(PropertyName),
}

impl PropertyChange {
    /// The name of the property it is about, as its answer lists it.
    pub fn name(&self) -> &PropertyName {
        match self {
            PropertyChange::Set(property) => property.name(),
            PropertyChange::Remove(name) | PropertyChange::TooLarge(name) => name,
        }
    }
}

/// The body of a `PROPPATCH` (§9.2, §14.19): sets and removes, applied in document
/// order, all or none.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PropertyUpdate {
    changes: Vec<PropertyChange>,
}

impl PropertyUpdate {
    /// Reads the body of a `PROPPATCH`.
    ///
    /// # Errors
    ///
    /// A [`BodyError`]: [`BodyError::Invalid`] for a root other than
    /// `DAV:propertyupdate` or one without a `set` or `remove`.
    pub fn parse(body: &[u8]) -> Result<PropertyUpdate, BodyError> {
        let mut reader = Reader::new(body)?;
        expect_root(&mut reader, "propertyupdate")?;
        let changes = instructions(&mut reader, Instructions::SetAndRemove)?;
        Ok(PropertyUpdate { changes })
    }

    /// The instructions in document order.
    pub fn changes(&self) -> &[PropertyChange] {
        &self.changes
    }
}

/// Whether an extended `MKCOL` makes a collection this server has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MkcolType {
    /// `DAV:resourcetype` is a plain collection, or the body does not set it.
    Collection,
    /// `DAV:resourcetype` asks for more than a collection (a calendar, an address
    /// book): 403 with `valid-resourcetype` for it (RFC 5689 §3.3), 424 for the rest.
    Unsupported,
}

/// The body of an extended `MKCOL` (RFC 5689): the properties of the new collection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mkcol {
    resource_type: MkcolType,
    changes: Vec<PropertyChange>,
}

impl Mkcol {
    /// Reads the body of an extended `MKCOL`. Whether a body is one (an XML media type)
    /// is the route's to tell first: any other body is 415.
    ///
    /// Reads the entire document for well-formedness before deciding 415, so an
    /// unclosed or malformed root always answers 400.
    ///
    /// # Errors
    ///
    /// A [`BodyError`]: [`BodyError::NotMkcol`] (415) for a well-formed document with
    /// a foreign (non-`DAV:`) root element; [`BodyError::Invalid`] (400) for another
    /// `DAV:` root, no `set`, or a `remove`.
    pub fn parse(body: &[u8]) -> Result<Mkcol, BodyError> {
        let mut reader = Reader::new(body)?;
        let root = reader.root()?;
        if !root.name.is_dav("mkcol") {
            reader.skip()?;
            reader.finish()?;
            return if root.name.namespace() == DAV {
                Err(BodyError::Invalid(Unexpected::Root))
            } else {
                Err(BodyError::NotMkcol)
            };
        }
        let changes = instructions(&mut reader, Instructions::SetOnly)?;
        let plain = changes.iter().all(|change| match change {
            PropertyChange::Set(property) if property.name().is_dav("resourcetype") => {
                is_plain_collection(property)
            }
            PropertyChange::Set(_) | PropertyChange::Remove(_) | PropertyChange::TooLarge(_) => {
                true
            }
        });
        let resource_type = if plain {
            MkcolType::Collection
        } else {
            MkcolType::Unsupported
        };
        Ok(Mkcol {
            resource_type,
            changes,
        })
    }

    /// What the body sets `DAV:resourcetype` to.
    pub fn resource_type(&self) -> MkcolType {
        self.resource_type
    }

    /// The sets in document order, `DAV:resourcetype` among them when the body sets
    /// it: [`PropertyChange::Set`] and [`PropertyChange::TooLarge`] alone.
    pub fn changes(&self) -> &[PropertyChange] {
        &self.changes
    }
}

/// Whether `DAV:resourcetype` is `<D:collection/>` alone, with whitespace around it.
fn is_plain_collection(property: &Property) -> bool {
    let mut collections = 0;
    for child in &property.element().children {
        match child {
            Node::Element(element) if element.name.is_dav("collection") => collections += 1,
            Node::Text(text) if text.trim().is_empty() => {}
            Node::Element(_) | Node::Text(_) => return false,
        }
    }
    collections == 1
}

/// What a `LOCK` asks for (§9.10).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LockRequest {
    /// No body: refresh the lock the `If` header names (§9.10.2).
    Refresh,
    /// A new lock.
    New(LockInfo),
}

/// The body of a `LOCK` that asks for a new lock (§14.11). The type is a write lock,
/// the only one there is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LockInfo {
    scope: LockScope,
    owner: Option<Property>,
}

impl LockInfo {
    /// Exclusive or shared.
    pub fn scope(&self) -> LockScope {
        self.scope
    }

    /// The `DAV:owner` element as the client wrote it, to be given back in
    /// `DAV:lockdiscovery`.
    pub fn owner(&self) -> Option<&Property> {
        self.owner.as_ref()
    }
}

impl LockRequest {
    /// Reads the body of a `LOCK`; an empty one refreshes.
    ///
    /// # Errors
    ///
    /// A [`BodyError`]: [`BodyError::Invalid`] for a root other than `DAV:lockinfo`, a
    /// missing or doubled scope or type, a type other than `write`;
    /// [`BodyError::PropertyTooLarge`] for an owner over
    /// [`MAX_PROPERTY_BYTES`](crate::MAX_PROPERTY_BYTES).
    pub fn parse(body: &[u8]) -> Result<LockRequest, BodyError> {
        if body.is_empty() {
            return Ok(LockRequest::Refresh);
        }
        let mut reader = Reader::new(body)?;
        expect_root(&mut reader, "lockinfo")?;
        let (mut scope, mut write, mut owner) = (None, false, None);
        while let Some(child) = reader.child()? {
            if child.name.is_dav("lockscope") {
                if scope.replace(lock_scope(&mut reader)?).is_some() {
                    return Err(BodyError::Invalid(Unexpected::TwoLockScopes));
                }
            } else if child.name.is_dav("locktype") {
                if !is_write(&mut reader)? {
                    return Err(BodyError::Invalid(Unexpected::NotWrite));
                }
                if std::mem::replace(&mut write, true) {
                    return Err(BodyError::Invalid(Unexpected::TwoLockTypes));
                }
            } else if child.name.is_dav("owner") {
                let read = stored(&mut reader, child)?.map_err(BodyError::PropertyTooLarge)?;
                if owner.replace(read).is_some() {
                    return Err(BodyError::Invalid(Unexpected::TwoOwners));
                }
            } else {
                reader.skip()?;
            }
        }
        reader.finish()?;
        let scope = scope.ok_or(BodyError::Invalid(Unexpected::NoLockScope))?;
        if !write {
            return Err(BodyError::Invalid(Unexpected::NoLockType));
        }
        Ok(LockRequest::New(LockInfo { scope, owner }))
    }
}

fn lock_scope(reader: &mut Reader<'_>) -> Result<LockScope, BodyError> {
    let mut scope = None;
    while let Some(child) = reader.child()? {
        let read = if child.name.is_dav("exclusive") {
            LockScope::Exclusive
        } else if child.name.is_dav("shared") {
            LockScope::Shared
        } else {
            reader.skip()?;
            continue;
        };
        reader.skip()?;
        if scope.replace(read).is_some() {
            return Err(BodyError::Invalid(Unexpected::TwoScopes));
        }
    }
    scope.ok_or(BodyError::Invalid(Unexpected::NoScope))
}

/// Whether a `DAV:locktype` holds `<D:write/>` once. Any other element, of WebDAV's
/// namespace or another, is passed over (§17).
fn is_write(reader: &mut Reader<'_>) -> Result<bool, BodyError> {
    let mut writes = 0;
    while let Some(child) = reader.child()? {
        if child.name.is_dav("write") {
            writes += 1;
        }
        reader.skip()?;
    }
    Ok(writes == 1)
}

/// Reads past the root, which must be WebDAV's element `local`.
fn expect_root(reader: &mut Reader<'_>, local: &'static str) -> Result<(), BodyError> {
    let root = reader.root()?;
    if root.name.is_dav(local) {
        Ok(())
    } else {
        Err(BodyError::Invalid(Unexpected::Root))
    }
}

/// The names of the children of the element last opened (a `DAV:prop`).
fn names(reader: &mut Reader<'_>) -> Result<Vec<PropertyName>, BodyError> {
    let mut names = Vec::new();
    while let Some(child) = reader.child()? {
        names.push(child.name);
        reader.skip()?;
    }
    Ok(names)
}

/// The property element `start` opened, read whole and made into its stored form,
/// which counts against what the body may hold: a namespace or language declared once
/// in a body is written again in every property it applies to. `Err` inside is the
/// name of one over [`MAX_PROPERTY_BYTES`], counted at that bound.
fn stored(
    reader: &mut Reader<'_>,
    start: Start,
) -> Result<Result<Property, PropertyName>, BodyError> {
    let lang = start.inherited_lang.clone();
    let element = reader.element(start)?;
    let property = Property::new(element, lang);
    reader.hold(
        property
            .as_ref()
            .map_or(MAX_PROPERTY_BYTES, |kept| kept.as_xml().len()),
    )?;
    Ok(property)
}

/// The set of the property element `start` opened.
fn read_set(reader: &mut Reader<'_>, start: Start) -> Result<PropertyChange, BodyError> {
    Ok(match stored(reader, start)? {
        Ok(property) => PropertyChange::Set(property),
        Err(name) => PropertyChange::TooLarge(name),
    })
}

/// Which instructions a body may hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Instructions {
    SetAndRemove,
    SetOnly,
}

/// The `set` and `remove` children of the root, flattened in document order: one
/// change for each property of each `DAV:prop` of each.
fn instructions(
    reader: &mut Reader<'_>,
    allowed: Instructions,
) -> Result<Vec<PropertyChange>, BodyError> {
    let mut changes = Vec::new();
    let mut seen = false;
    while let Some(child) = reader.child()? {
        let set = child.name.is_dav("set");
        if !set && !child.name.is_dav("remove") {
            reader.skip()?;
            continue;
        }
        if !set && allowed == Instructions::SetOnly {
            return Err(BodyError::Invalid(Unexpected::RemoveInMkcol));
        }
        seen = true;
        let mut props = 0;
        while let Some(prop) = reader.child()? {
            if !prop.name.is_dav("prop") {
                reader.skip()?;
                continue;
            }
            props += 1;
            if props > 1 {
                return Err(BodyError::Invalid(Unexpected::TwoProps));
            }
            while let Some(start) = reader.child()? {
                changes.push(if set {
                    read_set(reader, start)?
                } else {
                    reader.skip()?;
                    PropertyChange::Remove(start.name)
                });
            }
        }
        if props == 0 {
            return Err(BodyError::Invalid(Unexpected::NoProp));
        }
    }
    reader.finish()?;
    if seen {
        Ok(changes)
    } else {
        Err(BodyError::Invalid(Unexpected::NoInstruction))
    }
}

#[cfg(test)]
mod tests;
