//! The lenient pieces of trackers' JSON, each read as it streams by (nothing of an
//! export is held twice): a list that may stand alone or under `nodes`, `data`,
//! `comments` or `issues` ([`Many`]); a name that may be text or an object of a person,
//! status or label ([`Named`]); a reference to another issue that may be its key, its
//! number or an object of either ([`Ref`]); and text that may be a number ([`Text`]).
//! Members of other shapes than these are passed over.
//!
//! An export is read with [`read_lists`], which holds its lists to [`TrackerLimits`] as
//! they are read: an item past them refuses the export before more is held.

use std::cell::Cell;
use std::fmt;
use std::marker::PhantomData;

use serde::Deserialize;
use serde::de::{self, DeserializeOwned, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};

use super::{TrackerLimits, too_many};
use crate::error::AppError;

/// What the lists of the export read on a thread may still hold.
#[derive(Debug, Clone, Copy)]
struct Budget {
    /// The items of the lists at the top: the issues.
    issues: usize,
    most_issues: usize,
    /// The items of every list and map below them: comments, labels, links, fields.
    items: usize,
    most_items: usize,
    /// How many lists the item read now is in.
    depth: usize,
    /// The limit an item passed: what it counts, and how many it lets in.
    over: Option<(&'static str, usize)>,
}

thread_local! {
    static BUDGET: Cell<Option<Budget>> = const { Cell::new(None) };
}

/// Reads the JSON `bytes` as `T`, each list of it held as it is read to `limits`: at
/// most [`TrackerLimits::issues`] items in the lists at the top, and
/// [`TrackerLimits::items`] in all lists and maps below them together.
///
/// # Errors
///
/// Returns 413 as soon as a list passes its limit, and `shape`'s error of a `T` that
/// cannot be read.
pub(crate) fn read_lists<T: DeserializeOwned>(
    bytes: &[u8],
    limits: &TrackerLimits,
    shape: impl FnOnce(serde_json::Error) -> AppError,
) -> Result<T, AppError> {
    let budget = Budget {
        issues: 0,
        most_issues: limits.issues,
        items: 0,
        most_items: limits.items,
        depth: 0,
        over: None,
    };
    let before = BUDGET.replace(Some(budget));
    let read = serde_json::from_slice::<T>(bytes);
    let over = BUDGET.replace(before).and_then(|budget| budget.over);
    match (read, over) {
        (Ok(value), _) => Ok(value),
        (Err(_), Some((what, limit))) => Err(too_many(what, limit)),
        (Err(error), None) => Err(shape(error)),
    }
}

/// Counts one more item of a map below the issues (a field kept), refusing one past
/// [`TrackerLimits::items`].
///
/// # Errors
///
/// Returns the error that stops the reading of an export past its limit.
pub(crate) fn take_item<E: de::Error>() -> Result<(), E> {
    take(1)
}

/// Counts one more item of a list `depth` lists deep (or a map's below them).
fn take<E: de::Error>(depth: usize) -> Result<(), E> {
    let Some(mut budget) = BUDGET.get() else {
        return Ok(());
    };
    let over = if depth == 0 {
        budget.issues += 1;
        (budget.issues > budget.most_issues).then_some(("issues", budget.most_issues))
    } else {
        budget.items += 1;
        let what = "comments, labels, links and fields of issues";
        (budget.items > budget.most_items).then_some((what, budget.most_items))
    };
    budget.over = budget.over.or(over);
    BUDGET.set(Some(budget));
    match over {
        Some((what, limit)) => Err(E::custom(format_args!(
            "the export has more than {limit} {what}"
        ))),
        None => Ok(()),
    }
}

/// How many lists the item read now is in.
fn depth() -> usize {
    BUDGET.get().map_or(0, |budget| budget.depth)
}

/// Goes one list deeper, to read an item of a list.
fn descend() {
    if let Some(mut budget) = BUDGET.get() {
        budget.depth += 1;
        BUDGET.set(Some(budget));
    }
}

/// Comes back from an item of a list.
fn ascend() {
    if let Some(mut budget) = BUDGET.get() {
        budget.depth = budget.depth.saturating_sub(1);
        BUDGET.set(Some(budget));
    }
}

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
        let depth = depth();
        let mut items = Vec::with_capacity(seq.size_hint().unwrap_or(0).min(1024));
        loop {
            descend();
            let next = seq.next_element();
            ascend();
            let Some(item) = next? else {
                break;
            };
            take(depth)?;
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
