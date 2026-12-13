//! The places of a trip's days: where each note of the section day stands among the
//! trip's days, from 1, in the order a trip lists its notes (`(order, id)`, as
//! [`Store::read_trip`] sorts them). An untitled day is named by its place where it has
//! no date on or after the trip's first day: on the screen in the reader's language, in
//! a file without one.

use std::collections::{BTreeMap, HashMap};

use serde_json::Value;

use crate::db::{Id, Row, Scope, Sql};
use crate::error::StoreError;

/// The day notes of trips, each trip's apart: the order and the id of each.
#[derive(Debug, Default)]
pub(crate) struct DayPlaces(BTreeMap<String, Vec<(String, String)>>);

impl DayPlaces {
    /// Adds the day note `note_id` of the trip `trip_id`, whose `order` field is `order`.
    fn add(&mut self, trip_id: String, note_id: String, order: &str) {
        self.0
            .entry(trip_id)
            .or_default()
            .push((order.to_owned(), note_id));
    }

    /// Adds the day note `row` holds in the columns `at`: its trip's id, its id and its
    /// `order` field (`fields -> 'order'`). An order that is no string is ordered as `""`,
    /// as a trip's read orders it.
    pub(crate) fn add_row(&mut self, row: &Row, at: [usize; 3]) -> Result<(), StoreError> {
        let order: Option<Value> = row.opt_json_as(at[2], "fields")?;
        let order = order.as_ref().and_then(Value::as_str).unwrap_or_default();
        self.add(row.id(at[0])?, row.id(at[1])?, order);
        Ok(())
    }

    /// The place of each day note added among its trip's, from 1, by its id.
    pub(crate) fn places(self) -> HashMap<String, u32> {
        let mut out = HashMap::new();
        for mut days in self.0.into_values() {
            days.sort_unstable();
            out.extend(days.into_iter().zip(1_u32..).map(|((_, id), at)| (id, at)));
        }
        out
    }
}

/// The statement that reads the day notes of the trips `trip_ids`, a row each:
/// `(container_id, id, the order field)`. A day is a page at the top of its trip whose
/// section is `day`; a section that is none reads as the overview, as a note's does.
pub(crate) fn day_notes_sql<'a>(
    scope: &Scope<'_>,
    trip_ids: impl IntoIterator<Item = &'a str>,
) -> Result<Sql, StoreError> {
    let mut sql = scope
        .sql("SELECT b.container_id, b.id, b.fields -> 'order' FROM blocks AS b WHERE b.org_id = ");
    sql.bind(scope.org()?)
        .push(" AND b.type = 'page' AND b.parent_id IS NULL")
        .push(" AND b.fields ->> 'tripSectionKind' = 'day' AND b.container_id IN (")
        .bind_list(trip_ids.into_iter().map(Id))
        .push(")");
    Ok(sql)
}

/// The place of the day note the row of `blocks` (of a statement that reads the table
/// under its own name) holds among its trip's days, from 1, as [`DayPlaces`] counts
/// it: the day notes of its trip whose `(order, id)` is at most its own, the order a
/// string or `""` and both compared byte by byte, as Rust compares strings. NULL for a
/// row that is no day note. Counted in the statement that reads the row, so that its
/// place is of the trip as that statement finds it.
pub(crate) const DAY_PLACE: &str = "CASE WHEN blocks.type = 'page' AND blocks.parent_id IS NULL \
     AND blocks.fields ->> 'tripSectionKind' = 'day' THEN (SELECT count(*) FROM blocks AS day \
     WHERE day.org_id = blocks.org_id AND day.container_id = blocks.container_id \
     AND day.type = 'page' AND day.parent_id IS NULL \
     AND day.fields ->> 'tripSectionKind' = 'day' \
     AND (CASE WHEN jsonb_typeof(day.fields -> 'order') = 'string' \
     THEN day.fields ->> 'order' ELSE '' END COLLATE \"C\", day.id::text COLLATE \"C\") \
     <= (CASE WHEN jsonb_typeof(blocks.fields -> 'order') = 'string' \
     THEN blocks.fields ->> 'order' ELSE '' END COLLATE \"C\", blocks.id::text COLLATE \"C\")) \
     END";

/// The places of the day notes the rows of [`day_notes_sql`] read.
pub(crate) fn places_of(rows: &[Row]) -> Result<HashMap<String, u32>, StoreError> {
    let mut days = DayPlaces::default();
    for row in rows {
        days.add_row(row, [0, 1, 2])?;
    }
    Ok(days.places())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_day_s_place_follows_the_order_a_trip_lists_its_notes_in() {
        let mut days = DayPlaces::default();
        days.add("t1".into(), "n3".into(), "b");
        days.add("t1".into(), "n1".into(), "a");
        days.add("t2".into(), "n9".into(), "a");
        days.add("t1".into(), "n2".into(), "a");
        days.add("t1".into(), "n0".into(), "");
        let places = days.places();
        let at = |id: &str| places.get(id).copied();
        assert_eq!(
            [at("n0"), at("n1"), at("n2"), at("n3"), at("n9")],
            [Some(1), Some(2), Some(3), Some(4), Some(1)]
        );
    }
}
