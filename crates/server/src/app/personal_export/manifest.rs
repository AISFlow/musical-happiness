//! `manifest.json` of the member's own download: when it was made, for whom, of which
//! workspace if it is a part, how many of each kind it holds, the folders it holds in
//! part, how many of the member's blocks it left out as another wrote them last, and
//! what it holds of theirs in the trash (`trash`: its folders and counts). Its
//! `formatVersion` stays 1 while a reader of an older
//! archive finds what it read where it was: a kind joins as a folder of its own and
//! counts of its own, and no entry before it changes.

use serde_json::json;

use super::comments::CommentCount;
use super::json::to_pretty_json;
use super::pages::Written;
use super::trash::TrashCounts;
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
    pub(super) attendance: u64,
    pub(super) exam_scores: u64,
    pub(super) unit_notes: u64,
    pub(super) comments: u64,
    pub(super) inline_comments: u64,
    /// How many blocks the member wrote were left out because another wrote them last
    /// in a container the member no longer reads: a count, naming none of them.
    pub(super) last_written_by_others: u64,
    /// The folders of the containers that stopped being held while they were written
    /// (they went to the trash, or the session stopped letting the member in), and of
    /// the organizations' study data the session stopped opening, of which something
    /// was written: they hold what was read of them before.
    partial: Vec<String>,
    /// What the archive holds in `trash/`.
    pub(super) trash: TrashCounts,
}

/// What one container counts for once it is written whole, past the files of it that
/// are counted as they are written.
#[derive(Debug, Clone, Copy)]
pub(super) enum Whole {
    Board,
    Wiki,
    Diary,
    Journal,
    Course { chapters: u64 },
    Trip(TripCount),
}

impl ExportCounts {
    /// Counts the container in the folder `folder`, of which `files` were written and
    /// `comments` of the member's comments: written whole, as `whole` says what it is.
    /// One that stopped being held while it was written is not counted, and its folder
    /// is listed as held in part if any file of it was written.
    pub(super) fn add_container(
        &mut self,
        folder: &str,
        files: Written<u64>,
        comments: CommentCount,
        whole: Whole,
    ) {
        self.comments += comments.comments;
        self.inline_comments += comments.inline_comments;
        if !files.whole {
            if files.count > 0 {
                self.add_partial(folder.to_owned());
            }
            return;
        }
        match whole {
            Whole::Board => self.boards += 1,
            Whole::Wiki => self.wikis += 1,
            Whole::Diary => self.diaries += 1,
            Whole::Journal => self.journals += 1,
            Whole::Course { chapters } => {
                self.courses += 1;
                self.course_chapters += chapters;
            }
            Whole::Trip(trip) => {
                self.trips += 1;
                self.trip_places += trip.places;
                self.trip_travelers += trip.travelers;
                self.trip_expenses += trip.expenses;
            }
        }
    }

    /// Lists the folder `folder` as held in part, without duplicates.
    pub(super) fn add_partial(&mut self, folder: String) {
        if !self.partial.contains(&folder) {
            self.partial.push(folder);
        }
    }

    /// Lists the folder `folder` of `trash/`, which holds `written` files, and as held in
    /// part too if it was not written whole; nothing if no file was written in it.
    pub(super) fn add_trash_folder(&mut self, folder: String, written: Written<u64>) {
        if written.count == 0 {
            return;
        }
        if !written.whole {
            self.add_partial(folder.clone());
        }
        self.trash.folders.push(folder);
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
            "leftOut": {"lastWrittenByOthers": self.last_written_by_others},
            "trash": &self.trash,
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
                "attendance": self.attendance,
                "examScores": self.exam_scores,
                "unitNotes": self.unit_notes,
                "comments": self.comments,
                "inlineComments": self.inline_comments,
            }
        });
        if let Some(workspace_id) = part {
            manifest["workspaceId"] = workspace_id.into();
        }
        to_pretty_json(&manifest, "manifest")
    }
}
