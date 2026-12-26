//! What the trip tools of the MCP server do beyond the routes of a trip: a note written
//! as an agent writes a card (refused while people type in it, and kept as the token's
//! version), a trip read with what its editors typed written first, and the trips of a
//! workspace in short. None of it asks the map service.

use fvoci_model::{
    BlockType, Container, ContainerKind, TripExpense, TripNote, TripNotePatch, TripSettings,
    TripSettlementSummary, TripSnapshot, WorkspaceRole, compute_trip_settlement,
};
use fvoci_store::{BlockFilter, Previews, is_trip_note};

use super::{READ_DENIED, newest_trip_first};
use crate::app::blocks::ChangeNotification;
use crate::app::{App, Caller};
use crate::error::AppError;
use crate::permissions::ContainerPermission;

/// A trip as the list of a workspace's trips shows it.
#[derive(Debug)]
pub(crate) struct TripInShort {
    /// The trip.
    pub(crate) container: Container,
    /// Its dates and currencies.
    pub(crate) settings: TripSettings,
    /// How many notes it has.
    pub(crate) notes: usize,
    /// How many expenses it has.
    pub(crate) expenses: usize,
}

impl App {
    /// The trips of `workspace_id` that `user_id`, of `role` there, reads, the newest
    /// first and without templates: of all of them, `limit` after the first `skipped`,
    /// and how many there are. One deleted while they are read is left out.
    ///
    /// # Errors
    ///
    /// Returns the store's error.
    pub(crate) async fn trips_in_short(
        &self,
        (user_id, role): (&str, WorkspaceRole),
        workspace_id: &str,
        (skipped, limit): (usize, usize),
    ) -> Result<(Vec<TripInShort>, usize), AppError> {
        let mut trips = self
            .readable_workspace_containers(user_id, workspace_id, role)
            .await?;
        trips.retain(|trip| trip.kind == ContainerKind::Trip && !trip.is_template);
        newest_trip_first(&mut trips);
        let total = trips.len();
        let mut listed = Vec::with_capacity(limit.min(total));
        for container in trips.into_iter().skip(skipped).take(limit) {
            match self.trip_in_short(container).await {
                Ok(trip) => listed.push(trip),
                Err(error) if error.is_not_found() => {}
                Err(error) => return Err(error),
            }
        }
        Ok((listed, total))
    }

    async fn trip_in_short(&self, container: Container) -> Result<TripInShort, AppError> {
        let records = self.store().read_trip_records(&container.id).await?;
        let pages = BlockFilter::container(&container.id).with_type(BlockType::Page);
        let notes = self
            .store()
            .get_listed_blocks(&pages, Previews::Without)
            .await?
            .iter()
            .filter(|listed| is_trip_note(&listed.block))
            .count();
        Ok(TripInShort {
            container,
            settings: records.settings,
            notes,
            expenses: records.expenses.len(),
        })
    }

    /// The trip as [`App::trip_snapshot`] reads it, with what the editors of its notes
    /// typed written first, so that what is added to a note is in it.
    ///
    /// # Errors
    ///
    /// As [`App::trip_snapshot`], and the errors of writing the notes' bodies.
    pub(crate) async fn trip_snapshot_now(
        &self,
        trip_id: &str,
        user_id: &str,
    ) -> Result<TripSnapshot, AppError> {
        self.reach(user_id, trip_id)
            .await?
            .require(ContainerPermission::View, READ_DENIED)?;
        self.write_container_bodies(trip_id).await?;
        self.trip_snapshot(trip_id, user_id).await
    }

    /// The note `note_id` of the trip as it is now, what its editors typed written
    /// first. Whether the asker may read the trip is the caller's to have asked.
    ///
    /// # Errors
    ///
    /// As [`App::trip_note_of`], and the errors of writing the note's body.
    pub(crate) async fn trip_note_now(
        &self,
        trip_id: &str,
        note_id: &str,
    ) -> Result<TripNote, AppError> {
        self.trip_note_of(trip_id, note_id).await?;
        self.collab()
            .write_bodies(self, &[note_id.to_owned()])
            .await?;
        self.trip_note_of(trip_id, note_id)
            .await
            .map(TripNote::from)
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

    /// The expenses of the trip for an editor of it: what an expense that is changed in
    /// part is read from.
    ///
    /// # Errors
    ///
    /// Returns 403/404 if `user_id` may not edit the trip, and the store's error.
    pub(crate) async fn trip_expenses_for_editor(
        &self,
        trip_id: &str,
        user_id: &str,
    ) -> Result<(TripSettings, Vec<TripExpense>), AppError> {
        self.editing_trip(trip_id, user_id).await?;
        let records = self.store().read_trip_records(trip_id).await?;
        Ok((records.settings, records.expenses))
    }

    /// Who owes whom on the trip now, for a reader of it.
    ///
    /// # Errors
    ///
    /// Returns 403/404 if `user_id` cannot view the trip, and the store's error.
    pub(crate) async fn trip_settlement_now(
        &self,
        trip_id: &str,
        user_id: &str,
    ) -> Result<TripSettlementSummary, AppError> {
        self.reach(user_id, trip_id)
            .await?
            .require(ContainerPermission::View, READ_DENIED)?;
        let records = self.store().read_trip_records(trip_id).await?;
        Ok(compute_trip_settlement(
            &records.settings,
            &records.travelers,
            &records.expenses,
        ))
    }
}
