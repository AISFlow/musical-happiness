//! Application-layer operations for `ContainerKind::Trip`: the trip read whole for its
//! members and for a public link, its settings and travelers, a new trip with the notes
//! it starts with, and the `tripChanged` broadcast of shared organizations. The notes
//! are in `notes`, the expenses in `expenses`.

mod expenses;
mod notes;

use fvoci_model::{
    Container, ContainerKind, NewTripTraveler, SharedTripSnapshot, TripExpense, TripNote,
    TripSeedLanguage, TripSettings, TripSettingsUpdate, TripSnapshot, TripTraveler,
    TripTravelerPatch, WorkspaceRole, compute_trip_settlement, seed_trip_notes,
};
use fvoci_store::ExternalGeoDefault;

use super::App;
use super::containers::CreatorMembership;
use super::language::Language;
use super::trip_exports::places_off_thread;
use crate::error::{AppError, OrMissing as _};
use crate::permissions::ContainerPermission;

/// Denial text for reading a trip container.
pub(super) const READ_DENIED: &str = "access denied to trip";
/// Denial text for modifying a trip container's notes, expenses or settings.
pub(super) const EDIT_DENIED: &str = "access denied to edit trip";

/// Puts trips in the order [`App::list_trips`] lists them: `(createdAt DESC, id ASC)`.
pub(super) fn newest_trip_first(trips: &mut [Container]) {
    trips.sort_by(|a, b| {
        b.created_at
            .cmp(&a.created_at)
            .then_with(|| a.id.cmp(&b.id))
    });
}

/// What a new trip starts with: its dates, and the language of its starter notes (the
/// language of its maker, as their settings or the request say, if `None`).
#[derive(Debug, Clone, Default)]
pub struct TripStart {
    /// The first day (`YYYY-MM-DD`).
    pub start_date: Option<String>,
    /// The last day (`YYYY-MM-DD`).
    pub end_date: Option<String>,
    /// The request's `Accept-Language`.
    pub accept_language: Option<String>,
}

impl App {
    /// Creates a trip as [`App::create_container_with_admin`] does, starting as `start`
    /// says: its dates, and the language of its starter notes.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`App::create_container`].
    pub async fn create_trip_with_admin(
        &self,
        container: Container,
        user_id: &str,
        start: TripStart,
    ) -> Result<Container, AppError> {
        self.create_container_as(container, user_id, CreatorMembership::Admin, Some(start))
            .await
    }

    /// Lists the `ContainerKind::Trip` containers `user_id` reads in `workspace_id` as `role`,
    /// ordered by `(createdAt DESC, id ASC)`: those it is on and, unless it is a guest, the
    /// open ones, read as every other kind is ([`App::readable_workspace_containers`]).
    ///
    /// # Errors
    ///
    /// Returns the store's error if listing fails.
    pub async fn list_trips(
        &self,
        user_id: &str,
        workspace_id: &str,
        role: WorkspaceRole,
    ) -> Result<Vec<Container>, AppError> {
        let mut trips: Vec<Container> = self
            .readable_workspace_containers(user_id, workspace_id, role)
            .await?
            .into_iter()
            .filter(|c| c.kind == ContainerKind::Trip)
            .collect();
        newest_trip_first(&mut trips);
        Ok(trips)
    }

    /// Gives a trip just made its settings and starter notes ([`seed_trip_notes`]): the
    /// map proxy allowed in a shared organization and not in a personal space.
    pub(super) async fn init_trip(
        &self,
        trip: &Container,
        user_id: &str,
        start: &TripStart,
    ) -> Result<(), AppError> {
        let external_geo = self.external_geo_default().await?;
        let language = self
            .trip_seed_language(user_id, start.accept_language.as_deref())
            .await?;
        let (from, until) = (start.start_date.as_deref(), start.end_date.as_deref());
        let seeds = seed_trip_notes(from, until, language);
        self.store()
            .init_trip(&trip.id, external_geo, (from, until), &seeds, user_id)
            .await?;
        Ok(())
    }

    /// Whether a new trip may ask the map proxy: in a shared organization, and not in a
    /// personal space.
    pub(super) async fn external_geo_default(&self) -> Result<ExternalGeoDefault, AppError> {
        Ok(if self.store().is_own_space().await? {
            ExternalGeoDefault::Blocked
        } else {
            ExternalGeoDefault::Allowed
        })
    }

    /// The language the starter notes of `user_id`'s new trip are written in.
    pub(super) async fn trip_seed_language(
        &self,
        user_id: &str,
        accept_language: Option<&str>,
    ) -> Result<TripSeedLanguage, AppError> {
        Ok(match self.language_for(user_id, accept_language).await? {
            Language::Korean => TripSeedLanguage::Korean,
            Language::English => TripSeedLanguage::English,
        })
    }

    /// The trip read whole for a reader of it, in one statement: its notes as last
    /// stored, the places they name and each day's route, its expenses and settlement
    /// with the budget, and whether it may ask the map proxy.
    ///
    /// # Errors
    ///
    /// Returns 403/404 if `user_id` cannot view the trip, or store errors.
    pub async fn trip_snapshot(
        &self,
        container_id: &str,
        user_id: &str,
    ) -> Result<TripSnapshot, AppError> {
        let on = self.reach(user_id, container_id).await?;
        let container = on.require(ContainerPermission::View, READ_DENIED)?.clone();
        let read = self.store().read_trip(container_id).await?;
        let (notes, plan) = places_off_thread(read.notes).await?;
        let settlement = compute_trip_settlement(&read.settings, &read.travelers, &read.expenses);
        let geo_status = self.trip_geo_status(&read.settings).await?;
        Ok(TripSnapshot {
            container,
            settings: read.settings,
            travelers: read.travelers,
            notes,
            extracted_places: plan.places,
            day_summaries: plan.days,
            expenses: read.expenses,
            settlement,
            geo_status,
        })
    }

    /// The trip as a verified public link shows it (`GET /shared/{id}/trip`), with what
    /// its notes' editors typed written first: no user's identifier, no external map
    /// request, and what `shareHideExpenses` and `shareHideSensitiveNotes` hide left out
    /// (`shared_notes`, `shared_expenses`).
    ///
    /// # Errors
    ///
    /// Returns 404 if `container_id` is not a live `Trip`, or store errors.
    pub async fn shared_trip_snapshot(
        &self,
        container_id: &str,
    ) -> Result<SharedTripSnapshot, AppError> {
        let mut container = self
            .store()
            .get_container(container_id)
            .await
            .or_missing("trip")?;
        if container.kind != ContainerKind::Trip {
            return Err(AppError::not_found("trip"));
        }
        container.workspace_id.clear();
        container.created_by.clear();
        container.modified_by.clear();
        self.write_container_bodies(container_id).await?;
        let mut read = self.store().read_trip(container_id).await?;
        for traveler in &mut read.travelers {
            traveler.user_id = None;
        }
        let notes = shared_notes(read.notes, &read.settings);
        let (notes, plan) = places_off_thread(notes).await?;
        let (expenses, settlement) = if read.settings.share_hide_expenses {
            read.settings.budget_home_minor = None;
            read.settings.exchange_rates.clear();
            (Vec::new(), None)
        } else {
            let summary = compute_trip_settlement(&read.settings, &read.travelers, &read.expenses);
            (
                shared_expenses(read.expenses, &read.settings),
                Some(summary),
            )
        };
        Ok(SharedTripSnapshot {
            container,
            settings: read.settings,
            travelers: read.travelers,
            notes,
            extracted_places: plan.places,
            day_summaries: plan.days,
            expenses,
            settlement,
        })
    }

    /// Whether a public link on trip `container_id` exposes `file_id`: nothing when
    /// `shareHideSensitiveNotes` is on, otherwise files shown by live notes and (unless
    /// `shareHideExpenses` is on) receipts attached to expenses.
    ///
    /// # Errors
    ///
    /// Returns 404 if `container_id` is not a live `Trip`, or store errors.
    pub async fn shared_trip_shows_file(
        &self,
        container_id: &str,
        file_id: &str,
    ) -> Result<bool, AppError> {
        let settings = self.store().get_trip_settings(container_id).await?;
        if settings.share_hide_sensitive_notes {
            return Ok(false);
        }
        self.write_container_bodies(container_id).await?;
        let read = self.store().read_trip(container_id).await?;
        if read.settings.share_hide_sensitive_notes {
            return Ok(false);
        }
        let in_notes = read
            .notes
            .iter()
            .filter_map(|note| note.body.as_ref())
            .any(|body| body.file_ids().contains(&file_id));
        if in_notes {
            return Ok(true);
        }
        if read.settings.share_hide_expenses {
            return Ok(false);
        }
        Ok(read
            .expenses
            .iter()
            .any(|expense| expense.file_ids.iter().any(|id| id == file_id)))
    }

    /// Broadcasts `tripChanged` to workspace listeners ONLY when the handle belongs to a
    /// shared organization (`OrgKind::Shared`); personal spaces never broadcast.
    pub(super) async fn notify_trip_changed(
        &self,
        workspace_id: &str,
        container_id: &str,
        area: &'static str,
    ) {
        let is_personal = match self.store().is_own_space().await {
            Ok(personal) => personal,
            Err(error) => {
                tracing::debug!(%error, "could not check org kind before trip broadcast");
                return;
            }
        };
        if is_personal {
            return;
        }
        let app = self.clone();
        let workspace_id = workspace_id.to_owned();
        let container_id = container_id.to_owned();
        self.spawn_background(async move {
            app.ws()
                .broadcast_trip_change(&workspace_id, &container_id, area)
                .await;
        });
    }

    /// Verifies `permission` on `container_id` and returns its `workspace_id`.
    async fn require_trip(
        &self,
        container_id: &str,
        user_id: &str,
        permission: ContainerPermission,
        denial: &str,
    ) -> Result<String, AppError> {
        let on = self.reach(user_id, container_id).await?;
        let container = on.require(permission, denial)?;
        Ok(container.workspace_id.clone())
    }

    /// Updates `trip_settings` for `container_id`.
    ///
    /// # Errors
    ///
    /// Returns 400 on invalid settings, 403/404 on access denial, or store errors.
    pub async fn put_trip_settings(
        &self,
        container_id: &str,
        user_id: &str,
        update: &TripSettingsUpdate,
    ) -> Result<TripSettings, AppError> {
        let ws = self
            .require_trip(
                container_id,
                user_id,
                ContainerPermission::ManageCards,
                EDIT_DENIED,
            )
            .await?;
        let saved = self.store().put_trip_settings(container_id, update).await?;
        self.notify_trip_changed(&ws, container_id, "settings")
            .await;
        Ok(saved)
    }

    /// Lists travelers of `container_id`.
    ///
    /// # Errors
    ///
    /// Returns 403/404 on access denial, or store errors.
    pub async fn list_trip_travelers(
        &self,
        container_id: &str,
        user_id: &str,
    ) -> Result<Vec<TripTraveler>, AppError> {
        self.require_trip(
            container_id,
            user_id,
            ContainerPermission::View,
            READ_DENIED,
        )
        .await?;
        Ok(self.store().list_trip_travelers(container_id).await?)
    }

    /// Adds a traveler to `container_id`.
    ///
    /// # Errors
    ///
    /// Returns 400 on invalid input, 403/404 on access denial, or store errors.
    pub async fn create_trip_traveler(
        &self,
        container_id: &str,
        user_id: &str,
        input: &NewTripTraveler,
    ) -> Result<TripTraveler, AppError> {
        let ws = self
            .require_trip(
                container_id,
                user_id,
                ContainerPermission::ManageCards,
                EDIT_DENIED,
            )
            .await?;
        let saved = self
            .store()
            .create_trip_traveler(container_id, input)
            .await?;
        self.notify_trip_changed(&ws, container_id, "travelers")
            .await;
        Ok(saved)
    }

    /// Updates a traveler of `container_id`.
    ///
    /// # Errors
    ///
    /// Returns 400 on invalid patch, 403/404 on denial or missing traveler, or store errors.
    pub async fn patch_trip_traveler(
        &self,
        container_id: &str,
        traveler_id: &str,
        user_id: &str,
        patch: &TripTravelerPatch,
    ) -> Result<TripTraveler, AppError> {
        let ws = self
            .require_trip(
                container_id,
                user_id,
                ContainerPermission::ManageCards,
                EDIT_DENIED,
            )
            .await?;
        let saved = self
            .store()
            .patch_trip_traveler(container_id, traveler_id, patch)
            .await?;
        self.notify_trip_changed(&ws, container_id, "travelers")
            .await;
        Ok(saved)
    }

    /// Deletes a traveler of `container_id`.
    ///
    /// # Errors
    ///
    /// Returns 403/404 on denial or missing traveler, or store errors.
    pub async fn delete_trip_traveler(
        &self,
        container_id: &str,
        traveler_id: &str,
        user_id: &str,
    ) -> Result<(), AppError> {
        let ws = self
            .require_trip(
                container_id,
                user_id,
                ContainerPermission::ManageCards,
                EDIT_DENIED,
            )
            .await?;
        self.store()
            .delete_trip_traveler(container_id, traveler_id)
            .await?;
        self.notify_trip_changed(&ws, container_id, "travelers")
            .await;
        Ok(())
    }
}

/// The notes a public link shows: without who wrote them, the users their mentions name,
/// or what their references point at; where `settings` hide what is sensitive
/// (`shareHideSensitiveNotes`), also without the overview, and without the images and
/// files of any note.
pub(crate) fn shared_notes(notes: Vec<TripNote>, settings: &TripSettings) -> Vec<TripNote> {
    let sensitive = settings.share_hide_sensitive_notes;
    notes
        .into_iter()
        .filter(|note| !(sensitive && note.section_kind == fvoci_model::TripSectionKind::Overview))
        .map(|mut note| {
            note.created_by.clear();
            note.modified_by.clear();
            note.body = note.body.and_then(|mut body| {
                body.clear_mentions();
                body.clear_references_but(&std::collections::HashSet::new());
                if sensitive {
                    body.with_files_renamed(|_| None)
                } else {
                    Some(body)
                }
            });
            note
        })
        .collect()
}

/// The expenses a public link shows: where `settings` hide what is sensitive, without
/// their notes and receipts.
pub(crate) fn shared_expenses(
    mut expenses: Vec<TripExpense>,
    settings: &TripSettings,
) -> Vec<TripExpense> {
    if settings.share_hide_sensitive_notes {
        for expense in &mut expenses {
            expense.notes.clear();
            expense.file_ids.clear();
        }
    }
    expenses
}
