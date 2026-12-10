//! The trips in the member's own download: each live note's body a Markdown file in
//! `notes/` (its section, day and order in the front matter), and `trip.json` with the
//! trip's parts as the contract has them: its settings (dates, currencies, rates and
//! budget), its travelers, each note with the places its body names and, for a day,
//! the route they make (estimated offline, as a trip's own exports are: nothing asks
//! the map proxy), and its expenses with their splits.

use fvoci_model::{
    Block, BlockType, Container, ContainerKind, NotePlace, PAGE_ORDER_FIELD, TRIP_DAY_DATE_FIELD,
    TRIP_SECTION_FIELD, TripDaySummary, TripNote, TripSectionKind,
};
use serde::Serialize;

use super::json::{to_json, write_item};
use super::markdown::{MarkdownFile, field_lines, quoted};
use super::pages::{BLOCK_EXPORT_PAGE_SIZE, BlockPages};
use crate::app::App;
use crate::app::body_markdown::MarkdownReader;
use crate::app::export::ArchiveWriter;
use crate::app::trip_exports::places_off_thread;
use crate::error::AppError;

/// What the download counts of one trip.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct TripCount {
    pub(super) notes: u64,
    pub(super) places: u64,
    pub(super) travelers: u64,
    pub(super) expenses: u64,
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
struct NoteLine<'a> {
    id: &'a str,
    title: &'a str,
    section_kind: TripSectionKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    day_date: Option<&'a str>,
    order: &'a str,
    tasks_total: u32,
    tasks_done: u32,
    created_by: &'a str,
    modified_by: &'a str,
    created_at: i64,
    updated_at: i64,
    places: Vec<NotePlace>,
    #[serde(skip_serializing_if = "Option::is_none")]
    route: Option<TripDaySummary>,
}

/// The Markdown file of a page of a trip, if it is one of its notes: a page at the top.
fn note_file(page: &Block) -> Option<MarkdownFile> {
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
    Some(MarkdownFile {
        stem: page.title.clone(),
        front,
    })
}

impl App {
    /// Writes the trip `container` into the folder `dir`: its notes' Markdown, then its
    /// `trip.json`, each part a page at a time but its settings and travelers (at most
    /// 200, held whole as every read of a trip holds them).
    pub(super) async fn archive_trip(
        &self,
        writer: &mut ArchiveWriter,
        reader: MarkdownReader<'_>,
        container: &Container,
        dir: &str,
    ) -> Result<TripCount, AppError> {
        let mut count = TripCount {
            notes: self
                .export_markdown_blocks(
                    writer,
                    reader,
                    container,
                    &format!("{dir}/notes"),
                    BlockType::Page,
                    note_file,
                )
                .await?,
            ..TripCount::default()
        };
        let settings = self.store().get_trip_settings(&container.id).await?;
        let travelers = self.store().list_trip_travelers(&container.id).await?;
        count.travelers = u64::try_from(travelers.len())
            .map_err(|e| AppError::internal(format_args!("trip travelers count: {e}")))?;
        let head = TripHead {
            id: &container.id,
            title: &container.title,
            kind: container.kind,
        };
        writer.start_entry(&format!("{dir}/trip.json")).await?;
        writer.write(b"{\"trip\":").await?;
        writer.write(&to_json(&head, "trip")?).await?;
        writer.write(b",\"settings\":").await?;
        writer.write(&to_json(&settings, "trip settings")?).await?;
        writer.write(b",\"travelers\":").await?;
        writer
            .write(&to_json(&travelers, "trip travelers")?)
            .await?;
        writer.write(b",\"notes\":[").await?;
        count.places = self.write_trip_notes(writer, &container.id).await?;
        writer.write(b"],\"expenses\":[").await?;
        count.expenses = self.write_trip_expenses(writer, &container.id).await?;
        writer.write(b"]}\n").await?;
        Ok(count)
    }

    /// Writes the notes of the trip `trip_id` as items of `trip.json`'s `notes`, a page
    /// at a time, each page's places read off the serving threads; returns how many
    /// places they name.
    async fn write_trip_notes(
        &self,
        writer: &mut ArchiveWriter,
        trip_id: &str,
    ) -> Result<u64, AppError> {
        let (mut written, mut places_named) = (0, 0);
        let mut pages = BlockPages::new(trip_id, BlockType::Page);
        while let Some(page) = pages.next(self).await? {
            let notes: Vec<TripNote> = page
                .into_iter()
                .filter(|block| block.parent_id.is_empty())
                .map(TripNote::from)
                .collect();
            let (notes, plan) = places_off_thread(notes).await?;
            let mut places = plan.places.into_iter().peekable();
            let mut days = plan.days.into_iter().peekable();
            for note in &notes {
                let mut named = Vec::new();
                while let Some(place) = places.next_if(|place| place.note_id == note.id) {
                    named.push(place.place);
                    places_named += 1;
                }
                let line = NoteLine {
                    id: &note.id,
                    title: &note.title,
                    section_kind: note.section_kind,
                    day_date: note.day_date.as_deref(),
                    order: &note.order,
                    tasks_total: note.tasks_total,
                    tasks_done: note.tasks_done,
                    created_by: &note.created_by,
                    modified_by: &note.modified_by,
                    created_at: note.created_at,
                    updated_at: note.updated_at,
                    places: named,
                    route: days.next_if(|day| day.note_id == note.id),
                };
                write_item(writer, &mut written, &line, "trip note").await?;
            }
        }
        Ok(places_named)
    }

    /// Writes the expenses of the trip `trip_id` with their splits as items of
    /// `trip.json`'s `expenses`, a page at a time; returns how many.
    async fn write_trip_expenses(
        &self,
        writer: &mut ArchiveWriter,
        trip_id: &str,
    ) -> Result<u64, AppError> {
        let mut written = 0;
        let mut page = self
            .store()
            .trip_expenses_page(trip_id, None, BLOCK_EXPORT_PAGE_SIZE)
            .await?;
        loop {
            for expense in &page {
                write_item(writer, &mut written, expense, "trip expense").await?;
            }
            if i64::try_from(page.len()).is_ok_and(|len| len < BLOCK_EXPORT_PAGE_SIZE) {
                return Ok(written);
            }
            page = self
                .store()
                .trip_expenses_page(trip_id, page.last(), BLOCK_EXPORT_PAGE_SIZE)
                .await?;
        }
    }
}
