//! Named JSON payload newtypes shared across domain modules.
//!
//! They are of two kinds, so that signatures name the domain payload they carry:
//!
//! - Owned ([`BodyDocument`], [`BodyNode`], [`PropertyValue`]): `#[serde(transparent)]`
//!   over [`serde_json::Value`], so wire JSON and OpenAPI schemas are those of the value.
//! - Borrowed ([`BodyNodeRef`], [`RelationItem`], [`PropertyValueRef`], [`JsonMapRef`],
//!   [`JsonMapMut`]): a view of JSON where it lies, to look at it (or, for the last, to
//!   change it) without a copy. They are no part of the wire.

use std::fmt;
use std::ops::Index;

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};

use crate::JsonMap;

/// A validated or incoming `ProseMirror` / `TipTap` document JSON tree.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
#[serde(transparent)]
pub struct BodyDocument(pub Value);

impl<'de> Deserialize<'de> for BodyDocument {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Value::deserialize(deserializer).map(Self)
    }
}

impl AsRef<Value> for BodyDocument {
    fn as_ref(&self) -> &Value {
        &self.0
    }
}

impl AsMut<Value> for BodyDocument {
    fn as_mut(&mut self) -> &mut Value {
        &mut self.0
    }
}

impl From<Value> for BodyDocument {
    fn from(value: Value) -> Self {
        Self(value)
    }
}

impl From<BodyDocument> for Value {
    fn from(doc: BodyDocument) -> Self {
        doc.0
    }
}

impl PartialEq<Value> for BodyDocument {
    fn eq(&self, other: &Value) -> bool {
        self.0 == *other
    }
}

impl PartialEq<BodyDocument> for Value {
    fn eq(&self, other: &BodyDocument) -> bool {
        *self == other.0
    }
}

impl Index<&str> for BodyDocument {
    type Output = Value;

    fn index(&self, member: &str) -> &Self::Output {
        &self.0[member]
    }
}

impl fmt::Display for BodyDocument {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

/// A single `ProseMirror` / `TipTap` block or inline JSON node.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
#[serde(transparent)]
pub struct BodyNode(pub Value);

impl<'de> Deserialize<'de> for BodyNode {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Value::deserialize(deserializer).map(Self)
    }
}

impl AsRef<Value> for BodyNode {
    fn as_ref(&self) -> &Value {
        &self.0
    }
}

impl AsMut<Value> for BodyNode {
    fn as_mut(&mut self) -> &mut Value {
        &mut self.0
    }
}

impl From<Value> for BodyNode {
    fn from(value: Value) -> Self {
        Self(value)
    }
}

impl From<BodyNode> for Value {
    fn from(node: BodyNode) -> Self {
        node.0
    }
}

impl PartialEq<Value> for BodyNode {
    fn eq(&self, other: &Value) -> bool {
        self.0 == *other
    }
}

impl PartialEq<BodyNode> for Value {
    fn eq(&self, other: &BodyNode) -> bool {
        *self == other.0
    }
}

/// A node of a body read where it lies, such as one of a list of children.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BodyNodeRef<'v>(pub &'v Value);

impl<'v> From<&'v Value> for BodyNodeRef<'v> {
    fn from(node: &'v Value) -> Self {
        Self(node)
    }
}

/// One item of a relation value as it is in the JSON, which may be no link at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RelationItem<'v>(pub &'v Value);

impl<'v> From<&'v Value> for RelationItem<'v> {
    fn from(item: &'v Value) -> Self {
        Self(item)
    }
}

/// A dynamically typed card property value.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
#[serde(transparent)]
pub struct PropertyValue(pub Value);

impl<'de> Deserialize<'de> for PropertyValue {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Value::deserialize(deserializer).map(Self)
    }
}

impl AsRef<Value> for PropertyValue {
    fn as_ref(&self) -> &Value {
        &self.0
    }
}

impl AsMut<Value> for PropertyValue {
    fn as_mut(&mut self) -> &mut Value {
        &mut self.0
    }
}

impl From<Value> for PropertyValue {
    fn from(value: Value) -> Self {
        Self(value)
    }
}

impl From<PropertyValue> for Value {
    fn from(value: PropertyValue) -> Self {
        value.0
    }
}

impl PartialEq<Value> for PropertyValue {
    fn eq(&self, other: &Value) -> bool {
        self.0 == *other
    }
}

impl PartialEq<PropertyValue> for Value {
    fn eq(&self, other: &PropertyValue) -> bool {
        *self == other.0
    }
}

/// A property value read where it lies, such as an answer not yet known to be kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PropertyValueRef<'v>(pub(crate) &'v Value);

/// A [`JsonMap`] read where it lies, such as the property values among a card's fields.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JsonMapRef<'v>(pub &'v Map<String, Value>);

impl<'v> From<&'v Map<String, Value>> for JsonMapRef<'v> {
    fn from(object: &'v Map<String, Value>) -> Self {
        Self(object)
    }
}

impl From<JsonMapRef<'_>> for JsonMap {
    fn from(object: JsonMapRef<'_>) -> Self {
        object.0.clone()
    }
}

/// A [`JsonMap`] changed where it lies, such as the property values among a card's fields.
#[derive(Debug, PartialEq, Eq)]
pub struct JsonMapMut<'v>(pub &'v mut Map<String, Value>);

impl<'v> From<&'v mut Map<String, Value>> for JsonMapMut<'v> {
    fn from(object: &'v mut Map<String, Value>) -> Self {
        Self(object)
    }
}
