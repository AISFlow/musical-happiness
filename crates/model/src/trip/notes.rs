//! The notes of a trip: its overview, its days and its Plan B, each a page
//! ([`crate::BlockType::Page`]) of the trip's container, written together in the page's
//! room as a wiki's page is. What section a note is and the day it is of are among the
//! block's fields ([`TRIP_SECTION_FIELD`], [`TRIP_DAY_DATE_FIELD`]); its place among the
//! trip's notes is the page's order ([`crate::PAGE_ORDER_FIELD`]).

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::records::TripSectionKind;
use crate::block::BlockError;
use crate::body::{Body, BodyChange};
use crate::date_value::{add_days, days_between, is_calendar_date};
use crate::page::{refuse_title, text_field};
use crate::refusal::{RefusalReason, Refusals};
use crate::{Block, BlockPatch, JsonMap, PAGE_ORDER_FIELD};

/// The field of a note that says which section of the trip it is: a string,
/// [`TripSectionKind`] as the wire writes it.
pub const TRIP_SECTION_FIELD: &str = "tripSectionKind";

/// The field of a note that holds the day it is of (`YYYY-MM-DD`): a string, only on a
/// note of the section `day`, and left out of a day that has no date yet.
pub const TRIP_DAY_DATE_FIELD: &str = "dayDate";

/// The most days a new trip is given a note of: a longer trip is seeded with its first
/// days, and its writers add the others.
pub const TRIP_MAX_SEEDED_DAYS: usize = 90;

/// What a refusal of a `readAt` left out of a patch of the body says.
const READ_AT_MISSING: &str = "a new body is sent with the `updatedAt` the note was read at";

/// One note of a trip as its operations and the trip's snapshot give it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TripNote {
    /// The note's identifier: the identifier of its page.
    pub id: String,
    /// The trip the note is of.
    pub trip_id: String,
    /// The note's title: empty for an untitled day, which the reader's language names.
    pub title: String,
    /// Which section of the trip the note is.
    pub section_kind: TripSectionKind,
    /// The day the note is of (`YYYY-MM-DD`), for a day that has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub day_date: Option<String>,
    /// The note's place among the trip's notes, as a page's order is compared.
    pub order: String,
    /// The note's body; `null` for a note without one.
    pub body: Option<Body>,
    /// The checklist items of the body.
    pub tasks_total: u32,
    /// The checklist items of the body that are checked.
    pub tasks_done: u32,
    /// The identifier of the user who made the note.
    pub created_by: String,
    /// The identifier of the user who last changed the note.
    pub modified_by: String,
    /// Creation time in milliseconds since the Unix epoch.
    pub created_at: i64,
    /// Last modification time in milliseconds since the Unix epoch: what `readAt` of a
    /// change of the note's body names.
    pub updated_at: i64,
}

impl From<Block> for TripNote {
    /// The note that the page of a trip is; a field that is no section reads as the
    /// overview, which the store never writes ([`check_note_fields`]).
    fn from(block: Block) -> Self {
        let (section_kind, day_date) = note_fields(&block.fields);
        let tasks = block.body.as_ref().map(|body| body.summary().tasks);
        Self {
            order: text_field(&block.fields, PAGE_ORDER_FIELD),
            id: block.id,
            trip_id: block.container_id,
            title: block.title,
            section_kind,
            day_date,
            body: block.body,
            tasks_total: tasks.map_or(0, |tasks| tasks.total),
            tasks_done: tasks.map_or(0, |tasks| tasks.done),
            created_by: block.created_by,
            modified_by: block.modified_by,
            created_at: block.created_at,
            updated_at: block.updated_at,
        }
    }
}

/// The section and the day the fields of a note's page say it is of.
#[must_use]
pub fn note_fields(fields: &JsonMap) -> (TripSectionKind, Option<String>) {
    let section = fields
        .get(TRIP_SECTION_FIELD)
        .and_then(Value::as_str)
        .and_then(|text| text.parse().ok())
        .unwrap_or_default();
    let day = fields
        .get(TRIP_DAY_DATE_FIELD)
        .and_then(Value::as_str)
        .map(str::to_owned);
    (section, day)
}

/// Checks the fields of the page of a trip that is stored: a section that is one, and a
/// day only on a day's note, a calendar date.
///
/// # Errors
///
/// Returns [`BlockError::InvalidNoteField`] for the first field that is wrong.
pub fn check_note_fields(fields: &JsonMap) -> Result<(), BlockError> {
    let section = match fields.get(TRIP_SECTION_FIELD) {
        Some(Value::String(text)) => text.parse::<TripSectionKind>().ok(),
        _ => None,
    };
    let Some(section) = section else {
        return Err(BlockError::InvalidNoteField {
            field: TRIP_SECTION_FIELD,
            expected: "overview, day or plan_b",
        });
    };
    match fields.get(TRIP_DAY_DATE_FIELD) {
        None => Ok(()),
        Some(Value::String(day)) if section == TripSectionKind::Day && is_calendar_date(day) => {
            Ok(())
        }
        Some(_) => Err(BlockError::InvalidNoteField {
            field: TRIP_DAY_DATE_FIELD,
            expected: "a YYYY-MM-DD date of a note of the section day",
        }),
    }
}

/// The fields a note of `section` of the day `day` is stored with.
#[must_use]
pub fn note_field_map(section: TripSectionKind, day: Option<&str>) -> JsonMap {
    let mut fields = JsonMap::new();
    fields.insert(TRIP_SECTION_FIELD.to_owned(), Value::from(section.as_str()));
    if let (TripSectionKind::Day, Some(day)) = (section, day) {
        fields.insert(TRIP_DAY_DATE_FIELD.to_owned(), Value::from(day));
    }
    fields
}

/// Checks a day a request names: a calendar date, on a day's note alone.
fn refuse_day(refused: &mut Refusals, section: Option<TripSectionKind>, day: Option<&str>) {
    let Some(day) = day else {
        return;
    };
    if !is_calendar_date(day) {
        refused.refuse(
            TRIP_DAY_DATE_FIELD,
            RefusalReason::InvalidFormat,
            "dayDate must be YYYY-MM-DD",
        );
    } else if section.is_some_and(|section| section != TripSectionKind::Day) {
        refused.refuse(
            TRIP_DAY_DATE_FIELD,
            RefusalReason::Invalid,
            "only a note of the section day has a dayDate",
        );
    }
}

/// A note to add to a trip (`POST .../trips/{tripId}/notes`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct NewTripNote {
    /// The note's title. Left out, empty.
    pub title: String,
    /// Which section the note is. Left out, `day`.
    pub section_kind: Option<TripSectionKind>,
    /// The day of a day's note (`YYYY-MM-DD`). Left out, none.
    pub day_date: Option<String>,
    /// The identifier of the note it goes right after. Empty for the first place; left
    /// out or `null`, the last place.
    pub after: Option<String>,
}

impl NewTripNote {
    /// The section the note is: a day unless the request says otherwise.
    #[must_use]
    pub fn section(&self) -> TripSectionKind {
        self.section_kind.unwrap_or(TripSectionKind::Day)
    }

    /// Checks the shape of the note as a request sends it.
    ///
    /// # Errors
    ///
    /// Returns a title longer than a block's may be, and a day that is no date or is
    /// given to a note that is no day's.
    pub fn check_request(&self) -> Result<(), Refusals> {
        let mut refused = Refusals::new();
        refuse_title(&mut refused, Some(&self.title));
        refuse_day(&mut refused, Some(self.section()), self.day_date.as_deref());
        refused.into_result()
    }
}

/// What a note of a trip is changed to (`PATCH .../trips/{tripId}/notes/{noteId}`):
/// what is left out stays as it is.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct TripNotePatch {
    /// The new title.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// The new section. A note that stops being a day's loses its day.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub section_kind: Option<TripSectionKind>,
    /// The new day (`YYYY-MM-DD`); `null` takes the day away.
    #[serde(
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::serde_util::nullable_patch"
    )]
    #[schema(value_type = Option<String>)]
    pub day_date: Option<Option<String>>,
    /// Moves the note right after the note named here; empty for the first place.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub after: Option<String>,
    /// The new body; `null` takes the body away. Sent only with `readAt`.
    #[serde(skip_serializing_if = "BodyChange::is_keep")]
    #[schema(value_type = Option<Body>)]
    pub body: BodyChange,
    /// The `updatedAt` of the note as the client read it: if the note has changed
    /// since, the patch is refused with 409 and changes nothing. Needed with `body`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub read_at: Option<i64>,
}

impl TripNotePatch {
    /// Checks the shape of the patch as a request sends it, all of it.
    ///
    /// # Errors
    ///
    /// Returns a title longer than a block's may be, a day that is no date or is given
    /// to a note the patch makes no day's, and a new body without `readAt`.
    pub fn check_request(&self) -> Result<(), Refusals> {
        let mut refused = Refusals::new();
        if !self.body.is_keep() && self.read_at.is_none() {
            refused.refuse("readAt", RefusalReason::Required, READ_AT_MISSING);
        }
        refuse_title(&mut refused, self.title.as_deref());
        refuse_day(
            &mut refused,
            self.section_kind,
            self.day_date.as_ref().and_then(Option::as_deref),
        );
        refused.into_result()
    }

    /// The patch of the note's block that does what this patch says of the note as it
    /// is (`current`): section and day fields are written only when patched, so a rename,
    /// move or body edit never clobbers a concurrent section/day change.
    #[must_use]
    pub fn into_block_patch(self, current: &JsonMap) -> BlockPatch {
        let mut updated_fields = JsonMap::new();
        let mut deleted_fields = Vec::new();
        if self.section_kind.is_some() || self.day_date.is_some() {
            let (was, was_day) = note_fields(current);
            let section = self.section_kind.unwrap_or(was);
            let day = match self.day_date {
                Some(day) => day,
                None => was_day,
            };
            let day = day.filter(|_| section == TripSectionKind::Day);
            updated_fields = note_field_map(section, day.as_deref());
            if day.is_none() {
                updated_fields.remove(TRIP_DAY_DATE_FIELD);
                deleted_fields.push(TRIP_DAY_DATE_FIELD.to_owned());
            }
        }
        BlockPatch {
            title: self.title,
            updated_fields,
            deleted_fields,
            body: self.body,
            read_at: self.read_at,
            ..BlockPatch::default()
        }
    }
}

/// The language a new trip's starter notes are written in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TripSeedLanguage {
    /// Korean.
    #[default]
    Korean,
    /// English.
    English,
}

/// A note a new trip starts with: its title, section, day and body.
#[derive(Debug, Clone, PartialEq)]
pub struct TripNoteSeed {
    /// The note's title: empty for a day, which each reader's language names.
    pub title: String,
    /// Which section it is.
    pub section_kind: TripSectionKind,
    /// The day of a day's note.
    pub day_date: Option<String>,
    /// The note's starting body, if it has one.
    pub body: Option<Body>,
}

/// The notes a new trip from `start` to `end` starts with: the overview with a short
/// checklist, a note for each day (at most [`TRIP_MAX_SEEDED_DAYS`]; one undated day
/// without dates) and the Plan B. A range that is no range (an end before its start, a
/// date that is none) is the trip without dates. A day has no title: each reader's
/// language names it from its section and its day.
#[must_use]
pub fn seed_trip_notes(
    start: Option<&str>,
    end: Option<&str>,
    language: TripSeedLanguage,
) -> Vec<TripNoteSeed> {
    let korean = language == TripSeedLanguage::Korean;
    let mut seeds = vec![TripNoteSeed {
        title: if korean {
            "개요 · 예약 · 준비"
        } else {
            "Overview · bookings · prep"
        }
        .to_owned(),
        section_kind: TripSectionKind::Overview,
        day_date: None,
        body: Some(starter_checklist(language)),
    }];
    let days = match (start, end) {
        (Some(start), Some(end)) => days_between(start, end).filter(|days| *days >= 0),
        (Some(_), None) => Some(0),
        _ => None,
    };
    match (start, days) {
        (Some(start), Some(days)) => {
            let count = usize::try_from(days)
                .unwrap_or(usize::MAX)
                .saturating_add(1)
                .min(TRIP_MAX_SEEDED_DAYS);
            for offset in (0_i64..).take(count) {
                seeds.push(TripNoteSeed {
                    title: String::new(),
                    section_kind: TripSectionKind::Day,
                    day_date: add_days(start, offset),
                    body: None,
                });
            }
        }
        _ => seeds.push(TripNoteSeed {
            title: String::new(),
            section_kind: TripSectionKind::Day,
            day_date: None,
            body: None,
        }),
    }
    seeds.push(TripNoteSeed {
        title: if korean {
            "후보 (Plan B)"
        } else {
            "Candidates (Plan B)"
        }
        .to_owned(),
        section_kind: TripSectionKind::PlanB,
        day_date: None,
        body: None,
    });
    seeds
}

/// The overview's starting checklist: what most trips book and prepare.
fn starter_checklist(language: TripSeedLanguage) -> Body {
    let items: [&str; 4] = if language == TripSeedLanguage::Korean {
        ["항공권 예약", "숙소 예약", "여권·비자 확인", "여행자 보험"]
    } else {
        [
            "Book flights",
            "Book lodging",
            "Check passport and visa",
            "Travel insurance",
        ]
    };
    let content: Vec<Value> = items
        .iter()
        .map(|item| {
            json!({
                "type": "taskItem",
                "attrs": { "checked": false },
                "content": [{ "type": "paragraph", "content": [{ "type": "text", "text": item }] }],
            })
        })
        .collect();
    Body::from_stored(json!({
        "type": "doc",
        "content": [{ "type": "taskList", "content": content }],
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_trip_with_dates_starts_with_its_days_between_overview_and_plan_b() {
        let seeds = seed_trip_notes(
            Some("2026-12-30"),
            Some("2027-01-01"),
            TripSeedLanguage::English,
        );
        let kinds: Vec<_> = seeds.iter().map(|seed| seed.section_kind).collect();
        assert_eq!(
            kinds,
            [
                TripSectionKind::Overview,
                TripSectionKind::Day,
                TripSectionKind::Day,
                TripSectionKind::Day,
                TripSectionKind::PlanB
            ]
        );
        assert_eq!(seeds[3].day_date.as_deref(), Some("2027-01-01"));
        let days = &seeds[1..4];
        assert!(days.iter().all(|day| day.title.is_empty()), "{days:?}");
        let tasks = seeds[0].body.as_ref().expect("a checklist").summary().tasks;
        assert_eq!((tasks.total, tasks.done), (4, 0));
    }

    #[test]
    fn a_long_trip_is_seeded_with_its_first_days_and_one_without_dates_with_one() {
        let long = seed_trip_notes(
            Some("2026-01-01"),
            Some("2026-12-31"),
            TripSeedLanguage::Korean,
        );
        assert_eq!(long.len(), TRIP_MAX_SEEDED_DAYS + 2);
        let undated = seed_trip_notes(None, None, TripSeedLanguage::Korean);
        assert_eq!(undated.len(), 3);
        assert_eq!(
            (undated[1].day_date.as_deref(), undated[1].title.as_str()),
            (None, "")
        );
        let inverted = seed_trip_notes(
            Some("2026-01-05"),
            Some("2026-01-01"),
            TripSeedLanguage::Korean,
        );
        assert_eq!(inverted.len(), 3, "an end before the start is no range");
    }

    #[test]
    fn the_fields_of_a_note_are_a_section_and_a_day_of_a_day_alone() {
        assert!(
            check_note_fields(&note_field_map(TripSectionKind::Day, Some("2026-05-01"))).is_ok()
        );
        assert!(
            check_note_fields(&note_field_map(TripSectionKind::PlanB, Some("2026-05-01"))).is_ok()
        );
        let mut plan_b_with_day = note_field_map(TripSectionKind::PlanB, None);
        plan_b_with_day.insert(TRIP_DAY_DATE_FIELD.to_owned(), Value::from("2026-05-01"));
        assert!(check_note_fields(&plan_b_with_day).is_err());
        assert!(
            check_note_fields(&JsonMap::new()).is_err(),
            "a note says its section"
        );
        let mut bad_day = note_field_map(TripSectionKind::Day, None);
        bad_day.insert(TRIP_DAY_DATE_FIELD.to_owned(), Value::from("2026-02-30"));
        assert!(check_note_fields(&bad_day).is_err());
    }

    #[test]
    fn a_patch_that_makes_a_day_another_section_takes_its_day_away() {
        let current = note_field_map(TripSectionKind::Day, Some("2026-05-01"));
        let patch = TripNotePatch {
            section_kind: Some(TripSectionKind::PlanB),
            ..TripNotePatch::default()
        }
        .into_block_patch(&current);
        assert_eq!(patch.deleted_fields, [TRIP_DAY_DATE_FIELD]);
        assert_eq!(
            patch.updated_fields.get(TRIP_SECTION_FIELD),
            Some(&Value::from("plan_b"))
        );
        let refused = TripNotePatch {
            section_kind: Some(TripSectionKind::Overview),
            day_date: Some(Some("2026-05-01".to_owned())),
            ..TripNotePatch::default()
        };
        assert!(refused.check_request().is_err());
        let rename = TripNotePatch {
            title: Some("Renamed".to_owned()),
            ..TripNotePatch::default()
        }
        .into_block_patch(&current);
        assert!(rename.updated_fields.is_empty() && rename.deleted_fields.is_empty());
    }
}
