//! A trip as a workbook of two sheets, and back: its notes, one row a line
//! ([`note_rows`], `1_일정_노트`), and its money — settings, travelers and expenses
//! ([`money_rows`], `2_경비_정산`). A first sheet of help (`00_안내`) is written and never
//! read.
//!
//! A workbook makes a new trip ([`App::import_trip_xlsx`]) or is written over one
//! ([`App::replace_trip_from_xlsx`]); the template ([`trip_template_xlsx`]) and a trip's
//! export ([`App::export_trip_xlsx`]) are workbooks of the same shape, and a workbook
//! read and written again is the same workbook. Each row is read as the API's create of
//! its kind would be and checked by the same check: a refused row is skipped with a
//! warning, a list takes no more rows than a trip holds ([`TripList::max_rows`]), and
//! the warnings are bounded.

#[cfg(test)]
mod blank_cells;
#[cfg(test)]
mod link_tests;
mod money_rows;
mod money_settings;
mod money_values;
mod note_rows;
mod ooxml;
#[cfg(test)]
mod round_trip;
mod rows;
#[cfg(test)]
mod tests;
mod writer;

use std::sync::Arc;

use fvoci_model::{
    Block, Container, ContainerKind, TripImportResult, TripSectionKind, TripSeedLanguage,
    TripSettings, seed_trip_notes,
};
use fvoci_store::{Standing, StoreError, TripImportBundle};

use self::ooxml::{Workbook, read_workbook_sheets};
use self::rows::{
    InferBounds, Warnings, cell_at, find_col, header_map, infer_dates, infer_update_dates,
    is_blank_placeholder, is_blank_row, matches_any, shown_sheet, text_at,
};
pub use self::writer::trip_template_xlsx;
use self::writer::workbook_of;
use super::blocks::{ChangeAction, ChangeNotification, log_notification};
use super::trip_exports::file_stem_of;
use super::{App, Changes, ContainerAccess, Reached, Slot};
use crate::error::AppError;
use crate::permissions::ContainerPermission;

/// Maximum compressed `.xlsx` request payload size (32 MiB).
pub const MAX_XLSX_UPLOAD_BYTES: usize = 32 * 1024 * 1024;

/// How many times a workbook is written over a trip whose notes keep changing before
/// the conflict is answered.
const REPLACE_TRIES: u32 = 3;

/// A workbook read: the trip it gives, the lines written into its notes, and what was
/// left out.
struct ParsedWorkbook {
    bundle: TripImportBundle,
    lines: usize,
    warnings: Vec<String>,
}

/// How a workbook is read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reading {
    /// Into a new trip: a sheet it lacks is the template's.
    New,
    /// Over a trip: it must have both sheets, or it would empty what it lacks.
    Over,
}

impl App {
    /// Parses a bounded `.xlsx` workbook and creates a trip of it in `workspace_id`, in
    /// one transaction, `user_id` its admin. A workbook without notes gives the starter
    /// notes in `user_id`'s language.
    ///
    /// The import holds `slot`, one of the user's import places ([`Self::start_import`]),
    /// taken before the workbook was read off the request, until the parse has ended and
    /// the trip is stored, even when the request goes away meanwhile.
    ///
    /// # Errors
    ///
    /// Returns 413 if `bytes` exceeds [`MAX_XLSX_UPLOAD_BYTES`], 422 if the `.xlsx` file
    /// is corrupt, empty, missing a workbook, or exceeds ZIP-bomb decompression bounds,
    /// or store errors.
    pub async fn import_trip_xlsx(
        &self,
        workspace_id: &str,
        user_id: &str,
        bytes: Vec<u8>,
        fallback_title: String,
        accept_language: Option<&str>,
        slot: Slot,
    ) -> Result<TripImportResult, AppError> {
        refuse_oversized(&bytes)?;
        let slot = Arc::new(slot);
        let defaults = TripSettings {
            allow_external_geo: self.external_geo_default().await?
                == fvoci_store::ExternalGeoDefault::Allowed,
            ..TripSettings::default()
        };
        let language = self.trip_seed_language(user_id, accept_language).await?;
        let parsed = parse_off_thread(
            bytes,
            fallback_title,
            defaults,
            language,
            Reading::New,
            Arc::clone(&slot),
        )
        .await?;
        let (container, _) = self
            .store()
            .import_trip_bundle(workspace_id, user_id, &parsed.bundle)
            .await?;
        self.add_containers_to_default_category(
            user_id,
            workspace_id,
            std::slice::from_ref(&container.id),
        )
        .await?;
        drop(slot);
        let app = self.clone();
        let created = container.clone();
        self.spawn_background(async move {
            app.ws()
                .broadcast_container_change(&created.workspace_id, &created)
                .await;
        });
        Ok(result_of(container, &parsed))
    }

    /// The trip `trip_id` as `user_id` reaches it, if they may write a workbook over it:
    /// what [`Self::replace_trip_from_xlsx`] is given, checked before the workbook is read.
    ///
    /// # Errors
    ///
    /// Returns 403/404 if `user_id` may not edit the trip.
    pub async fn trip_to_write_over(
        &self,
        trip_id: &str,
        user_id: &str,
    ) -> Result<Reached, AppError> {
        let on = self.reach(user_id, trip_id).await?;
        editable_trip(&on)?;
        Ok(on)
    }

    /// Writes a workbook over the trip `on` reaches ([`Self::trip_to_write_over`]), for
    /// its editor, in one transaction under the trip's lock: its dates, currencies, rates
    /// and budget as the workbook says them, its travelers and expenses anew, and its
    /// notes — each written over the trip's note of the same section and day, the rest
    /// added and the trip's notes the workbook has none for moved to the trash. What the
    /// notes' editors typed is written first, and they are sent the new bodies. An
    /// untitled trip adopts the workbook's title (or `fallback_title` when within
    /// [`fvoci_model::TRIP_MAX_TITLE_CHARS`]); a named trip keeps its title, and every
    /// trip keeps its privacy toggles, whether it may ask the map proxy, and the
    /// settings the workbook leaves out. The import's place `slot` is held as
    /// [`App::import_trip_xlsx`] holds it.
    ///
    /// The editor is checked again where the workbook is written: one demoted or removed
    /// while it was read writes nothing.
    ///
    /// # Errors
    ///
    /// Returns 403/404 if the editor may not edit the trip, or no longer may where it is
    /// written (404), 413/422 as [`App::import_trip_xlsx`], 422 if the workbook lacks
    /// either sheet or has two of one, if a note's lines cannot be its body, or if its
    /// settings would change the home currency of a trip with a budget it does not say,
    /// and the errors of a write of whole bodies.
    pub async fn replace_trip_from_xlsx(
        &self,
        on: &Reached,
        bytes: Vec<u8>,
        fallback_title: String,
        slot: Slot,
    ) -> Result<TripImportResult, AppError> {
        refuse_oversized(&bytes)?;
        let (trip, access) = editable_trip(on)?;
        let (trip_id, user_id) = (trip.id.as_str(), on.user_id());
        let asked = Standing {
            user_id,
            workspace_role: access.actor.workspace,
            member: access.member.as_ref(),
            team_role: access.team_role,
        };
        let slot = Arc::new(slot);
        let read = self.store().read_trip(trip_id).await?;
        let language = self.trip_seed_language(user_id, None).await?;
        let parse_fallback = if trip.title.trim().is_empty()
            && fallback_title.chars().count() <= fvoci_model::TRIP_MAX_TITLE_CHARS
        {
            fallback_title
        } else {
            trip.title.clone()
        };
        let parsed = parse_off_thread(
            bytes,
            parse_fallback,
            read.settings,
            language,
            Reading::Over,
            Arc::clone(&slot),
        )
        .await?;
        let mut notes = read.notes;
        let mut tries = 0;
        let (updated, written, trashed) = loop {
            let held: Vec<String> = notes.iter().map(|note| note.id.clone()).collect();
            let rooms = held
                .iter()
                .map(|id| (id.clone(), trip_id.to_owned()))
                .collect();
            let (bundle, id) = (parsed.bundle.clone(), trip_id.to_owned());
            let (by, member) = (user_id.to_owned(), asked.member.cloned());
            let (workspace_role, team_role) = (asked.workspace_role, asked.team_role);
            let replaced = self
                .collab()
                .write_whole(self, rooms, async move |app| {
                    let asked = Standing {
                        user_id: &by,
                        workspace_role,
                        member: member.as_ref(),
                        team_role,
                    };
                    app.store()
                        .replace_trip_from_bundle(&id, &bundle, &held, asked)
                        .await
                        .map_err(|error| match error {
                            // What the workbook says of the settings is in the file, not
                            // a member of the request.
                            StoreError::Refused(refused) => AppError::unprocessable_entity(
                                format_args!("the workbook's settings are refused: {refused}"),
                            ),
                            other => other.into(),
                        })
                })
                .await;
            // A note added or deleted since the trip was read: refresh live notes so only
            // live rooms are held; if the trip itself went, `read_trip` returns 404.
            tries += 1;
            match replaced {
                Err(error) if tries < REPLACE_TRIES && matches!(error.status(), 404 | 409) => {
                    notes = self.store().read_trip(trip_id).await?.notes;
                }
                other => break other?,
            }
        };
        drop(slot);
        if updated.title != trip.title {
            let app = self.clone();
            let changed = updated.clone();
            self.spawn_background(async move {
                app.ws()
                    .broadcast_container_change(&changed.workspace_id, &changed)
                    .await;
            });
        }
        self.tell_replaced(&updated, written, trashed).await;
        Ok(result_of(updated, &parsed))
    }

    /// Tells who reads the trip of the notes a workbook wrote and trashed, and that the
    /// trip changed.
    async fn tell_replaced(&self, trip: &Container, written: Vec<Block>, trashed: Vec<Block>) {
        for note in &written {
            log_notification(ChangeNotification::Send, ChangeAction::Update, &note.id);
        }
        for note in &trashed {
            log_notification(ChangeNotification::Send, ChangeAction::Delete, &note.id);
        }
        self.tell(
            Changes::in_workspace(&trip.workspace_id)
                .changed(written)
                .deleted(trashed),
        );
        self.notify_trip_changed(&trip.workspace_id, &trip.id, "import")
            .await;
    }

    /// The trip `trip_id` as a workbook, for a reader of it: its notes as their editors
    /// have them now, its settings, travelers and expenses. Returns the file's name and
    /// its bytes.
    ///
    /// # Errors
    ///
    /// Returns 403/404 if `user_id` cannot view the trip, or store errors.
    pub async fn export_trip_xlsx(
        &self,
        trip_id: &str,
        user_id: &str,
    ) -> Result<(String, Vec<u8>), AppError> {
        let on = self.reach(user_id, trip_id).await?;
        let trip = on
            .require(ContainerPermission::View, super::trips::READ_DENIED)?
            .clone();
        if trip.kind != fvoci_model::ContainerKind::Trip {
            return Err(AppError::not_found("trip"));
        }
        self.write_container_bodies(trip_id).await?;
        let read = self.store().read_trip(trip_id).await?;
        let notes = note_rows::export_rows(&read.notes);
        let money =
            money_rows::export_rows(&trip.title, &read.settings, &read.travelers, &read.expenses);
        let bytes = workbook_of(notes, money)?;
        Ok((format!("{}.xlsx", file_stem_of(&trip.title, "trip")), bytes))
    }
}

/// The trip `on` reaches and what its writer is there, if they may edit it.
fn editable_trip(on: &Reached) -> Result<(&Container, &ContainerAccess), AppError> {
    let trip = on.require(ContainerPermission::ManageCards, super::trips::EDIT_DENIED)?;
    match on.access() {
        Some(access) if trip.kind == ContainerKind::Trip => Ok((trip, access)),
        _ => Err(AppError::not_found("trip")),
    }
}

fn refuse_oversized(bytes: &[u8]) -> Result<(), AppError> {
    if bytes.len() > MAX_XLSX_UPLOAD_BYTES {
        return Err(AppError::payload_too_large(
            u64::try_from(MAX_XLSX_UPLOAD_BYTES).unwrap_or(u64::MAX),
        ));
    }
    Ok(())
}

fn result_of(container: Container, parsed: &ParsedWorkbook) -> TripImportResult {
    let mut counts = parsed.bundle.counts();
    counts.lines = parsed.lines;
    TripImportResult {
        container,
        counts,
        warnings: parsed.warnings.clone(),
    }
}

/// Parses `bytes` on a blocking thread, which holds the import's place `slot`: a request
/// dropped meanwhile does not free it while the parse still holds the workbook's memory.
async fn parse_off_thread<S: Send + 'static>(
    bytes: Vec<u8>,
    title: String,
    defaults: TripSettings,
    language: TripSeedLanguage,
    reading: Reading,
    slot: S,
) -> Result<ParsedWorkbook, AppError> {
    let (parsed, _slot) = tokio::task::spawn_blocking(move || {
        (
            parse_workbook(&bytes, &title, defaults, language, reading),
            slot,
        )
    })
    .await
    .map_err(|err| AppError::internal(format_args!("xlsx parser task panicked: {err}")))?;
    parsed
}

/// What a sheet of a workbook is, by its name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SheetKind {
    Notes,
    Money,
}

fn sheet_kind(name: &str) -> Option<SheetKind> {
    let key = name.trim().to_lowercase();
    if matches_any(&key, &["일정", "노트", "note", "itinerary", "plan"]) {
        Some(SheetKind::Notes)
    } else if matches_any(&key, &["경비", "정산", "expense", "money", "budget"]) {
        Some(SheetKind::Money)
    } else {
        None
    }
}

fn parse_workbook(
    bytes: &[u8],
    fallback_title: &str,
    defaults: TripSettings,
    language: TripSeedLanguage,
    reading: Reading,
) -> Result<ParsedWorkbook, AppError> {
    let book = read_workbook_sheets(bytes, |name| sheet_kind(name).is_some())?;
    let sheets_of = |kind| {
        book.sheets
            .iter()
            .filter(move |sheet| sheet_kind(&sheet.name) == Some(kind))
    };
    let (notes_sheet, money_sheet) = (
        sheets_of(SheetKind::Notes).next(),
        sheets_of(SheetKind::Money).next(),
    );
    // Written over a trip, a workbook would empty what it lacks, or leave one of two
    // sheets of a kind unread.
    if reading == Reading::Over {
        if notes_sheet.is_none() || money_sheet.is_none() {
            return Err(AppError::unprocessable_entity(format_args!(
                "the workbook has no sheet {} and {}: it is no trip's",
                note_rows::SHEET_NAME,
                money_rows::SHEET_NAME
            )));
        }
        for kind in [SheetKind::Notes, SheetKind::Money] {
            if sheets_of(kind).count() > 1 {
                return Err(AppError::unprocessable_entity(format_args!(
                    "the workbook has more than one sheet of {kind:?}"
                )));
            }
        }
    }
    let mut w = Warnings::default();
    let read_notes = notes_sheet.map_or_default(|sheet| note_rows::import_notes(sheet, &mut w));
    if reading == Reading::Over
        && let Some(why) = &read_notes.unreadable
    {
        // Over a trip, a note without its body would empty the note it is written over.
        return Err(AppError::unprocessable_entity(why));
    }
    let first_note_day = read_notes
        .notes
        .iter()
        .filter(|note| note.section_kind == TripSectionKind::Day)
        .filter_map(|note| note.day_date.as_deref())
        .min();
    let money = match money_sheet {
        Some(sheet) => money_rows::import_money(sheet, defaults, reading, first_note_day, &mut w),
        None => money_rows::SheetMoney::of_settings(defaults),
    };
    warn_skipped(&book, &mut w);
    let mut settings = money.settings;
    let bounds = InferBounds {
        start: reading == Reading::New || !money.explicit_start,
        end: reading == Reading::New || !money.explicit_end,
    };
    infer_dates(&mut settings, &read_notes.notes, bounds);
    let mut settings_update = money.update;
    infer_update_dates(&mut settings_update, &read_notes.notes, bounds);
    let notes = if read_notes.notes.is_empty() {
        seed_trip_notes(
            settings.start_date.as_deref(),
            settings.end_date.as_deref(),
            language,
        )
    } else {
        read_notes.notes
    };
    let title = money
        .title
        .unwrap_or_else(|| fallback_title.trim().to_owned());
    Ok(ParsedWorkbook {
        bundle: TripImportBundle {
            title,
            settings,
            settings_update,
            travelers: money.travelers,
            notes,
            expenses: money.expenses,
        },
        lines: read_notes.lines,
        warnings: w.finish(),
    })
}

/// Warns of the sheets left unread, the sheet of help aside.
fn warn_skipped(book: &Workbook, w: &mut Warnings) {
    for name in &book.skipped {
        if !matches_any(&name.to_lowercase(), &["안내", "guide", "help"]) {
            w.push(format!("skipped unrecognized sheet: {}", shown_sheet(name)));
        }
    }
}
