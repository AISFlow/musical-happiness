//! The JSON of a Todoist, `TickTick` or Microsoft To Do export, read into typed values
//! with every array counted as it is read: no file is held as a `serde_json::Value`, a
//! task or check item past its cap refuses the import (413) before the rest is read,
//! lists past theirs are read past and never kept, and a value of a kind the export does
//! not use there (an array where a name goes) is read past.

use std::cell::Cell;
use std::fmt;
use std::marker::PhantomData;

use serde::Deserialize;
use serde::de::value::MapAccessDeserializer;
use serde::de::{self, DeserializeOwned, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde_json::Number;

use super::tasks::{MAX_TASKS, is_truthy_done, too_many_tasks};
use crate::app::import::summary::ImportFormat;
use crate::error::{AppError, Reason};

/// Check items (`TickTick`'s `items`) one export holds together, four for each task.
pub(super) const MAX_CHECK_ITEMS: usize = 4 * MAX_TASKS;

/// What an export's counted arrays may still hold, and which ran out.
#[derive(Debug, Clone, Copy)]
struct Room {
    tasks: usize,
    check_items: usize,
    past: Option<Counted>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Counted {
    Tasks,
    CheckItems,
}

thread_local! {
    /// The room of the parse running on this thread. The derived structs cannot carry a
    /// seed down to the arrays nested in them, so the count lives here, set for the
    /// length of one [`read_counted`] and cleared after it.
    static ROOM: Cell<Option<Room>> = const { Cell::new(None) };
}

/// Takes one from the room of `counted`: false once there is none, which marks the parse
/// as past that cap.
fn take(counted: Counted) -> bool {
    let Some(mut room) = ROOM.get() else {
        return false;
    };
    let left = match counted {
        Counted::Tasks => &mut room.tasks,
        Counted::CheckItems => &mut room.check_items,
    };
    let taken = left.checked_sub(1);
    if let Some(rest) = taken {
        *left = rest;
    } else {
        room.past = Some(counted);
    }
    ROOM.set(Some(room));
    taken.is_some()
}

/// Clears the room of the thread when the parse is over, however it ends.
struct Reading;

impl Drop for Reading {
    fn drop(&mut self) {
        ROOM.set(None);
    }
}

/// Reads `json`, an export of `format`, as `T`, with the room of one export:
/// [`MAX_TASKS`] tasks and [`MAX_CHECK_ITEMS`] check items, at any depth.
pub(super) fn read_counted<T: DeserializeOwned>(
    json: &str,
    format: ImportFormat,
) -> Result<T, AppError> {
    ROOM.set(Some(Room {
        tasks: MAX_TASKS,
        check_items: MAX_CHECK_ITEMS,
        past: None,
    }));
    let _reading = Reading;
    let mut reader = serde_json::Deserializer::from_str(json);
    let read = T::deserialize(&mut reader).and_then(|value| reader.end().map(|()| value));
    let past = ROOM.get().and_then(|room| room.past);
    match (read, past) {
        (Ok(value), _) => Ok(value),
        // The error is the one a counted array raised at its cap: 413, not 400.
        (Err(_), Some(Counted::Tasks)) => {
            Err(too_many_tasks().with_reason(Reason::ArchiveTooLarge))
        }
        (Err(_), Some(Counted::CheckItems)) => Err(AppError::too_large(
            format_args!("task export exceeds maximum of {MAX_CHECK_ITEMS} checklist items"),
            u64::try_from(MAX_CHECK_ITEMS).unwrap_or(u64::MAX),
        )
        .with_reason(Reason::ArchiveTooLarge)),
        (Err(error), None) => Err(AppError::bad_request(format_args!(
            "invalid {format} JSON: {error}"
        ))),
    }
}

/// Answers `Default` for any value that is not what the visitor reads: a scalar, or a
/// map or array read past.
macro_rules! read_past_others {
    () => {
        fn visit_bool<E: ::serde::de::Error>(self, _: bool) -> Result<Self::Value, E> {
            Ok(Self::Value::default())
        }
        fn visit_i64<E: ::serde::de::Error>(self, _: i64) -> Result<Self::Value, E> {
            Ok(Self::Value::default())
        }
        fn visit_u64<E: ::serde::de::Error>(self, _: u64) -> Result<Self::Value, E> {
            Ok(Self::Value::default())
        }
        fn visit_f64<E: ::serde::de::Error>(self, _: f64) -> Result<Self::Value, E> {
            Ok(Self::Value::default())
        }
        fn visit_unit<E: ::serde::de::Error>(self) -> Result<Self::Value, E> {
            Ok(Self::Value::default())
        }
    };
}
pub(super) use read_past_others;

macro_rules! read_past_text {
    () => {
        fn visit_str<E: de::Error>(self, _: &str) -> Result<Self::Value, E> {
            Ok(Self::Value::default())
        }
    };
}

macro_rules! read_past_map {
    () => {
        fn visit_map<A: ::serde::de::MapAccess<'de>>(
            self,
            mut map: A,
        ) -> Result<Self::Value, A::Error> {
            while map
                .next_entry::<::serde::de::IgnoredAny, ::serde::de::IgnoredAny>()?
                .is_some()
            {}
            Ok(Self::Value::default())
        }
    };
}
pub(super) use read_past_map;

macro_rules! read_past_seq {
    () => {
        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
            while seq.next_element::<IgnoredAny>()?.is_some() {}
            Ok(Self::Value::default())
        }
    };
}

/// A value where an export writes a name, an id, a number or a flag, kept as it came.
#[derive(Debug, Default)]
pub(super) enum Loose {
    Text(String),
    Number(Number),
    Bool(bool),
    #[default]
    Other,
}

impl Loose {
    /// The text, trimmed, if there is any.
    pub(super) fn text(&self) -> Option<&str> {
        match self {
            Self::Text(text) => Some(text.trim()).filter(|text| !text.is_empty()),
            _ => None,
        }
    }

    /// An id: a text, or a number as written.
    pub(super) fn id(&self) -> Option<String> {
        match self {
            Self::Number(number) => Some(number.to_string()),
            _ => self.text().map(str::to_owned),
        }
    }

    /// A flag: a boolean, a number other than 0, or a text that says done.
    pub(super) fn flag(&self) -> Option<bool> {
        match self {
            Self::Bool(flag) => Some(*flag),
            Self::Number(number) => number.as_i64().map(|value| value != 0),
            Self::Text(text) => Some(is_truthy_done(text)),
            Self::Other => None,
        }
    }

    pub(super) fn int(&self) -> Option<i64> {
        match self {
            Self::Number(number) => number.as_i64(),
            _ => None,
        }
    }
}

/// The first of `values` that is a text, trimmed, if it is not blank.
pub(super) fn first_text<'v>(values: &[&'v Loose]) -> Option<&'v str> {
    values
        .iter()
        .find_map(|value| match value {
            Loose::Text(text) => Some(text.trim()),
            _ => None,
        })
        .filter(|text| !text.is_empty())
}

/// The first of `values` that is an id.
pub(super) fn first_id(values: &[&Loose]) -> Option<String> {
    values.iter().find_map(|value| value.id())
}

/// The first of `values` that is a flag.
pub(super) fn first_flag(values: &[&Loose]) -> Option<bool> {
    values.iter().find_map(|value| value.flag())
}

impl<'de> Deserialize<'de> for Loose {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(LooseVisitor)
    }
}

struct LooseVisitor;

impl<'de> Visitor<'de> for LooseVisitor {
    type Value = Loose;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a JSON value")
    }

    fn visit_bool<E: de::Error>(self, value: bool) -> Result<Loose, E> {
        Ok(Loose::Bool(value))
    }

    fn visit_i64<E: de::Error>(self, value: i64) -> Result<Loose, E> {
        Ok(Loose::Number(value.into()))
    }

    fn visit_u64<E: de::Error>(self, value: u64) -> Result<Loose, E> {
        Ok(Loose::Number(value.into()))
    }

    fn visit_f64<E: de::Error>(self, value: f64) -> Result<Loose, E> {
        Ok(Number::from_f64(value).map_or(Loose::Other, Loose::Number))
    }

    fn visit_str<E: de::Error>(self, value: &str) -> Result<Loose, E> {
        Ok(Loose::Text(value.to_owned()))
    }

    fn visit_string<E: de::Error>(self, value: String) -> Result<Loose, E> {
        Ok(Loose::Text(value))
    }

    fn visit_unit<E: de::Error>(self) -> Result<Loose, E> {
        Ok(Loose::Other)
    }

    read_past_map!();
    read_past_seq!();
}

/// A value an export writes as a text or as an object `T` (Todoist's `due`, To Do's
/// `body` and `recurrence`).
#[derive(Debug, Default)]
pub(super) enum Shape<T> {
    #[default]
    Absent,
    Text(String),
    Object(T),
}

impl<T> Shape<T> {
    pub(super) fn text(&self) -> Option<&str> {
        match self {
            Self::Text(text) => Some(text.trim()).filter(|text| !text.is_empty()),
            _ => None,
        }
    }

    pub(super) const fn object(&self) -> Option<&T> {
        match self {
            Self::Object(object) => Some(object),
            _ => None,
        }
    }
}

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Shape<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(ShapeVisitor(PhantomData))
    }
}

struct ShapeVisitor<T>(PhantomData<T>);

impl<'de, T: Deserialize<'de>> Visitor<'de> for ShapeVisitor<T> {
    type Value = Shape<T>;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a text or an object")
    }

    fn visit_str<E: de::Error>(self, value: &str) -> Result<Shape<T>, E> {
        Ok(Shape::Text(value.to_owned()))
    }

    fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Shape<T>, A::Error> {
        T::deserialize(MapAccessDeserializer::new(map)).map(Shape::Object)
    }

    read_past_others!();
    read_past_seq!();
}

/// An array of tasks or check items, each counted against the room of the export as it is
/// read. Anything else in its place is read past.
#[derive(Debug)]
pub(super) struct CountedList<T, const CHECK_ITEMS: bool>(pub(super) Vec<T>);

/// Tasks, at any depth: an export holds [`MAX_TASKS`] together.
pub(super) type Tasks<T> = CountedList<T, false>;

/// Check items: an export holds [`MAX_CHECK_ITEMS`] together.
pub(super) type CheckItems<T> = CountedList<T, true>;

impl<T, const CHECK_ITEMS: bool> Default for CountedList<T, CHECK_ITEMS> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<'de, T: Deserialize<'de>, const CHECK_ITEMS: bool> Deserialize<'de>
    for CountedList<T, CHECK_ITEMS>
{
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(CountedVisitor(PhantomData))
    }
}

struct CountedVisitor<T, const CHECK_ITEMS: bool>(PhantomData<T>);

impl<'de, T: Deserialize<'de>, const CHECK_ITEMS: bool> Visitor<'de>
    for CountedVisitor<T, CHECK_ITEMS>
{
    type Value = CountedList<T, CHECK_ITEMS>;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("an array")
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
        let counted = if CHECK_ITEMS {
            Counted::CheckItems
        } else {
            Counted::Tasks
        };
        let mut items = Vec::new();
        while let Some(item) = seq.next_element()? {
            if !take(counted) {
                return Err(de::Error::custom("past the cap of the export"));
            }
            items.push(item);
        }
        Ok(CountedList(items))
    }

    read_past_others!();
    read_past_text!();
    read_past_map!();
}

/// The first `N` items of an array of names (projects, sections, lists, columns, notes),
/// and how many more it had: those are read past, never kept. Anything else in its place
/// is read past.
#[derive(Debug)]
pub(super) struct Kept<T, const N: usize> {
    pub(super) items: Vec<T>,
    pub(super) past: usize,
}

impl<T, const N: usize> Default for Kept<T, N> {
    fn default() -> Self {
        Self {
            items: Vec::new(),
            past: 0,
        }
    }
}

impl<'de, T: Deserialize<'de>, const N: usize> Deserialize<'de> for Kept<T, N> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(KeptVisitor(PhantomData))
    }
}

struct KeptVisitor<T, const N: usize>(PhantomData<T>);

impl<'de, T: Deserialize<'de>, const N: usize> Visitor<'de> for KeptVisitor<T, N> {
    type Value = Kept<T, N>;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("an array")
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
        let mut kept = Kept::default();
        while kept.items.len() < N {
            let Some(item) = seq.next_element()? else {
                return Ok(kept);
            };
            kept.items.push(item);
        }
        while seq.next_element::<IgnoredAny>()?.is_some() {
            kept.past += 1;
        }
        Ok(kept)
    }

    read_past_others!();
    read_past_text!();
    read_past_map!();
}

/// An export that is either an array of tasks or an object `O` holding them.
#[derive(Debug)]
pub(super) enum Root<O, T> {
    Tasks(Tasks<T>),
    Object(O),
}

impl<'de, O: Deserialize<'de>, T: Deserialize<'de>> Deserialize<'de> for Root<O, T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(RootVisitor(PhantomData))
    }
}

struct RootVisitor<O, T>(PhantomData<(O, T)>);

impl<'de, O: Deserialize<'de>, T: Deserialize<'de>> Visitor<'de> for RootVisitor<O, T> {
    type Value = Root<O, T>;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("an array of tasks or an object holding them")
    }

    fn visit_seq<A: SeqAccess<'de>>(self, seq: A) -> Result<Self::Value, A::Error> {
        CountedVisitor(PhantomData).visit_seq(seq).map(Root::Tasks)
    }

    fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Self::Value, A::Error> {
        O::deserialize(MapAccessDeserializer::new(map)).map(Root::Object)
    }
}
