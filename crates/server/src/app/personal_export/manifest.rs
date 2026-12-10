//! `manifest.json` of the member's own download: when it was made, for whom, of which
//! workspace if it is a part, how many of each kind it holds, and the folders of the
//! containers it holds in part. Its `formatVersion` stays 1 while a reader of an older
//! archive finds what it read where it was: a kind joins as a folder of its own and
//! counts of its own, and no entry before it changes.

use serde_json::json;

use super::courses::CourseCount;
use super::json::to_pretty_json;
use super::pages::Written;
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
    /// The folders of the containers the member stopped reading while they were
    /// written, of which something was written: they hold what was read of them before.
    partial: Vec<String>,
}

impl ExportCounts {
    /// Whether the container in the folder `folder`, of which `files` were written, is
    /// counted: one written whole is. One the member stopped reading while it was
    /// written is not, and its folder is listed as held in part if any file of it was
    /// written.
    pub(super) fn ended(&mut self, folder: &str, files: Written<u64>) -> bool {
        if !files.whole && files.count > 0 {
            self.partial.push(folder.to_owned());
        }
        files.whole
    }

    /// Counts the course in the folder `folder` and what it holds: its units' files,
    /// and, written whole, the course and its chapters.
    pub(super) fn add_course(&mut self, folder: &str, course: Written<CourseCount>) {
        self.course_units += course.count.units;
        if self.ended(folder, course.files(course.count.units)) {
            self.courses += 1;
            self.course_chapters += course.count.chapters;
        }
    }

    /// Counts the trip in the folder `folder` and what it holds: its notes' files, and,
    /// written whole, the trip and what its `trip.json` holds.
    pub(super) fn add_trip(&mut self, folder: &str, trip: Written<TripCount>) {
        self.trip_notes += trip.count.notes;
        if self.ended(folder, trip.files(trip.count.notes)) {
            self.trips += 1;
            self.trip_places += trip.count.places;
            self.trip_travelers += trip.count.travelers;
            self.trip_expenses += trip.count.expenses;
        }
    }

    /// The bytes of `manifest.json` of an archive of `user_id`'s made at `exported_at`:
    /// whole, or the part of the workspace `part`.
    pub(super) fn manifest(
        &self,
        exported_at: i64,
        user_id: &str,
        part: Option<&str>,
    ) -> Result<Vec<u8>, AppError> {
        let mut manifest = json!({
            "formatVersion": 1,
            "encoding": "UTF-8 NFC",
            "exportedAt": utc(exported_at),
            "exportedAtMillis": exported_at,
            "userId": user_id,
            "partial": self.partial,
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
        if let Some(workspace_id) = part {
            manifest["workspaceId"] = workspace_id.into();
        }
        to_pretty_json(&manifest, "manifest")
    }
}
