//! Day One journal `.json` files of a `.zip` export, read into [`DayOneEntry`]s with
//! every count capped while the JSON is read: no file is held as a `serde_json::Value`,
//! and an entry, photo or tag past its cap is never kept.

use std::cell::Cell;
use std::fmt;
use std::marker::PhantomData;
use std::path::Path;
use std::time::Instant;

use serde::Deserialize;
use serde::de::{self, DeserializeSeed, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};

use crate::app::import::bundle::{BundleEntry, SafeBundle, check_json_safety};
use crate::app::import::summary::BundleLimits;
use crate::error::{AppError, Reason};

/// Maximum Day One entries imported from a single `.zip` archive.
pub(crate) const MAX_DAYONE_ENTRIES: usize = 20_000;

/// Photos of one entry that are kept, the most Day One attaches to one: the rest are
/// counted and warned of.
pub(super) const PHOTOS_PER_ENTRY: usize = 30;

/// Tags of one entry that are kept, as many as its line of tags shows.
pub(super) const TAGS_PER_ENTRY: usize = 24;

/// How many times `max_text_entry_bytes` the journal files of one export hold together.
const JOURNAL_TEXT_ENTRIES: u64 = 4;

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct DayOneEntry {
    pub(super) uuid: String,
    pub(super) creation_date: String,
    pub(super) time_zone: String,
    pub(super) text: String,
    pub(super) starred: bool,
    pub(super) tags: Capped<String, TAGS_PER_ENTRY>,
    pub(super) photos: Capped<DayOnePhoto, PHOTOS_PER_ENTRY>,
    pub(super) weather: Option<DayOneWeather>,
    pub(super) location: Option<DayOneLocation>,
}

#[derive(Debug, Default, Clone, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct DayOnePhoto {
    pub(super) identifier: String,
    pub(super) md5: String,
    pub(super) order_in_entry: i32,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct DayOneWeather {
    pub(super) conditions_description: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct DayOneLocation {
    pub(super) place_name: String,
    pub(super) locality_name: String,
}

/// The first `N` items of a JSON array, and how many more it had: those are read past,
/// never kept.
#[derive(Debug)]
pub(super) struct Capped<T, const N: usize> {
    pub(super) kept: Vec<T>,
    pub(super) past: usize,
}

impl<T, const N: usize> Default for Capped<T, N> {
    fn default() -> Self {
        Self {
            kept: Vec::new(),
            past: 0,
        }
    }
}

impl<'de, T: Deserialize<'de>, const N: usize> Deserialize<'de> for Capped<T, N> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_seq(CappedVisitor(PhantomData))
    }
}

struct CappedVisitor<T, const N: usize>(PhantomData<T>);

impl<'de, T: Deserialize<'de>, const N: usize> Visitor<'de> for CappedVisitor<T, N> {
    type Value = Capped<T, N>;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("an array")
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
        let mut capped = Capped::default();
        while capped.kept.len() < N {
            let Some(item) = seq.next_element()? else {
                return Ok(capped);
            };
            capped.kept.push(item);
        }
        while seq.next_element::<IgnoredAny>()?.is_some() {
            capped.past += 1;
        }
        Ok(capped)
    }
}

/// Reads the journals of `bundle`: each `.json` entry that is an object with an
/// `entries` array. Together they hold at most [`MAX_DAYONE_ENTRIES`] entries and
/// [`JOURNAL_TEXT_ENTRIES`] times `max_text_entry_bytes` of JSON; past either the import
/// is refused (413) as soon as it is read, and each file is parsed off the async worker.
pub(super) async fn read_dayone_json_entries(
    bundle: &SafeBundle,
    limits: &BundleLimits,
    deadline: Instant,
) -> Result<Vec<DayOneEntry>, AppError> {
    let json_entries: Vec<BundleEntry> = bundle
        .entries()
        .iter()
        .filter(|e| {
            Path::new(&e.path)
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("json"))
        })
        .cloned()
        .collect();
    if json_entries.is_empty() {
        return Err(AppError::bad_request(
            "Day One archive contains no journal `.json` file",
        ));
    }
    let most_json_bytes = limits
        .max_text_entry_bytes
        .saturating_mul(JOURNAL_TEXT_ENTRIES);
    let mut json_bytes = 0_u64;
    let mut all_entries = Vec::new();
    let mut saw_journal = false;
    for entry in json_entries {
        let text = bundle
            .read_text_before(&entry, limits.max_text_entry_bytes, deadline)
            .await?;
        json_bytes = json_bytes.saturating_add(u64::try_from(text.len()).unwrap_or(u64::MAX));
        if json_bytes > most_json_bytes {
            return Err(AppError::too_large(
                format_args!("Day One journals exceed {most_json_bytes} bytes of JSON"),
                most_json_bytes,
            )
            .with_reason(Reason::ArchiveTooLarge));
        }
        let room = MAX_DAYONE_ENTRIES.saturating_sub(all_entries.len());
        let depth = limits.max_json_nesting_depth;
        let journal =
            tokio::task::spawn_blocking(move || parse_journal(&text, depth, room, &entry.path))
                .await
                .map_err(|error| {
                    AppError::internal(format_args!("Day One journal task failed: {error}"))
                })??;
        if let Some(entries) = journal {
            saw_journal = true;
            all_entries.extend(entries);
        }
    }
    if !saw_journal {
        return Err(AppError::bad_request(
            "Day One `.json` file does not contain an `entries` array",
        ));
    }
    Ok(all_entries)
}

/// Parses one `.json` file of an export: `None` when it is no journal (not an object
/// with `entries`), else its entries, of which there may be `room` at most.
pub(super) fn parse_journal(
    text: &str,
    max_depth: usize,
    room: usize,
    path: &str,
) -> Result<Option<Vec<DayOneEntry>>, AppError> {
    let trimmed = text.trim_start_matches('\u{FEFF}');
    check_json_safety(trimmed.as_bytes(), max_depth)?;
    let past_cap = Cell::new(false);
    let mut reader = serde_json::Deserializer::from_str(trimmed);
    let read = JournalSeed {
        room,
        past_cap: &past_cap,
    }
    .deserialize(&mut reader)
    .and_then(|journal| reader.end().map(|()| journal));
    match read {
        Ok(journal) => Ok(journal),
        // The error is the one `EntriesSeed` raised at the cap: its status is 413, not 400.
        Err(_) if past_cap.get() => Err(AppError::too_large(
            format_args!("Day One archive exceeds maximum of {MAX_DAYONE_ENTRIES} entries"),
            u64::try_from(MAX_DAYONE_ENTRIES).unwrap_or(u64::MAX),
        )
        .with_reason(Reason::ArchiveTooLarge)),
        Err(error) => Err(AppError::bad_request(format_args!(
            "invalid Day One JSON in `{path}`: {error}"
        ))),
    }
}

/// A `.json` file of an export, read for the `entries` of a journal and nothing else.
struct JournalSeed<'cap> {
    room: usize,
    past_cap: &'cap Cell<bool>,
}

impl<'de> DeserializeSeed<'de> for JournalSeed<'_> {
    type Value = Option<Vec<DayOneEntry>>;

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<Self::Value, D::Error> {
        deserializer.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for JournalSeed<'_> {
    type Value = Option<Vec<DayOneEntry>>;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a Day One journal")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let mut entries = None;
        while let Some(key) = map.next_key::<String>()? {
            if key == "entries" && entries.is_none() {
                entries = Some(map.next_value_seed(EntriesSeed {
                    room: self.room,
                    past_cap: self.past_cap,
                })?);
            } else {
                map.next_value::<IgnoredAny>()?;
            }
        }
        Ok(entries)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
        while seq.next_element::<IgnoredAny>()?.is_some() {}
        Ok(None)
    }

    fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
        Ok(None)
    }

    fn visit_bool<E: de::Error>(self, _: bool) -> Result<Self::Value, E> {
        Ok(None)
    }

    fn visit_i64<E: de::Error>(self, _: i64) -> Result<Self::Value, E> {
        Ok(None)
    }

    fn visit_u64<E: de::Error>(self, _: u64) -> Result<Self::Value, E> {
        Ok(None)
    }

    fn visit_f64<E: de::Error>(self, _: f64) -> Result<Self::Value, E> {
        Ok(None)
    }

    fn visit_str<E: de::Error>(self, _: &str) -> Result<Self::Value, E> {
        Ok(None)
    }
}

/// The `entries` array of a journal, refused at its `room + 1`th entry.
struct EntriesSeed<'cap> {
    room: usize,
    past_cap: &'cap Cell<bool>,
}

impl<'de> DeserializeSeed<'de> for EntriesSeed<'_> {
    type Value = Vec<DayOneEntry>;

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<Self::Value, D::Error> {
        deserializer.deserialize_seq(self)
    }
}

impl<'de> Visitor<'de> for EntriesSeed<'_> {
    type Value = Vec<DayOneEntry>;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("an array of Day One entries")
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
        let mut entries = Vec::new();
        while let Some(entry) = seq.next_element::<DayOneEntry>()? {
            if entries.len() == self.room {
                self.past_cap.set(true);
                return Err(de::Error::custom("too many Day One entries"));
            }
            entries.push(entry);
        }
        Ok(entries)
    }
}
