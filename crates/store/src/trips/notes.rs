//! The notes of a trip: pages at the top of its container, whose fields say which
//! section of the trip each is and the day of a day's (`page_places` holds every write
//! of one to that). They are written in their pages' rooms as a wiki's pages are, and
//! changed, deleted and brought back as blocks are; what is the trip's own is where a
//! new one goes among them, the notes a trip starts with, and moving one.

use fvoci_model::{
    Block, BlockType, Body, JsonMap, NewTripNote, PAGE_ORDER_FIELD, PageLimits, TripList,
    TripNoteSeed, TripSettings, new_id, note_field_map, order_between, spread_orders,
};
use serde_json::Value;

use super::{ExternalGeoDefault, guards, insert_default_settings, lock_trip_container};
use crate::db::Scope;
use crate::pages::{Written, page_tree, write_place};
use crate::{Store, StoreError, blocks};

/// How a trip's notes are held as a page tree: all at its top, as many as a trip holds.
const NOTE_LIMITS: PageLimits = PageLimits {
    depth: 1,
    pages: TripList::Notes.max_rows() as u32,
};

impl Store {
    /// Gives a new trip its settings and the notes it starts with (`seeds`, in their
    /// order), written by `user_id`, in one transaction under the trip's lock. A trip
    /// that has notes already gets none.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if `trip_id` is not a `Trip`, and the store's
    /// error if a note cannot be written.
    pub async fn init_trip(
        &self,
        trip_id: &str,
        external_geo: ExternalGeoDefault,
        dates: (Option<&str>, Option<&str>),
        seeds: &[TripNoteSeed],
        user_id: &str,
    ) -> Result<(TripSettings, Vec<Block>), StoreError> {
        self.transaction(async |scope| {
            lock_trip_container(scope, trip_id).await?;
            insert_default_settings(scope, trip_id, external_geo).await?;
            let settings = super::set_dates(scope, trip_id, dates).await?;
            if !page_tree(scope, trip_id).await?.is_empty() {
                return Ok((settings, Vec::new()));
            }
            let notes = insert_notes(scope, trip_id, seeds, None, user_id).await?;
            Ok((settings, notes))
        })
        .await
    }

    /// Adds a note to a trip as `new` says, with `body`, right after the note it names
    /// (or last), and returns it with the notes numbered anew for it.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if `trip_id` is not a `Trip`,
    /// [`StoreError::Refused`] if the trip holds as many notes as it may, and
    /// [`StoreError::InvalidBlock`] if the note to go after is none of the trip's.
    pub async fn create_trip_note(
        &self,
        trip_id: &str,
        new: &NewTripNote,
        body: Option<Body>,
        user_id: &str,
    ) -> Result<Written, StoreError> {
        self.transaction(async |scope| {
            lock_trip_container(scope, trip_id).await?;
            guards::ensure_room(scope, trip_id, TripList::Notes).await?;
            let mut note = note_block(
                trip_id,
                &new.title,
                note_field_map(new.section(), new.day_date.as_deref()),
                body,
            );
            let invalid = |source| StoreError::InvalidBlock {
                id: note.id.clone(),
                source,
            };
            let tree = page_tree(scope, trip_id).await?;
            tree.check_room("", 1, 1, NOTE_LIMITS).map_err(invalid)?;
            let place = tree.place("", new.after.as_deref(), "").map_err(invalid)?;
            let renumbered = write_place(scope, &mut note, place).await?;
            blocks::insert_block(scope, &mut note, user_id).await?;
            Ok(Written::of(note, renumbered))
        })
        .await
    }

    /// Moves a note of a trip right after the note `after` names (empty: first), and
    /// returns it with the notes numbered anew for it.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the trip has no such note, and
    /// [`StoreError::InvalidBlock`] if `after` names no other note of it.
    pub async fn move_trip_note(
        &self,
        trip_id: &str,
        note_id: &str,
        after: &str,
        user_id: &str,
    ) -> Result<Written, StoreError> {
        self.transaction(async |scope| {
            lock_trip_container(scope, trip_id).await?;
            let mut note = blocks::find_block(scope, note_id)
                .await?
                .filter(|block| block.container_id == trip_id && is_note(block))
                .ok_or_else(|| StoreError::not_found("note"))?;
            let invalid = |source| StoreError::InvalidBlock {
                id: note_id.to_owned(),
                source,
            };
            let tree = page_tree(scope, trip_id).await?;
            if tree.is_at(note_id, "", Some(after)).map_err(invalid)? {
                return Ok(Written::of(note, Vec::new()));
            }
            let place = tree.place("", Some(after), note_id).map_err(invalid)?;
            let renumbered = write_place(scope, &mut note, place).await?;
            blocks::insert_block(scope, &mut note, user_id).await?;
            Ok(Written::of(note, renumbered))
        })
        .await
    }
}

/// Whether `block` is a note of a trip: a page at the top of it.
pub(crate) fn is_note(block: &Block) -> bool {
    block.block_type == BlockType::Page && block.parent_id.is_empty()
}

/// A new note of `trip_id`, not yet placed.
fn note_block(trip_id: &str, title: &str, fields: JsonMap, body: Option<Body>) -> Block {
    Block {
        id: new_id(),
        container_id: trip_id.to_owned(),
        block_type: BlockType::Page,
        title: title.to_owned(),
        fields,
        body,
        ..Block::default()
    }
}

/// Writes `seeds` as notes of `trip_id`, in their order, after the note whose order is
/// `after_order`, or as the only notes, under the trip's lock. Returns them as stored.
pub(super) async fn insert_notes(
    scope: &mut Scope<'_>,
    trip_id: &str,
    seeds: &[TripNoteSeed],
    after_order: Option<String>,
    user_id: &str,
) -> Result<Vec<Block>, StoreError> {
    let orders = match after_order {
        None => spread_orders(seeds.len()),
        Some(after) => {
            let mut orders: Vec<String> = Vec::with_capacity(seeds.len());
            for _ in seeds {
                let previous = orders.last().unwrap_or(&after);
                let next =
                    order_between(Some(previous), None).map_err(|error| StoreError::Corrupt {
                        column: "fields",
                        reason: error.to_string(),
                    })?;
                orders.push(next);
            }
            orders
        }
    };
    let mut written = Vec::with_capacity(seeds.len());
    for (seed, order) in seeds.iter().zip(orders) {
        let mut note = note_block(
            trip_id,
            &seed.title,
            note_field_map(seed.section_kind, seed.day_date.as_deref()),
            seed.body.clone(),
        );
        note.fields
            .insert(PAGE_ORDER_FIELD.to_owned(), Value::from(order));
        blocks::insert_block(scope, &mut note, user_id).await?;
        written.push(note);
    }
    Ok(written)
}
