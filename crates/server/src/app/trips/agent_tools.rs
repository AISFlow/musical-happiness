//! What the trip tools of the MCP server do beyond the routes of a trip: a note written
//! as an agent writes a card (refused while people type in it, and kept as the token's
//! version), a trip's notes read a body at a time with what their editors typed written
//! first, an expense written with what it names asked under the trip's lock, and the
//! trips of a workspace in short. None of it asks the map service.

use fvoci_model::{
    Container, NewTripExpense, TRIP_MAX_PLACES_PER_NOTE, TripExpense, TripExpensePatch, TripNote,
    TripNotePatch, TripNotePlace, TripSettings, TripSettlementSummary, TripTraveler, WorkspaceRole,
    compute_trip_settlement,
};
use fvoci_store::StoreError;
use fvoci_store::trips::{TripExpensePatched, TripInShort, TripRecords};

use super::READ_DENIED;
use crate::app::blocks::ChangeNotification;
use crate::app::trip_exports::places_off_thread;
use crate::app::workspaces::public_containers_of;
use crate::app::{App, Caller};
use crate::error::{AppError, OrMissing as _};
use crate::permissions::ContainerPermission;

/// A trip and what it keeps besides its notes.
#[derive(Debug)]
pub(crate) struct TripWithoutNotes {
    /// The trip.
    pub(crate) trip: Container,
    /// Its settings.
    pub(crate) settings: TripSettings,
    /// Its travelers, in their order.
    pub(crate) travelers: Vec<TripTraveler>,
    /// Its expenses, in their order.
    pub(crate) expenses: Vec<TripExpense>,
}

/// A note of a trip as the trip's notes are listed.
#[derive(Debug)]
pub(crate) struct ListedTripNote {
    /// The note, its body left out: `tasks_total` and `tasks_done` are the body's.
    pub(crate) note: TripNote,
    /// Whether it has a body.
    pub(crate) has_body: bool,
}

/// A note of a trip as it is stored, with the places its body names.
#[derive(Debug)]
pub(crate) struct TripNoteWithPlaces {
    /// The note.
    pub(crate) note: TripNote,
    /// The first [`TRIP_MAX_PLACES_PER_NOTE`] places its body names.
    pub(crate) places: Vec<TripNotePlace>,
    /// Whether it may name more than those: they are as many as are read of a note, and
    /// whether another follows is not looked for.
    pub(crate) may_name_more: bool,
    /// The bytes of the body as it is stored.
    pub(crate) body_bytes: usize,
}

impl App {
    /// The trips of `workspace_id` that `user_id`, of `role` there, reads, the newest
    /// first and without templates: `limit` of them after the first `skipped`, and
    /// whether more follow.
    ///
    /// # Errors
    ///
    /// Returns the store's error.
    pub(crate) async fn trips_in_short(
        &self,
        (user_id, role): (&str, WorkspaceRole),
        workspace_id: &str,
        page: (u64, u32),
    ) -> Result<(Vec<TripInShort>, bool), AppError> {
        let reader = (user_id, public_containers_of(role));
        Ok(self
            .store()
            .trips_in_short(reader, workspace_id, page)
            .await?)
    }

    /// The trip and what it keeps besides its notes, for a reader of it.
    ///
    /// # Errors
    ///
    /// Returns 403/404 if `user_id` cannot view the trip, and the store's error.
    pub(crate) async fn trip_records_now(
        &self,
        trip_id: &str,
        user_id: &str,
    ) -> Result<TripWithoutNotes, AppError> {
        let on = self.reach(user_id, trip_id).await?;
        let trip = on.require(ContainerPermission::View, READ_DENIED)?.clone();
        let TripRecords {
            settings,
            travelers,
            expenses,
        } = self.store().read_trip_records(trip_id).await?;
        Ok(TripWithoutNotes {
            trip,
            settings,
            travelers,
            expenses,
        })
    }

    /// The notes of the trip in their order without their bodies, or its note `only`,
    /// what their editors typed written first. Whether the asker may read the trip is
    /// the caller's to have asked.
    ///
    /// # Errors
    ///
    /// Returns 404 if the trip has no note `only`, and the errors of writing the notes'
    /// bodies.
    pub(crate) async fn trip_note_heads_now(
        &self,
        trip_id: &str,
        only: Option<&str>,
    ) -> Result<Vec<ListedTripNote>, AppError> {
        let mut heads = self.store().trip_note_heads(trip_id, only).await?;
        let ids: Vec<String> = heads.iter().map(|head| head.note.id.clone()).collect();
        if !ids.is_empty() && self.collab().write_bodies(self, &ids).await? {
            heads = self.store().trip_note_heads(trip_id, only).await?;
        }
        if heads.is_empty() && only.is_some() {
            return Err(AppError::not_found("note"));
        }
        let listed = heads.into_iter().map(|head| ListedTripNote {
            note: head.note,
            has_body: head.has_body,
        });
        Ok(listed.collect())
    }

    /// The note `note_id` of the trip as it is stored, with the places its body names.
    /// Whether the asker may read the trip is the caller's to have asked.
    ///
    /// # Errors
    ///
    /// Returns 404 if the trip has no such note, and the store's error.
    pub(crate) async fn trip_note_with_places(
        &self,
        trip_id: &str,
        note_id: &str,
    ) -> Result<TripNoteWithPlaces, AppError> {
        let read = self
            .store()
            .trip_note(trip_id, note_id)
            .await
            .or_missing("note")?;
        let (mut notes, plan) = places_off_thread(vec![read.note]).await?;
        let note = notes.pop().ok_or_else(|| AppError::not_found("note"))?;
        Ok(TripNoteWithPlaces {
            note,
            may_name_more: plan.places.len() >= TRIP_MAX_PLACES_PER_NOTE,
            places: plan.places,
            body_bytes: read.body_bytes,
        })
    }

    /// The note `note_id` of the trip as it is now, what its editors typed written
    /// first. Whether the asker may read the trip is the caller's to have asked.
    ///
    /// # Errors
    ///
    /// As [`App::trip_note_heads_now`].
    pub(crate) async fn trip_note_now(
        &self,
        trip_id: &str,
        note_id: &str,
    ) -> Result<TripNote, AppError> {
        self.trip_note_heads_now(trip_id, Some(note_id)).await?;
        let read = self.store().trip_note(trip_id, note_id).await;
        Ok(read.or_missing("note")?.note)
    }

    /// Changes a note of a trip as [`App::patch_trip_note`] does, but for its place, by
    /// an agent: a whole body is refused while people may type in the note, as it would
    /// lose what they typed, and is kept as the agent's version.
    ///
    /// # Errors
    ///
    /// As [`App::patch_trip_note`], and 409 `room_has_active_editors`.
    pub(crate) async fn patch_trip_note_by_agent(
        &self,
        caller: &Caller,
        (trip_id, note_id): (&str, &str),
        patch: TripNotePatch,
    ) -> Result<(), AppError> {
        patch.check_request()?;
        let trip = self.editing_trip(trip_id, &caller.user_id).await?;
        let note = self.trip_note_of(trip_id, note_id).await?;
        self.check_body_files(trip_id, patch.body.new_body())
            .await?;
        self.patch_block_as(
            &note.id,
            &patch.into_block_patch(&note.fields),
            &caller.user_id,
            ChangeNotification::Send,
            caller.agent(),
        )
        .await?;
        self.notify_trip_changed(&trip.workspace_id, trip_id, "notes")
            .await;
        Ok(())
    }

    /// The currency an amount is read in that says none, for an editor of the trip: that
    /// of its expense `expense_id`, or the trip's own for a new one.
    ///
    /// # Errors
    ///
    /// Returns 403/404 if `user_id` may not edit the trip, 404 if it has no such expense,
    /// and the store's error.
    pub(crate) async fn trip_currency_for_editor(
        &self,
        (trip_id, expense_id): (&str, Option<&str>),
        user_id: &str,
    ) -> Result<String, AppError> {
        self.editing_trip(trip_id, user_id).await?;
        let Some(expense_id) = expense_id else {
            let settings = self.store().get_trip_settings(trip_id).await?;
            return Ok(settings.default_trip_currency);
        };
        self.store()
            .trip_expense_currency(trip_id, expense_id)
            .await
            .or_missing("expense")
    }

    /// Creates an expense as [`App::create_trip_expense`] does, for an agent: a traveler
    /// it names who is not on the trip is not found.
    ///
    /// # Errors
    ///
    /// As [`App::create_trip_expense`]; 404 also for a traveler.
    pub(crate) async fn create_trip_expense_by_agent(
        &self,
        trip_id: &str,
        user_id: &str,
        new: &NewTripExpense,
    ) -> Result<TripExpense, AppError> {
        let trip = self.editing_trip(trip_id, user_id).await?;
        let saved = self
            .store()
            .create_trip_expense_by_agent(trip_id, new)
            .await
            .map_err(naming_the_missing)?;
        self.notify_trip_changed(&trip.workspace_id, trip_id, "expenses")
            .await;
        Ok(saved)
    }

    /// Changes an expense as [`App::patch_trip_expense`] does, for an agent: a traveler
    /// it names who is not on the trip is not found, and amounts read in the currency
    /// `read_in` are not written on an expense that has another by now.
    ///
    /// # Errors
    ///
    /// As [`App::patch_trip_expense`]; 404 also for a traveler, and 409 for another
    /// currency.
    pub(crate) async fn patch_trip_expense_by_agent(
        &self,
        (trip_id, expense_id): (&str, &str),
        user_id: &str,
        patch: &TripExpensePatch,
        read_in: Option<&str>,
    ) -> Result<TripExpense, AppError> {
        let trip = self.editing_trip(trip_id, user_id).await?;
        let patched = self
            .store()
            .patch_trip_expense_by_agent(trip_id, expense_id, patch, read_in)
            .await
            .map_err(naming_the_missing)?;
        let saved = match patched {
            TripExpensePatched::Saved(saved) => *saved,
            TripExpensePatched::InCurrency(currency) => {
                return Err(AppError::conflict(format_args!(
                    "the expense is in {currency} by now: read it again, or say the currency"
                )));
            }
        };
        self.notify_trip_changed(&trip.workspace_id, trip_id, "expenses")
            .await;
        Ok(saved)
    }

    /// Who owes whom on the trip now, for a reader of it.
    ///
    /// # Errors
    ///
    /// As [`App::trip_records_now`].
    pub(crate) async fn trip_settlement_now(
        &self,
        trip_id: &str,
        user_id: &str,
    ) -> Result<TripSettlementSummary, AppError> {
        let read = self.trip_records_now(trip_id, user_id).await?;
        Ok(compute_trip_settlement(
            &read.settings,
            &read.travelers,
            &read.expenses,
        ))
    }
}

/// `error` of a write of an expense, which says what is not there: the trip, the expense
/// or a traveler.
fn naming_the_missing(error: StoreError) -> AppError {
    match error {
        StoreError::NotFound(what) => AppError::not_found(&what),
        error => error.into(),
    }
}
