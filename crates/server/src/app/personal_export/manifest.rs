//! `manifest.json` of the member's own download: when it was made, for whom, and how
//! many of each kind it holds. Its `formatVersion` stays 1 while a reader of an older
//! archive finds what it read where it was: a kind joins as a folder of its own and
//! counts of its own, and no entry before it changes.

use serde_json::json;

use super::courses::CourseCount;
use super::trips::TripCount;
use crate::app::export::utc;
use crate::error::AppError;

/// How many of each kind the archive holds.
#[derive(Debug, Default)]
pub(super) struct ExportCounts {
    pub(super) boards: u64,
    pub(super) cards: u64,
    pub(super) wikis: u64,
    pub(super) wiki_pages: u64,
    pub(super) diaries: u64,
    pub(super) diary_entries: u64,
    pub(super) journals: u64,
    pub(super) journal_entries: u64,
    pub(super) courses: u64,
    pub(super) course_chapters: u64,
    pub(super) course_units: u64,
    pub(super) trips: u64,
    pub(super) trip_notes: u64,
    pub(super) trip_places: u64,
    pub(super) trip_travelers: u64,
    pub(super) trip_expenses: u64,
    pub(super) time_entries: u64,
    pub(super) unit_progress: u64,
    pub(super) unit_reviews: u64,
    pub(super) fsrs_cards: u64,
}

impl ExportCounts {
    /// Counts one course and what it holds.
    pub(super) fn add_course(&mut self, course: CourseCount) {
        self.courses += 1;
        self.course_chapters += course.chapters;
        self.course_units += course.units;
    }

    /// Counts one trip and what it holds.
    pub(super) fn add_trip(&mut self, trip: TripCount) {
        self.trips += 1;
        self.trip_notes += trip.notes;
        self.trip_places += trip.places;
        self.trip_travelers += trip.travelers;
        self.trip_expenses += trip.expenses;
    }

    /// The bytes of `manifest.json` of an archive of `user_id`'s made at `exported_at`.
    pub(super) fn manifest(&self, exported_at: i64, user_id: &str) -> Result<Vec<u8>, AppError> {
        let manifest = json!({
            "formatVersion": 1,
            "encoding": "UTF-8 NFC",
            "exportedAt": utc(exported_at),
            "exportedAtMillis": exported_at,
            "userId": user_id,
            "counts": {
                "boards": self.boards,
                "cards": self.cards,
                "wikis": self.wikis,
                "wikiPages": self.wiki_pages,
                "diaries": self.diaries,
                "diaryEntries": self.diary_entries,
                "journals": self.journals,
                "journalEntries": self.journal_entries,
                "courses": self.courses,
                "courseChapters": self.course_chapters,
                "courseUnits": self.course_units,
                "trips": self.trips,
                "tripNotes": self.trip_notes,
                "tripPlaces": self.trip_places,
                "tripTravelers": self.trip_travelers,
                "tripExpenses": self.trip_expenses,
                "timeEntries": self.time_entries,
                "unitProgress": self.unit_progress,
                "unitReviews": self.unit_reviews,
                "fsrsCards": self.fsrs_cards,
            }
        });
        serde_json::to_vec_pretty(&manifest)
            .map_err(|e| AppError::internal(format_args!("cannot serialize manifest: {e}")))
    }
}
