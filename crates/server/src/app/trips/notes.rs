//! The notes of a trip: adding one at its place among the others, changing its title,
//! section, day and whole body, moving it, and deleting it. A note is a page of the
//! trip, written together in its room as a wiki's page is; a change of its body goes
//! around the room's document (`App::patch_block_as`), and the members are told of every
//! note written as of any block.

use fvoci_model::{Block, Body, Container, ContainerKind, NewTripNote, TripNote, TripNotePatch};

use super::EDIT_DENIED;
use crate::app::blocks::{ChangeAction, ChangeNotification, log_notification};
use crate::app::{App, Changes};
use crate::error::{AppError, OrMissing as _};
use crate::permissions::ContainerPermission;

impl App {
    /// The trip `trip_id` for an editor of it, refused in [`EDIT_DENIED`].
    pub(crate) async fn editing_trip(
        &self,
        trip_id: &str,
        user_id: &str,
    ) -> Result<Container, AppError> {
        let on = self.reach(user_id, trip_id).await?;
        let trip = on.require(ContainerPermission::ManageCards, EDIT_DENIED)?;
        if trip.kind != ContainerKind::Trip {
            return Err(AppError::not_found("trip"));
        }
        Ok(trip.clone())
    }

    /// The note `note_id` of the trip: a page at the top of it, live. Whether the asker
    /// may read the trip is the caller's to have asked.
    ///
    /// # Errors
    ///
    /// Returns a not-found error for anything but a live note of the trip.
    pub async fn trip_note_of(&self, trip_id: &str, note_id: &str) -> Result<Block, AppError> {
        let block = self.block(note_id).await.or_missing("note")?;
        if block.container_id == trip_id && fvoci_store::is_trip_note(&block) {
            Ok(block)
        } else {
            Err(AppError::not_found("note"))
        }
    }

    /// Adds a note to a trip for an editor of it, right after the note `new.after`
    /// names (or last).
    ///
    /// # Errors
    ///
    /// Returns 403/404 if `user_id` may not edit the trip, 400 if the request's shape is
    /// refused or `after` names no note of the trip, and 400 if the trip holds as many
    /// notes as it may.
    pub async fn create_trip_note(
        &self,
        trip_id: &str,
        user_id: &str,
        new: &NewTripNote,
    ) -> Result<TripNote, AppError> {
        self.create_trip_note_with_body(trip_id, user_id, new, None)
            .await
    }

    /// Adds a note to a trip with an optional initial validated [`Body`] in one transaction.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`App::create_trip_note`] or missing body-attachment errors.
    pub(crate) async fn create_trip_note_with_body(
        &self,
        trip_id: &str,
        user_id: &str,
        new: &NewTripNote,
        body: Option<Body>,
    ) -> Result<TripNote, AppError> {
        new.check_request()?;
        let trip = self.editing_trip(trip_id, user_id).await?;
        self.check_body_files(trip_id, body.as_ref()).await?;
        let note = self
            .write_tree(&trip, ChangeAction::Add, async || {
                self.store()
                    .create_trip_note(trip_id, new, body.clone(), user_id)
                    .await
            })
            .await?;
        self.notify_trip_changed(&trip.workspace_id, trip_id, "notes")
            .await;
        Ok(TripNote::from(note))
    }

    /// Changes a note of a trip for an editor of it as `patch` says: its title, section
    /// and day, its whole body (with the `readAt` it was read at), and its place.
    ///
    /// # Errors
    ///
    /// Returns 403/404 as [`App::create_trip_note`], 404 for a note that is none of the
    /// trip's, 400 if the patch's shape is refused, gives a day to a note that is no
    /// day's, or its body names a file the trip does not have, 409 if the note changed since `readAt`, and what
    /// `App::patch_block_as` returns.
    pub async fn patch_trip_note(
        &self,
        trip_id: &str,
        note_id: &str,
        user_id: &str,
        patch: TripNotePatch,
    ) -> Result<TripNote, AppError> {
        patch.check_request()?;
        let trip = self.editing_trip(trip_id, user_id).await?;
        let note = self.trip_note_of(trip_id, note_id).await?;
        self.check_body_files(trip_id, patch.body.new_body())
            .await?;
        let whole_body = if patch.body.is_keep() {
            Vec::new()
        } else {
            vec![(note.id.clone(), trip.id.clone())]
        };
        let (trip_owned, note_owned, user_owned) =
            (trip.id.clone(), note.id.clone(), user_id.to_owned());
        let written = self
            .write_blocks(vec![trip.id.clone()], whole_body, async move |app| {
                Ok(app
                    .store_telling(ChangeNotification::Send)
                    .patch_trip_note(&trip_owned, &note_owned, &patch, &user_owned)
                    .await?)
            })
            .await?;
        log_notification(
            ChangeNotification::Send,
            ChangeAction::Update,
            &written.first.id,
        );
        let first = written.first.clone();
        self.tell(Changes::in_workspace(&trip.workspace_id).changed(written.into_blocks()));
        self.notify_trip_changed(&trip.workspace_id, trip_id, "notes")
            .await;
        Ok(TripNote::from(first))
    }

    /// Deletes a note of a trip for an editor of it, with the comments on it, into the
    /// trip's trash, as a page is deleted.
    ///
    /// # Errors
    ///
    /// Returns 403/404 as [`App::patch_trip_note`], and what `App::delete_block`
    /// returns.
    pub async fn delete_trip_note(
        &self,
        trip_id: &str,
        note_id: &str,
        user_id: &str,
    ) -> Result<(), AppError> {
        let trip = self.editing_trip(trip_id, user_id).await?;
        let note = self.trip_note_of(trip_id, note_id).await?;
        self.delete_block(&note.id, user_id, ChangeNotification::Send)
            .await?;
        self.notify_trip_changed(&trip.workspace_id, trip_id, "notes")
            .await;
        Ok(())
    }
}
