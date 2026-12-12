//! The notes of a trip: pages at the top of its container, whose fields say which
//! section of the trip each is and the day of a day's (`page_places` holds every write
//! of one to that). They are written in their pages' rooms as a wiki's pages are, and
//! changed, deleted and brought back as blocks are; what is the trip's own is where a
//! new one goes among them, the notes a trip starts with, and moving one.

pub(super) mod days;

use fvoci_model::{
    Block, BlockType, Body, JsonMap, NewTripNote, PAGE_ORDER_FIELD, PageLimits, RefusalReason,
    Refusals, TRIP_DAY_DATE_FIELD, TripList, TripNotePatch, TripNoteSeed, TripSectionKind,
    TripSettings, new_id, note_field_map, note_fields, spread_orders,
};
use serde_json::Value;

use super::{ExternalGeoDefault, guards, insert_default_settings, lock_trip_container};
use crate::body_versions::BodyWrite;
use crate::db::Scope;
use crate::notification_noting::Telling;
use crate::pages::{Written, page_tree, write_place};
use crate::{Store, StoreError, blocks};

/// How a trip's notes are held as a page tree: all at its top, as many as a trip holds.
fn note_limits() -> PageLimits {
    PageLimits {
        depth: 1,
        pages: u32::try_from(TripList::Notes.max_rows()).unwrap_or(u32::MAX),
    }
}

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
            let notes = insert_notes(scope, trip_id, seeds, user_id).await?;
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
            tree.check_room("", 1, 1, note_limits()).map_err(invalid)?;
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

    /// Patches a note of a trip — title, section, day, body and/or `after` position —
    /// atomically in one transaction under the trip's lock, checking `sectionKind`/`dayDate`
    /// against the locked row so concurrent updates are neither clobbered nor half-committed.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the trip has no such note,
    /// [`StoreError::Refused`] if `dayDate` is given to a non-day note,
    /// [`StoreError::InvalidBlock`] if `after` or patched fields are invalid, and
    /// [`StoreError::Stale`] if `readAt` does not match.
    pub async fn patch_trip_note(
        &self,
        trip_id: &str,
        note_id: &str,
        patch: &TripNotePatch,
        user_id: &str,
    ) -> Result<Written, StoreError> {
        self.transaction(async |scope| {
            lock_trip_container(scope, trip_id).await?;
            let mut existing = blocks::find_block(scope, note_id)
                .await?
                .filter(|block| block.container_id == trip_id && is_note(block))
                .ok_or_else(|| StoreError::not_found("note"))?;
            let (section, _) = note_fields(&existing.fields);
            if patch.section_kind.unwrap_or(section) != TripSectionKind::Day
                && matches!(patch.day_date, Some(Some(_)))
            {
                let mut refused = Refusals::new();
                refused.refuse(
                    TRIP_DAY_DATE_FIELD,
                    RefusalReason::Invalid,
                    "only a note of the section day has a dayDate",
                );
                return Err(StoreError::Refused(refused));
            }
            let (new_order, renumbered) = match patch.after.as_deref() {
                Some(after) => {
                    place_moved_note(scope, trip_id, note_id, after, &mut existing).await?
                }
                None => (None, Vec::new()),
            };
            let has_block_change = patch.title.is_some()
                || patch.section_kind.is_some()
                || patch.day_date.is_some()
                || !patch.body.is_keep()
                || patch.read_at.is_some();
            if has_block_change {
                let mut block_patch = patch.clone().into_block_patch(&existing.fields);
                if let Some(order) = new_order {
                    block_patch
                        .updated_fields
                        .insert(PAGE_ORDER_FIELD.to_owned(), Value::from(order));
                }
                let telling = Telling::of(scope);
                let note = blocks::patch_block(
                    scope,
                    note_id,
                    &block_patch,
                    user_id,
                    BodyWrite::Whole,
                    telling,
                )
                .await?;
                Ok(Written::of(note, renumbered))
            } else if new_order.is_some() {
                blocks::insert_block(scope, &mut existing, user_id).await?;
                Ok(Written::of(existing, renumbered))
            } else {
                Ok(Written::of(existing, Vec::new()))
            }
        })
        .await
    }
}

/// Validates and writes sibling renumbering for moving `note_id` after `after` inside an
/// open trip-locked transaction, returning the new order string if the note moved.
async fn place_moved_note(
    scope: &mut Scope<'_>,
    trip_id: &str,
    note_id: &str,
    after: &str,
    note: &mut Block,
) -> Result<(Option<String>, Vec<Block>), StoreError> {
    let invalid = |source| StoreError::InvalidBlock {
        id: note_id.to_owned(),
        source,
    };
    let tree = page_tree(scope, trip_id).await?;
    if tree.is_at(note_id, "", Some(after)).map_err(invalid)? {
        return Ok((None, Vec::new()));
    }
    let place = tree.place("", Some(after), note_id).map_err(invalid)?;
    let order = place.order.clone();
    let renumbered = write_place(scope, note, place).await?;
    Ok((Some(order), renumbered))
}

/// Whether `block`, a block of a trip, is a note of it: a page at the top of it.
#[must_use]
pub fn is_note(block: &Block) -> bool {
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

/// Writes `seeds` as the notes of `trip_id`, in their order, under the trip's lock.
/// Returns them as stored.
pub(super) async fn insert_notes(
    scope: &mut Scope<'_>,
    trip_id: &str,
    seeds: &[TripNoteSeed],
    user_id: &str,
) -> Result<Vec<Block>, StoreError> {
    let placed: Vec<_> = seeds.iter().zip(spread_orders(seeds.len())).collect();
    insert_notes_at(scope, trip_id, &placed, user_id).await
}

/// Writes each seed of `placed` as a note of `trip_id` at its order, under the trip's
/// lock. Returns them as stored.
pub(super) async fn insert_notes_at(
    scope: &mut Scope<'_>,
    trip_id: &str,
    placed: &[(&TripNoteSeed, String)],
    user_id: &str,
) -> Result<Vec<Block>, StoreError> {
    let mut written = Vec::with_capacity(placed.len());
    for (seed, order) in placed {
        let mut note = note_block(
            trip_id,
            &seed.title,
            note_field_map(seed.section_kind, seed.day_date.as_deref()),
            seed.body.clone(),
        );
        note.fields
            .insert(PAGE_ORDER_FIELD.to_owned(), Value::from(order.as_str()));
        blocks::insert_block(scope, &mut note, user_id).await?;
        written.push(note);
    }
    Ok(written)
}
