//! Named JSON payload newtypes shared across domain modules.
//!
//! Each wrapper is `#[repr(transparent)]` and `#[serde(transparent)]` over
//! [`serde_json::Value`] so wire JSON and OpenAPI schemas stay byte-identical while
//! signatures name the domain payload they carry.

use std::ops::{Deref, DerefMut};

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

/// A validated or incoming `ProseMirror` / `TipTap` document JSON tree.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
#[repr(transparent)]
#[serde(transparent)]
pub struct BodyDocument(pub Value);

impl<'de> Deserialize<'de> for BodyDocument {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Value::deserialize(deserializer).map(Self)
    }
}

impl BodyDocument {
    /// Views this document root as a [`BodyNode`].
    #[must_use]
    pub fn as_node(&self) -> &BodyNode {
        BodyNode::from_value_ref(&self.0)
    }

    /// Mutably views this document root as a [`BodyNode`].
    #[must_use]
    pub fn as_node_mut(&mut self) -> &mut BodyNode {
        BodyNode::from_value_mut(&mut self.0)
    }

    fn from_value_ref(value: &Value) -> &Self {
        // SAFETY: `BodyDocument` is `#[repr(transparent)]` over `serde_json::Value`.
        unsafe { &*std::ptr::from_ref(value).cast::<Self>() }
    }

    fn from_value_mut(value: &mut Value) -> &mut Self {
        // SAFETY: `BodyDocument` is `#[repr(transparent)]` over `serde_json::Value`.
        unsafe { &mut *std::ptr::from_mut(value).cast::<Self>() }
    }
}

impl Deref for BodyDocument {
    type Target = Value;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl DerefMut for BodyDocument {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

impl AsRef<Value> for BodyDocument {
    fn as_ref(&self) -> &Value {
        &self.0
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

impl<'a> From<&'a Value> for &'a BodyDocument {
    fn from(value: &'a Value) -> Self {
        BodyDocument::from_value_ref(value)
    }
}

impl<'a> From<&'a mut Value> for &'a mut BodyDocument {
    fn from(value: &'a mut Value) -> Self {
        BodyDocument::from_value_mut(value)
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

/// Read-only view of a `ProseMirror` document JSON value.
///
/// Implemented for [`BodyDocument`] and raw [`serde_json::Value`] so callers migrating in
/// later slices can pass `&BodyDocument` or `&Value` interchangeably without cloning.
pub trait BodyDocumentRef {
    /// Returns the borrowed [`BodyDocument`].
    fn as_body_document(&self) -> &BodyDocument;
}

impl BodyDocumentRef for BodyDocument {
    fn as_body_document(&self) -> &BodyDocument {
        self
    }
}

impl BodyDocumentRef for Value {
    fn as_body_document(&self) -> &BodyDocument {
        BodyDocument::from_value_ref(self)
    }
}

/// Mutable view of a `ProseMirror` document JSON value.
pub trait BodyDocumentMut: BodyDocumentRef {
    /// Returns the mutably borrowed [`BodyDocument`].
    fn as_body_document_mut(&mut self) -> &mut BodyDocument;
}

impl BodyDocumentMut for BodyDocument {
    fn as_body_document_mut(&mut self) -> &mut BodyDocument {
        self
    }
}

impl BodyDocumentMut for Value {
    fn as_body_document_mut(&mut self) -> &mut BodyDocument {
        BodyDocument::from_value_mut(self)
    }
}

/// A single `ProseMirror` / `TipTap` block or inline JSON node (or node attribute map).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
#[repr(transparent)]
#[serde(transparent)]
pub struct BodyNode(pub Value);

impl<'de> Deserialize<'de> for BodyNode {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Value::deserialize(deserializer).map(Self)
    }
}

impl BodyNode {
    fn from_value_ref(value: &Value) -> &Self {
        // SAFETY: `BodyNode` is `#[repr(transparent)]` over `serde_json::Value`.
        unsafe { &*std::ptr::from_ref(value).cast::<Self>() }
    }

    fn from_value_mut(value: &mut Value) -> &mut Self {
        // SAFETY: `BodyNode` is `#[repr(transparent)]` over `serde_json::Value`.
        unsafe { &mut *std::ptr::from_mut(value).cast::<Self>() }
    }
}

impl Deref for BodyNode {
    type Target = Value;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl DerefMut for BodyNode {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

impl AsRef<Value> for BodyNode {
    fn as_ref(&self) -> &Value {
        &self.0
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

impl<'a> From<&'a Value> for &'a BodyNode {
    fn from(value: &'a Value) -> Self {
        BodyNode::from_value_ref(value)
    }
}

impl<'a> From<&'a mut Value> for &'a mut BodyNode {
    fn from(value: &'a mut Value) -> Self {
        BodyNode::from_value_mut(value)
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

/// Read-only view of a `ProseMirror` JSON node.
pub trait BodyNodeRef {
    /// Returns the borrowed [`BodyNode`].
    fn as_body_node(&self) -> &BodyNode;
}

impl BodyNodeRef for BodyNode {
    fn as_body_node(&self) -> &BodyNode {
        self
    }
}

impl BodyNodeRef for Value {
    fn as_body_node(&self) -> &BodyNode {
        BodyNode::from_value_ref(self)
    }
}

/// A dynamically typed card property, field, or board-op JSON value.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
#[repr(transparent)]
#[serde(transparent)]
pub struct PropertyValue(pub Value);

impl<'de> Deserialize<'de> for PropertyValue {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Value::deserialize(deserializer).map(Self)
    }
}

impl PropertyValue {
    fn from_value_ref(value: &Value) -> &Self {
        // SAFETY: `PropertyValue` is `#[repr(transparent)]` over `serde_json::Value`.
        unsafe { &*std::ptr::from_ref(value).cast::<Self>() }
    }

    fn from_value_mut(value: &mut Value) -> &mut Self {
        // SAFETY: `PropertyValue` is `#[repr(transparent)]` over `serde_json::Value`.
        unsafe { &mut *std::ptr::from_mut(value).cast::<Self>() }
    }
}

impl Deref for PropertyValue {
    type Target = Value;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl DerefMut for PropertyValue {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

impl AsRef<Value> for PropertyValue {
    fn as_ref(&self) -> &Value {
        &self.0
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

impl<'a> From<&'a Value> for &'a PropertyValue {
    fn from(value: &'a Value) -> Self {
        PropertyValue::from_value_ref(value)
    }
}

impl<'a> From<&'a mut Value> for &'a mut PropertyValue {
    fn from(value: &'a mut Value) -> Self {
        PropertyValue::from_value_mut(value)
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

impl utoipa::PartialSchema for PropertyValue {
    fn schema() -> utoipa::openapi::RefOr<utoipa::openapi::schema::Schema> {
        <Value as utoipa::PartialSchema>::schema()
    }
}

impl utoipa::ToSchema for PropertyValue {}

/// Read-only view of a dynamically typed card property or field JSON value.
pub trait PropertyValueRef {
    /// Returns the borrowed [`PropertyValue`].
    fn as_property_value(&self) -> &PropertyValue;
}

impl PropertyValueRef for PropertyValue {
    fn as_property_value(&self) -> &PropertyValue {
        self
    }
}

impl PropertyValueRef for Value {
    fn as_property_value(&self) -> &PropertyValue {
        PropertyValue::from_value_ref(self)
    }
}
