//! An exam as its row holds it ([`StoredExam`]): the exam, with the snapshot of its
//! published results, which only [`StoredExam::into_view`] tells, and only to whom it
//! may.

use fvoci_model::scheduling::deadline::DeadlineTzMode;
use fvoci_model::{CourseExam, MyExamScore};

use super::ExamViewer;
use crate::db::{FromRow, Row};
use crate::error::StoreError;

/// The columns of an exam of the alias `e`, in the order [`StoredExam::from_row`] reads
/// them.
pub(super) const EXAM_COLUMNS: &str = "e.id, e.container_id, e.title, e.exam_date, \
     e.max_score, e.description, e.created_at, e.updated_at, e.results_published_at, \
     e.published_average_score, e.published_score_bucket, e.published_submission_count, \
     e.deadline_tz_mode";

pub(super) struct StoredExam {
    pub(super) exam: CourseExam,
    pub(super) results_published_at: Option<i64>,
    pub(super) published_average_score: Option<f64>,
    pub(super) published_score_bucket: Option<u32>,
    pub(super) published_submission_count: Option<u32>,
}

impl StoredExam {
    pub(super) fn into_unjoined_view(self) -> CourseExam {
        self.exam
    }

    pub(super) fn into_view(
        mut self,
        viewer: ExamViewer<'_>,
        live_score_count: u32,
        my_score: Option<MyExamScore>,
    ) -> CourseExam {
        match viewer {
            ExamViewer::Unjoined => return self.exam,
            ExamViewer::Learner(_) => {
                self.exam.score_count = (live_score_count / 5) * 5;
            }
            ExamViewer::Manager(_) => {
                self.exam.score_count = live_score_count;
            }
        }
        self.exam.my_score = my_score;
        if self.results_published_at.is_some() {
            self.exam.results_published_at = self.results_published_at;
            self.exam.average_score = self.published_average_score;
            self.exam.published_score_bucket = self.published_score_bucket;
        }
        self.exam
    }
}

impl FromRow for StoredExam {
    fn from_row(row: &Row) -> Result<Self, StoreError> {
        let results_published_at = row.opt_time(8)?;
        let published_average_score = row.opt_float(9)?.filter(|v| v.is_finite());
        let published_score_bucket = row
            .opt_int(10)?
            .map(|v| u32::try_from(v.max(0)).unwrap_or(u32::MAX));
        let published_submission_count = row
            .opt_int(11)?
            .map(|v| u32::try_from(v.max(0)).unwrap_or(u32::MAX));
        Ok(StoredExam {
            exam: CourseExam {
                id: row.id(0)?,
                container_id: row.id(1)?,
                title: row.text(2)?,
                exam_date: row.opt_text(3)?,
                deadline_tz_mode: mode_of(&row.text(12)?)?,
                max_score: row.float(4)?,
                description: row.text(5)?,
                created_at: row.time(6)?,
                updated_at: row.time(7)?,
                my_score: None,
                average_score: None,
                score_count: 0,
                results_published_at: None,
                published_score_bucket: None,
            },
            results_published_at,
            published_average_score,
            published_score_bucket,
            published_submission_count,
        })
    }
}

/// The deadline time zone a row names.
fn mode_of(text: &str) -> Result<DeadlineTzMode, StoreError> {
    match text {
        "local" => Ok(DeadlineTzMode::Local),
        "utc" => Ok(DeadlineTzMode::Utc),
        "aoe" => Ok(DeadlineTzMode::Aoe),
        other => Err(StoreError::Corrupt {
            column: "deadline_tz_mode",
            reason: format!("no deadline time zone {other:?}"),
        }),
    }
}
