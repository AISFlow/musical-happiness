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

mod money_rows;
mod money_values;
mod note_rows;
mod ooxml;
#[cfg(test)]
mod round_trip;
mod rows;
#[cfg(test)]
mod tests;
mod writer;

use fvoci_model::{
    Block, Container, TripImportResult, TripSectionKind, TripSeedLanguage, TripSettings,
    seed_trip_notes, shown_name,
};
use fvoci_store::TripImportBundle;

use self::ooxml::{Workbook, read_workbook_sheets};
use self::rows::{Warnings, cell_at, find_col, header_map, matches_any, text_at};
use self::writer::{Cell, Sheet, write_workbook};
use super::blocks::{ChangeAction, ChangeNotification, log_notification};
use super::trip_exports::file_stem_of;
use super::{App, Changes};
use crate::error::AppError;
use crate::permissions::ContainerPermission;

/// Maximum compressed `.xlsx` request payload size (32 MiB).
pub const MAX_XLSX_UPLOAD_BYTES: usize = 32 * 1024 * 1024;

/// The sheet of help, which the importer does not read.
/// How many times a workbook is written over a trip whose notes keep changing before
/// the conflict is answered.
const REPLACE_TRIES: u32 = 3;

const GUIDE_SHEET: &str = "00_안내";

/// What the sheet of help says, a row a line.
const GUIDE_LINES: [&str; 12] = [
    "fvoci 여행 양식 · fvoci trip workbook",
    "",
    "1_일정_노트: 첫 칸(구분/날짜)에 개요, 날짜(2026-07-10), Day, 후보를 쓴 줄이 노트를 시작합니다. 그 줄의 '장소 또는 내용'이 노트 제목입니다.",
    "  그 아래 첫 칸이 빈 줄 하나가 노트의 한 줄입니다: 시각(09:00), 장소 또는 내용, 지도 링크나 좌표(35.6586, 139.7454), 체크(Y/N이면 체크리스트), 메모.",
    "2_경비_정산: 위의 설정(여행 이름, 시작일, 종료일, 기준 통화, 여행 통화, 환율 JPY=9.1, 예산), '동행자' 아래 동행자, '날짜 | 내역 | …' 아래 경비.",
    "  금액은 그 통화의 단위로(1234.50), 결제자와 분담 상세는 동행자 이름으로 씁니다: 균등은 'A; B', 금액 지정은 'A=10.00; B=5.00'.",
    "",
    "1_일정_노트: a row whose first cell is 개요/overview, a date, Day or 후보/Plan B starts a note; its third cell is the note's title.",
    "  Each row below it with an empty first cell is a line of the note: time, place or text, map link or coordinates, check (Y/N makes a checklist), memo.",
    "2_경비_정산: the settings first, travelers under '동행자', expenses under the '날짜 | 내역 | …' header; amounts in the currency's units.",
    "",
    "가져오기는 이 안내 시트를 읽지 않습니다 · Importing never reads this sheet.",
];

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
    /// The import takes one of the user's import places ([`Self::start_import`]) and
    /// holds it until the parse has ended and the trip is stored, even when the request
    /// goes away meanwhile.
    ///
    /// # Errors
    ///
    /// Returns 413 if `bytes` exceeds [`MAX_XLSX_UPLOAD_BYTES`], 429 if the user or the
    /// server has as many imports running as it may, 422 if the `.xlsx` file is corrupt,
    /// empty, missing a workbook, or exceeds ZIP-bomb decompression bounds, or store errors.
    pub async fn import_trip_xlsx(
        &self,
        workspace_id: &str,
        user_id: &str,
        bytes: Vec<u8>,
        fallback_title: String,
        accept_language: Option<&str>,
    ) -> Result<TripImportResult, AppError> {
        refuse_oversized(&bytes)?;
        let slot = self.start_import(user_id)?;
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
            slot,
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
        let app = self.clone();
        let created = container.clone();
        self.spawn_background(async move {
            app.ws()
                .broadcast_container_change(&created.workspace_id, &created)
                .await;
        });
        Ok(result_of(container, &parsed))
    }

    /// Writes a workbook over the trip `trip_id` for an editor of it, in one transaction
    /// under the trip's lock: its dates, currencies, rates and budget, its travelers and
    /// expenses anew, and its notes — each written over the trip's note of the same
    /// section and day, the rest added and the trip's notes the workbook has none for
    /// moved to the trash. What the notes' editors typed is written first, and they are
    /// sent the new bodies. The trip keeps its title, its privacy toggles and whether it
    /// may ask the map proxy.
    ///
    /// # Errors
    ///
    /// Returns 403/404 if `user_id` may not edit the trip, 413/429/422 as
    /// [`App::import_trip_xlsx`], 422 if the workbook lacks either sheet, and the errors
    /// of a write of whole bodies.
    pub async fn replace_trip_from_xlsx(
        &self,
        trip_id: &str,
        user_id: &str,
        bytes: Vec<u8>,
    ) -> Result<TripImportResult, AppError> {
        refuse_oversized(&bytes)?;
        let trip = self.editing_trip(trip_id, user_id).await?;
        let slot = self.start_import(user_id)?;
        let read = self.store().read_trip(trip_id).await?;
        let language = self.trip_seed_language(user_id, None).await?;
        let parsed = parse_off_thread(
            bytes,
            trip.title.clone(),
            read.settings,
            language,
            Reading::Over,
            slot,
        )
        .await?;
        let mut notes = read.notes;
        let mut tries = 0;
        let (written, trashed) = loop {
            let held: Vec<String> = notes.iter().map(|note| note.id.clone()).collect();
            let rooms = held
                .iter()
                .map(|id| (id.clone(), trip_id.to_owned()))
                .collect();
            let (bundle, id, by) = (
                parsed.bundle.clone(),
                trip_id.to_owned(),
                user_id.to_owned(),
            );
            let replaced = self
                .collab()
                .write_whole(self, rooms, async move |app| {
                    Ok(app
                        .store()
                        .replace_trip_from_bundle(&id, &bundle, &held, &by)
                        .await?)
                })
                .await;
            // A note added since the trip was read: read its notes again, so that its
            // room is held too.
            tries += 1;
            match replaced {
                Err(error) if tries < REPLACE_TRIES && error.status() == 409 => {
                    notes = self.store().read_trip(trip_id).await?.notes;
                }
                other => break other?,
            }
        };
        self.tell_replaced(&trip, written, trashed).await;
        Ok(result_of(trip, &parsed))
    }

    /// Tells who reads the trip of the notes a workbook wrote and trashed, and that the
    /// trip changed.
    async fn tell_replaced(&self, trip: &Container, written: Vec<Block>, trashed: Vec<Block>) {
        for note in written.iter().chain(&trashed) {
            log_notification(ChangeNotification::Send, ChangeAction::Update, &note.id);
        }
        let changed = written.into_iter().chain(trashed);
        self.tell(Changes::in_workspace(&trip.workspace_id).changed(changed));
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

/// The template: the sheet of help, an overview, one day and the Plan B, and the money
/// sheet's settings, travelers and expenses headers.
///
/// # Errors
///
/// Returns an internal error if the archive cannot be written.
pub fn trip_template_xlsx() -> Result<Vec<u8>, AppError> {
    let seeds = seed_trip_notes(None, None, TripSeedLanguage::Korean);
    let notes: Vec<fvoci_model::TripNote> = seeds
        .into_iter()
        .map(|seed| {
            fvoci_model::TripNote::from(Block {
                title: seed.title,
                fields: fvoci_model::note_field_map(seed.section_kind, seed.day_date.as_deref()),
                body: seed.body,
                ..Block::default()
            })
        })
        .collect();
    let mut note_sheet = note_rows::export_rows(&notes);
    let day = note_sheet
        .iter()
        .position(|row| row.first() == Some(&Cell::text("Day")))
        .map_or(note_sheet.len(), |at| at + 1);
    note_sheet.insert(
        day,
        vec![
            Cell::Empty,
            Cell::text("09:00"),
            Cell::text("도쿄 타워"),
            Cell::text("35.6586, 139.7454"),
            Cell::Empty,
            Cell::text("입장권 예매"),
        ],
    );
    let settings = TripSettings::default();
    let money = money_rows::export_rows("", &settings, &[], &[]);
    workbook_of(note_sheet, money)
}

/// A workbook of the sheet of help and the two sheets of `notes` and `money` rows.
fn workbook_of(notes: Vec<Vec<Cell>>, money: Vec<Vec<Cell>>) -> Result<Vec<u8>, AppError> {
    let guide = GUIDE_LINES
        .iter()
        .map(|line| vec![Cell::text(*line)])
        .collect();
    write_workbook(&[
        Sheet {
            name: GUIDE_SHEET.to_owned(),
            widths: vec![120],
            rows: guide,
        },
        Sheet {
            name: note_rows::SHEET_NAME.to_owned(),
            widths: vec![14, 8, 36, 32, 10, 30],
            rows: notes,
        },
        Sheet {
            name: money_rows::SHEET_NAME.to_owned(),
            widths: vec![16, 24, 10, 12, 14, 8, 12, 28, 30],
            rows: money,
        },
    ])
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
    let sheet_of = |kind| {
        book.sheets
            .iter()
            .find(|sheet| sheet_kind(&sheet.name) == Some(kind))
    };
    let (notes_sheet, money_sheet) = (sheet_of(SheetKind::Notes), sheet_of(SheetKind::Money));
    if reading == Reading::Over && (notes_sheet.is_none() || money_sheet.is_none()) {
        return Err(AppError::unprocessable_entity(format_args!(
            "the workbook has no sheet {} and {}: it is no trip's",
            note_rows::SHEET_NAME,
            money_rows::SHEET_NAME
        )));
    }
    let mut w = Warnings::default();
    let read_notes = notes_sheet
        .map(|sheet| note_rows::import_notes(sheet, &mut w))
        .unwrap_or_default();
    let money = match money_sheet {
        Some(sheet) => money_rows::import_money(sheet, defaults, &mut w),
        None => money_rows::SheetMoney::of_settings(defaults),
    };
    warn_skipped(&book, &mut w);
    let mut settings = money.settings;
    infer_dates(&mut settings, &read_notes.notes);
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
            title: if title.is_empty() {
                "Imported Trip".to_owned()
            } else {
                title
            },
            settings,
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
            w.push(format!("skipped unrecognized sheet: {}", shown_name(name)));
        }
    }
}

/// The trip's dates, where the money sheet gives none, from the days of its notes.
fn infer_dates(settings: &mut TripSettings, notes: &[fvoci_model::TripNoteSeed]) {
    let days = notes
        .iter()
        .filter(|note| note.section_kind == TripSectionKind::Day)
        .filter_map(|note| note.day_date.as_deref());
    let (first, last) = days.fold(
        (None, None),
        |(min, max): (Option<&str>, Option<&str>), day| {
            (
                Some(min.map_or(day, |min| min.min(day))),
                Some(max.map_or(day, |max| max.max(day))),
            )
        },
    );
    if settings.start_date.is_none() {
        settings.start_date = first.map(str::to_owned);
    }
    if settings.end_date.is_none() {
        settings.end_date = last.map(str::to_owned);
    }
}
