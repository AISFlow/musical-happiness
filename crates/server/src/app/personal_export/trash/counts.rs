//! What the archive holds in `trash/`, for `manifest.json`.

use fvoci_model::{BlockType, ContainerKind};
use serde::Serialize;

/// Counts of the archive's `trash/` section, serialized into `manifest.json` under `trash.counts`.
#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct TrashKindCounts {
    /// Containers in the trash that the member made.
    containers: u64,
    /// Of those, the trips.
    trips: u64,
    trip_travelers: u64,
    trip_expenses: u64,
    cards: u64,
    wiki_pages: u64,
    diary_entries: u64,
    journal_entries: u64,
    course_chapters: u64,
    course_units: u64,
    trip_notes: u64,
    comments: u64,
    inline_comments: u64,
    unit_progress: u64,
    unit_reviews: u64,
    attendance: u64,
    exam_scores: u64,
    unit_notes: u64,
}

/// Counts and folders of the archive's `trash/` section, serialized into `manifest.json`.
#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub(in super::super) struct TrashCounts {
    /// Every folder of `trash/` the archive holds.
    pub(in super::super) folders: Vec<String>,
    counts: TrashKindCounts,
}

impl TrashCounts {
    /// Counts a trashed container the member made, and if it is a trip, counts it there too.
    pub(super) fn add_made_container(&mut self, kind: ContainerKind) {
        self.counts.containers += 1;
        if kind == ContainerKind::Trip {
            self.counts.trips += 1;
        }
    }

    /// Counts travelers and expenses of a personal-space trashed trip snapshot.
    pub(super) fn add_trip_snapshot(&mut self, travelers: u64, expenses: u64) {
        self.counts.trip_travelers += travelers;
        self.counts.trip_expenses += expenses;
    }

    /// Counts inline comments written on trashed blocks.
    pub(super) fn add_inline_comments(&mut self, written: u64) {
        self.counts.inline_comments += written;
    }

    /// Counts course records belonging to courses in the trash.
    pub(in super::super) fn add_course_records(
        &mut self,
        (unit_progress, unit_reviews, attendance, exam_scores, unit_notes): (
            u64,
            u64,
            u64,
            u64,
            u64,
        ),
    ) {
        self.counts.unit_progress += unit_progress;
        self.counts.unit_reviews += unit_reviews;
        self.counts.attendance += attendance;
        self.counts.exam_scores += exam_scores;
        self.counts.unit_notes += unit_notes;
    }

    /// Counts a block of `block_type` written of a container of `kind`.
    pub(super) fn add_block(&mut self, kind: ContainerKind, block_type: BlockType) {
        let count = match (kind, block_type) {
            (_, BlockType::Comment) => &mut self.counts.comments,
            (ContainerKind::Board, _) => &mut self.counts.cards,
            (ContainerKind::Wiki, _) => &mut self.counts.wiki_pages,
            (ContainerKind::Trip, _) => &mut self.counts.trip_notes,
            (ContainerKind::Diary, _) => &mut self.counts.diary_entries,
            (ContainerKind::Journal, _) => &mut self.counts.journal_entries,
            (ContainerKind::Course, BlockType::Chapter) => &mut self.counts.course_chapters,
            (ContainerKind::Course, _) => &mut self.counts.course_units,
        };
        *count += 1;
    }
}
