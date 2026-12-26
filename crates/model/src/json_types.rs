//! Named JSON payload newtypes shared across domain modules.
//!
//! They are of two kinds, so that signatures name the domain payload they carry:
//!
//! - Owned ([`BodyDocument`], [`BodyNode`], [`PropertyValue`], [`JsonMap`]):
//!   `#[serde(transparent)]` over the JSON they hold, so wire JSON and OpenAPI schemas are
//!   those of that JSON.
//! - Borrowed ([`BodyNodeRef`], [`RelationItem`], [`PropertyValueRef`], [`JsonMapRef`],
//!   [`JsonMapMut`]): a view of JSON where it lies, to look at it (or, for the last, to
//!   change it) without a copy. They are no part of the wire.

use std::fmt;
use std::ops::Index;

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};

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

/// A dynamically typed value of a card property, or of another member of a [`JsonMap`].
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

/// A JSON object with free-form keys, as used for block fields and board properties.
///
/// What has no method here (a member of any type, an entry, a filter over the members) is
/// read and changed on the object itself, the field.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct JsonMap(pub Map<String, Value>);

impl JsonMap {
    /// An object without members.
    #[must_use]
    pub fn new() -> Self {
        Self(Map::new())
    }

    /// Takes every member out.
    pub fn clear(&mut self) {
        self.0.clear();
    }

    /// The number of members.
    #[must_use]
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// Whether there is no member.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Whether there is a member `key`, `null` among the values it may have.
    #[must_use]
    pub fn contains_key(&self, key: &str) -> bool {
        self.0.contains_key(key)
    }

    /// The names of the members, in their order.
    pub fn keys(&self) -> impl Iterator<Item = &String> {
        self.0.keys()
    }

    /// The members, in their order.
    pub fn iter(&self) -> <&Self as IntoIterator>::IntoIter {
        self.into_iter()
    }

    /// The members, in their order, each with its value to change.
    pub fn iter_mut(&mut self) -> <&mut Self as IntoIterator>::IntoIter {
        self.into_iter()
    }

    /// The text of the member `key`; `None` where it is absent or no text.
    #[must_use]
    pub fn get_str(&self, key: &str) -> Option<&str> {
        self.0.get(key).and_then(Value::as_str)
    }

    /// The object that is the member `key`; `None` where it is absent or no object.
    #[must_use]
    pub fn get_object(&self, key: &str) -> Option<JsonMapRef<'_>> {
        self.0.get(key).and_then(Value::as_object).map(JsonMapRef)
    }

    /// The object of [`Self::get_object`], to change.
    pub fn get_object_mut(&mut self, key: &str) -> Option<JsonMapMut<'_>> {
        let object = self.0.get_mut(key).and_then(Value::as_object_mut);
        object.map(JsonMapMut)
    }

    /// Sets the member `key`, and returns the value it had.
    pub fn insert(
        &mut self,
        key: impl Into<String>,
        value: impl Into<PropertyValue>,
    ) -> Option<PropertyValue> {
        self.0.insert(key.into(), value.into().0).map(PropertyValue)
    }

    /// Takes the member `key` out, and returns the value it had.
    pub fn remove(&mut self, key: &str) -> Option<PropertyValue> {
        self.0.remove(key).map(PropertyValue)
    }
}

impl AsRef<Map<String, Value>> for JsonMap {
    fn as_ref(&self) -> &Map<String, Value> {
        &self.0
    }
}

impl AsMut<Map<String, Value>> for JsonMap {
    fn as_mut(&mut self) -> &mut Map<String, Value> {
        &mut self.0
    }
}

impl From<Map<String, Value>> for JsonMap {
    fn from(object: Map<String, Value>) -> Self {
        Self(object)
    }
}

impl From<JsonMap> for Map<String, Value> {
    fn from(object: JsonMap) -> Self {
        object.0
    }
}

impl From<JsonMap> for Value {
    fn from(object: JsonMap) -> Self {
        Self::Object(object.0)
    }
}

impl From<JsonMap> for PropertyValue {
    fn from(object: JsonMap) -> Self {
        Self(object.into())
    }
}

impl Index<&str> for JsonMap {
    type Output = Value;

    fn index(&self, member: &str) -> &Self::Output {
        &self.0[member]
    }
}

impl IntoIterator for JsonMap {
    type Item = (String, Value);
    type IntoIter = serde_json::map::IntoIter;

    fn into_iter(self) -> Self::IntoIter {
        self.0.into_iter()
    }
}

impl<'v> IntoIterator for &'v JsonMap {
    type Item = (&'v String, &'v Value);
    type IntoIter = serde_json::map::Iter<'v>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.iter()
    }
}

impl<'v> IntoIterator for &'v mut JsonMap {
    type Item = (&'v String, &'v mut Value);
    type IntoIter = serde_json::map::IterMut<'v>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.iter_mut()
    }
}

impl FromIterator<(String, Value)> for JsonMap {
    fn from_iter<I: IntoIterator<Item = (String, Value)>>(members: I) -> Self {
        Self(members.into_iter().collect())
    }
}

impl Extend<(String, Value)> for JsonMap {
    fn extend<I: IntoIterator<Item = (String, Value)>>(&mut self, members: I) {
        self.0.extend(members);
    }
}

/// A [`JsonMap`] read where it lies, such as the property values among a card's fields.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JsonMapRef<'v>(pub &'v Map<String, Value>);

impl<'v> From<&'v Map<String, Value>> for JsonMapRef<'v> {
    fn from(object: &'v Map<String, Value>) -> Self {
        Self(object)
    }
}

impl<'v> From<&'v JsonMap> for JsonMapRef<'v> {
    fn from(object: &'v JsonMap) -> Self {
        Self(&object.0)
    }
}

impl From<JsonMapRef<'_>> for JsonMap {
    fn from(object: JsonMapRef<'_>) -> Self {
        Self(object.0.clone())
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

impl<'v> From<&'v mut JsonMap> for JsonMapMut<'v> {
    fn from(object: &'v mut JsonMap) -> Self {
        Self(&mut object.0)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn object(value: Value) -> JsonMap {
        serde_json::from_value(value).expect("an object")
    }

    #[test]
    fn a_json_map_is_written_as_the_object_it_holds_and_read_from_nothing_else() {
        let text = r#"{"b":1,"a":{"c":[null,"x"]}}"#;
        let map: JsonMap = serde_json::from_str(text).expect("an object");
        let plain: Map<String, Value> = serde_json::from_str(text).expect("an object");
        assert_eq!(
            serde_json::to_string(&map).expect("JSON"),
            serde_json::to_string(&plain).expect("JSON")
        );
        assert_eq!(map, JsonMap::from(plain));
        for other in [json!(null), json!([]), json!("{}"), json!(1)] {
            assert!(
                serde_json::from_value::<JsonMap>(other.clone()).is_err(),
                "{other}"
            );
        }
    }

    #[test]
    fn a_member_set_or_taken_out_answers_with_what_it_was() {
        let mut map = JsonMap::new();
        assert_eq!(map.insert("title", json!("one")), None);
        assert_eq!(
            map.insert("title", json!(2)),
            Some(PropertyValue(json!("one")))
        );
        assert_eq!(map["title"], json!(2));
        assert_eq!(map.remove("title"), Some(PropertyValue(json!(2))));
        assert_eq!(map.remove("title"), None);
        assert!(map.is_empty());
    }

    #[test]
    fn a_typed_reader_answers_only_for_its_own_type() {
        let mut map = object(json!({"text": "t", "null": null, "object": {"in": 1}}));
        assert_eq!(map.get_str("text"), Some("t"));
        for key in ["null", "object", "absent"] {
            assert_eq!(map.get_str(key), None, "{key}");
        }
        for key in ["text", "null", "absent"] {
            assert_eq!(map.get_object(key), None, "{key}");
            assert_eq!(map.get_object_mut(key), None, "{key}");
        }
        assert!(map.contains_key("null") && !map.contains_key("absent"));

        let inner = map.get_object_mut("object").expect("an object");
        inner.0.insert("in".to_owned(), json!(2));
        let inner = map.get_object("object").expect("an object");
        assert_eq!(JsonMap::from(inner), object(json!({"in": 2})));
        assert_eq!(inner, JsonMapRef::from(&object(json!({"in": 2}))));
    }

    #[test]
    fn the_members_are_gone_through_as_those_of_the_object() {
        let mut map: JsonMap = [("a".to_owned(), json!(1))].into_iter().collect();
        map.extend([("b".to_owned(), json!(2))]);
        assert_eq!((map.len(), map.keys().count()), (2, 2));
        for (_, value) in &mut map {
            *value = Value::from(value.to_string());
        }
        assert_eq!(Value::from(map.clone()), json!({"a": "1", "b": "2"}));
        let names: Vec<String> = map.into_iter().map(|(name, _)| name).collect();
        assert_eq!(names, ["a", "b"]);
    }
}
