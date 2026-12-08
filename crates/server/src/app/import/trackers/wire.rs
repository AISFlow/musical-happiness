//! The lenient pieces of trackers' JSON, each read as it streams by (nothing of an
//! export is held twice): a list that may stand alone or under `nodes`, `data`,
//! `comments` or `issues` ([`Many`]); a name that may be text or an object of a person,
//! status or label ([`Named`]); a reference to another issue that may be its key, its
//! number or an object of either ([`Ref`]); and text that may be a number ([`Text`]).
//! Members of other shapes than these are passed over.

use std::fmt;
use std::marker::PhantomData;

use serde::Deserialize;
use serde::de::{self, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};

/// A list of `T`: an array, an object holding the array under `nodes`, `data`,
/// `comments` or `issues`, or anything else read as no items (GitHub's count of
/// comments, `null`).
#[derive(Debug)]
pub(crate) struct Many<T>(pub(crate) Vec<T>);

impl<T> Default for Many<T> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Many<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(ManyVisitor(PhantomData))
    }
}

struct ManyVisitor<T>(PhantomData<T>);

/// The members of an object that hold its list.
const LIST_MEMBERS: [&str; 4] = ["nodes", "data", "comments", "issues"];

impl<'de, T: Deserialize<'de>> Visitor<'de> for ManyVisitor<T> {
    type Value = Many<T>;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a list, or an object holding one")
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
        let mut items = Vec::with_capacity(seq.size_hint().unwrap_or(0).min(1024));
        while let Some(item) = seq.next_element()? {
            items.push(item);
        }
        Ok(Many(items))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let mut found = None;
        while let Some(key) = map.next_key::<String>()? {
            if found.is_none() && LIST_MEMBERS.contains(&key.as_str()) {
                found = Some(map.next_value::<Many<T>>()?);
            } else {
                map.next_value::<IgnoredAny>()?;
            }
        }
        Ok(found.unwrap_or_default())
    }

    fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
        Ok(Many::default())
    }

    fn visit_none<E: de::Error>(self) -> Result<Self::Value, E> {
        Ok(Many::default())
    }

    fn visit_u64<E: de::Error>(self, _: u64) -> Result<Self::Value, E> {
        Ok(Many::default())
    }

    fn visit_i64<E: de::Error>(self, _: i64) -> Result<Self::Value, E> {
        Ok(Many::default())
    }

    fn visit_f64<E: de::Error>(self, _: f64) -> Result<Self::Value, E> {
        Ok(Many::default())
    }

    fn visit_bool<E: de::Error>(self, _: bool) -> Result<Self::Value, E> {
        Ok(Many::default())
    }

    fn visit_str<E: de::Error>(self, _: &str) -> Result<Self::Value, E> {
        Ok(Many::default())
    }
}

/// A name: text, or the first of `displayName`, `name`, `fullName`, `login`, `title`,
/// `text`, `value` an object has.
#[derive(Debug, Default)]
pub(crate) struct Named(pub(crate) Option<String>);

/// A reference to an issue: text, a number, or the first of `key`, `identifier`,
/// `number`, `gid`, `id` an object has.
#[derive(Debug, Default)]
pub(crate) struct Ref(pub(crate) Option<String>);

/// Text, or a number written as text; anything else is no text.
#[derive(Debug, Default)]
pub(crate) struct Text(pub(crate) Option<String>);

const NAME_MEMBERS: [&str; 7] = [
    "displayName",
    "name",
    "fullName",
    "login",
    "title",
    "text",
    "value",
];
const REF_MEMBERS: [&str; 5] = ["key", "identifier", "number", "gid", "id"];

impl<'de> Deserialize<'de> for Named {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer
            .deserialize_any(ScalarVisitor(&NAME_MEMBERS))
            .map(Self)
    }
}

impl<'de> Deserialize<'de> for Ref {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer
            .deserialize_any(ScalarVisitor(&REF_MEMBERS))
            .map(Self)
    }
}

impl<'de> Deserialize<'de> for Text {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(ScalarVisitor(&[])).map(Self)
    }
}

/// Reads text, a number as text, or of an object the first of `members` it has as
/// text; anything else as none.
struct ScalarVisitor(&'static [&'static str]);

impl<'de> Visitor<'de> for ScalarVisitor {
    type Value = Option<String>;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("text, a number, or an object")
    }

    fn visit_str<E: de::Error>(self, text: &str) -> Result<Self::Value, E> {
        Ok(Some(text.to_owned()).filter(|text| !text.trim().is_empty()))
    }

    fn visit_string<E: de::Error>(self, text: String) -> Result<Self::Value, E> {
        Ok(Some(text).filter(|text| !text.trim().is_empty()))
    }

    fn visit_u64<E: de::Error>(self, number: u64) -> Result<Self::Value, E> {
        Ok(Some(number.to_string()))
    }

    fn visit_i64<E: de::Error>(self, number: i64) -> Result<Self::Value, E> {
        Ok(Some(number.to_string()))
    }

    fn visit_f64<E: de::Error>(self, number: f64) -> Result<Self::Value, E> {
        Ok(Some(number.to_string()))
    }

    fn visit_bool<E: de::Error>(self, _: bool) -> Result<Self::Value, E> {
        Ok(None)
    }

    fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
        Ok(None)
    }

    fn visit_none<E: de::Error>(self) -> Result<Self::Value, E> {
        Ok(None)
    }

    fn visit_some<D: Deserializer<'de>>(self, deserializer: D) -> Result<Self::Value, D::Error> {
        deserializer.deserialize_any(self)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
        while seq.next_element::<IgnoredAny>()?.is_some() {}
        Ok(None)
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let mut found: Vec<Option<String>> = vec![None; self.0.len()];
        while let Some(key) = map.next_key::<String>()? {
            match self.0.iter().position(|member| *member == key) {
                Some(at) => found[at] = map.next_value::<Text>()?.0,
                None => {
                    map.next_value::<IgnoredAny>()?;
                }
            }
        }
        Ok(found.into_iter().flatten().next())
    }
}

/// The text of each [`Named`] that has one.
pub(crate) fn names(items: Many<Named>) -> Vec<String> {
    items.0.into_iter().filter_map(|named| named.0).collect()
}

/// The key of each [`Ref`] that has one.
pub(crate) fn refs(items: Many<Ref>) -> Vec<String> {
    items.0.into_iter().filter_map(|item| item.0).collect()
}
