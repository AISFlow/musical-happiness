//! The trips in the member's own download: each live note they wrote a Markdown file in
//! `notes/` (its section, day and order in the front matter), in any trip; and, of a
//! trip they made and read, `trip.json` with the trip's parts as the contract has them:
//! its settings (dates, currencies, rates and budget), its travelers, each of their
//! notes with the places its body names and, for a day, the route they make (estimated
//! offline, as a trip's own exports are: nothing asks the map proxy), and its expenses
//! with their splits. Another member's trip, or one the member no longer reads, has no
//! `trip.json`, and another member's note is in no archive but its writer's.
//!
//! The settings, travelers and expenses are read in one statement, so that every
//! expense, its splits and the travelers they name are of one moment, and held whole as
//! `getTrip` holds them; and a note's line in `trip.json` is made from the row its
//! Markdown is made from, so that the two never tell of different notes. The notes are
//! read once, a page at a time, and listed in `trip.json` in the trip's order (`order`,
//! then `id`), as `getTrip` lists them.

use std::collections::HashMap;

use fvoci_model::{
    Block, BlockType, ContainerKind, NotePlace, PAGE_ORDER_FIELD, TRIP_DAY_DATE_FIELD,
    TRIP_SECTION_FIELD, TripDaySummary, TripNote, TripSectionKind, extract_trip_note_places,
    note_fields,
};
use fvoci_store::personal_export::{ExportedContainer, TripRecords};
use serde::Serialize;

use super::Space;
use super::frame::Frame;
use super::json::{to_json, write_item};
use super::markdown::{HeadedFile, MarkdownFile, MarkdownFolder, field_lines, quoted};
use super::pages::{BlockPages, Written};
use crate::app::App;
use crate::app::export::ArchiveWriter;
use crate::app::trip_exports::file_label;
use crate::error::AppError;

/// What the download counts of one trip.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct TripCount {
    pub(super) notes: u64,
    pub(super) places: u64,
    pub(super) travelers: u64,
    pub(super) expenses: u64,
    /// Whether its `trip.json` was written.
    pub(super) json: bool,
}

/// The trip at the head of its `trip.json`.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct TripHead<'a> {
    id: &'a str,
    title: &'a str,
    kind: ContainerKind,
}

/// A note in `trip.json`: what the contract gives of it but its body, which is its
/// Markdown file, with the places its body names and, for a day, their route.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct NoteLine {
    id: String,
    title: String,
    section_kind: TripSectionKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    day_date: Option<String>,
    order: String,
    tasks_total: u32,
    tasks_done: u32,
    created_by: String,
    modified_by: String,
    created_at: i64,
    updated_at: i64,
    places: Vec<NotePlace>,
    #[serde(skip_serializing_if = "Option::is_none")]
    route: Option<TripDaySummary>,
}

impl From<TripNote> for NoteLine {
    /// The line of `note`, its places read here, as its Markdown is: one body at a time,
    /// on the thread that writes the archive. Its body goes with it.
    fn from(note: TripNote) -> Self {
        let plan = extract_trip_note_places(std::slice::from_ref(&note));
        Self {
            id: note.id,
            title: note.title,
            section_kind: note.section_kind,
            day_date: note.day_date,
            order: note.order,
            tasks_total: note.tasks_total,
            tasks_done: note.tasks_done,
            created_by: note.created_by,
            modified_by: note.modified_by,
            created_at: note.created_at,
            updated_at: note.updated_at,
            places: plan.places.into_iter().map(|place| place.place).collect(),
            route: plan.days.into_iter().next(),
        }
    }
}

/// The Markdown file of a page of the trip titled `trip`, if it is one of its notes: a
/// page at the top, named and headed by its title, or as a file names an untitled day
/// ([`file_label`], its place among the trip's days in `places`). `trip` is empty while
/// the trip's frame is withheld.
fn note_file(page: &Block, trip: &str, places: &HashMap<String, u32>) -> Option<HeadedFile> {
    if !page.parent_id.is_empty() {
        return None;
    }
    let mut front = vec![("id", quoted(&page.id))];
    front.extend(field_lines(
        page,
        &[
            ("section", TRIP_SECTION_FIELD),
            ("dayDate", TRIP_DAY_DATE_FIELD),
            ("order", PAGE_ORDER_FIELD),
        ],
    ));
    let (section, day) = note_fields(&page.fields);
    let place = places.get(&page.id).copied().unwrap_or_default();
    let label = file_label(trip, &page.title, section, day.as_deref(), place);
    Some(HeadedFile {
        heading: Some(label.clone()),
        file: MarkdownFile { stem: label, front },
    })
}

impl App {
    /// Writes the trip `container` (of the workspace `space`) into the folder `dir`: the
    /// Markdown of the notes the member wrote a page at a time, then, if they made the
    /// trip and `frame` shows it, at the start and after the notes alike, its
    /// `trip.json`. Its settings, travelers and expenses are held whole as every read of
    /// a trip holds them (at most 200 travelers and 5,000 expenses, with their splits),
    /// and the notes' lines without their bodies (at most 200). Nothing if the trip they made went to the trash since the run listed
    /// it; its notes written so far and no `trip.json` if it stops being held while it
    /// is written.
    pub(super) async fn archive_trip(
        &self,
        writer: &mut ArchiveWriter,
        space: Space<'_>,
        (container, frame): (&ExportedContainer, &mut Frame),
        dir: &str,
    ) -> Result<Option<Written<TripCount>>, AppError> {
        let made = container.created_by.as_deref() == Some(space.run.user_id());
        let records = if *frame == Frame::Shown && made {
            match self.store().read_trip_records(&container.id).await {
                Ok(records) => Some(records),
                Err(error) if error.is_not_found() => return Ok(None),
                Err(error) => return Err(error.into()),
            }
        } else {
            None
        };
        let mut folder = MarkdownFolder::new(format!("{dir}/notes"), "untitled");
        let mut lines = Vec::new();
        let mut pages = BlockPages::new(space, &container.id, BlockType::Page, frame);
        let places = self.store().trip_day_places(&container.id).await?;
        while let Some(page) = pages.next(self).await? {
            // The trip's title names an untitled note only while its frame is shown.
            let trip = pages.frame().shows(container.title.as_str()).unwrap_or("");
            for block in page {
                let Some(file) = note_file(&block, trip, &places) else {
                    continue;
                };
                folder
                    .write(self, writer, space, &container.id, &block, file)
                    .await?;
                lines.push(NoteLine::from(TripNote::from(block)));
            }
        }
        // Read while the member held its frame, and written only if they still do.
        let shown = records.is_some()
            && !pages.stopped()
            && pages.frame_now(self).await? == Some(Frame::Shown);
        let Some(records) = records.filter(|_| shown) else {
            let notes = u64::try_from(lines.len()).map_err(AppError::internal)?;
            return Ok(Some(pages.written(TripCount {
                notes,
                ..TripCount::default()
            })));
        };
        lines.sort_by(|a, b| a.order.cmp(&b.order).then_with(|| a.id.cmp(&b.id)));
        let count = write_trip_json(
            writer,
            &format!("{dir}/trip.json"),
            container,
            &records,
            &lines,
        )
        .await?;
        Ok(Some(pages.written(count)))
    }
}

/// Writes `trip.json` of the trip `container`: its `records` and its notes' `lines`;
/// gives what it counts.
async fn write_trip_json(
    writer: &mut ArchiveWriter,
    path: &str,
    container: &ExportedContainer,
    records: &TripRecords,
    lines: &[NoteLine],
) -> Result<TripCount, AppError> {
    let head = TripHead {
        id: &container.id,
        title: &container.title,
        kind: container.kind,
    };
    writer.start_entry(path).await?;
    writer.write(b"{\"trip\":").await?;
    writer.write(&to_json(&head, "trip")?).await?;
    writer.write(b",\"settings\":").await?;
    writer
        .write(&to_json(&records.settings, "trip settings")?)
        .await?;
    writer.write(b",\"travelers\":").await?;
    writer
        .write(&to_json(&records.travelers, "trip travelers")?)
        .await?;
    let mut count = TripCount::default();
    writer.write(b",\"notes\":[").await?;
    for line in lines {
        write_item(writer, &mut count.notes, line, "trip note").await?;
        count.places += u64::try_from(line.places.len()).map_err(AppError::internal)?;
    }
    writer.write(b"],\"expenses\":[").await?;
    for expense in &records.expenses {
        write_item(writer, &mut count.expenses, expense, "trip expense").await?;
    }
    writer.write(b"]}\n").await?;
    count.travelers = u64::try_from(records.travelers.len()).map_err(AppError::internal)?;
    count.json = true;
    Ok(count)
}
