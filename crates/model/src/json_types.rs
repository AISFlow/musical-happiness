//! Named JSON payload newtypes shared across domain modules.
//!
//! Each wrapper is `#[serde(transparent)]` over [`serde_json::Value`] so wire JSON and
//! OpenAPI schemas stay byte-identical while signatures name the domain payload they carry.

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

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
