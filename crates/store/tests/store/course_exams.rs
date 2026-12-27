//! Store tests for course exams, strictly personal exam scores, aggregate averages,
//! bounds checking, and cleanup on purge, workspace removal, org leave, and erasure.

use fvoci_model::scheduling::deadline::DeadlineTzMode;
use fvoci_model::{
    Container, ContainerKind, ContainerRole, ContainerVisibility, CourseExam, CourseExamChange,
    ExamDateChange, ValidatedMyExamScore, ValidatedNewExam, WorkspaceRole, new_id,
};
use fvoci_store::{
    Erasing, ExamPublishError, ExamScoreOutcome, ExamViewer, Joining, Store, StoreError,
};

use crate::account_erasure::{T0, erase, founder};
use crate::calls::{exact_not_found, read};
use crate::common::{self, TestStore};
use crate::rows::{member, save_members};

pub(crate) async fn create_course(store: &Store, workspace_id: &str, admin: &str) -> String {
    let mut course = Container {
        id: new_id(),
        workspace_id: workspace_id.to_owned(),
        visibility: ContainerVisibility::Private,
        kind: ContainerKind::Course,
        title: "Algorithms".to_owned(),
        ..Container::default()
    };
    let created = store.insert_container_with_admin(&mut course, admin).await;
    created.expect("course created");
    course.id
}

/// An exam of a course of a workspace, and who administers the course: the organization's
/// founder.
struct Exam {
    test: TestStore,
    workspace: String,
    admin: String,
    course: String,
    id: String,
}

impl std::ops::Deref for Exam {
    type Target = TestStore;

    fn deref(&self) -> &TestStore {
        &self.test
    }
}

impl Exam {
    async fn start() -> Self {
        let test = common::setup().await;
        let admin = founder(&test).await;
        let workspace = common::workspace(&test).await;
        common::works_in(&test, &workspace, &admin).await;
        let course = create_course(&test, &workspace, &admin).await;
        let mut exam = Self {
            test,
            workspace,
            admin,
            course,
            id: String::new(),
        };
        exam.id = exam.another("Midterm", Some("2026-12-01"), 100.0).await;
        exam
    }

    async fn another(&self, title: &str, exam_date: Option<&str>, max_score: f64) -> String {
        let exam = ValidatedNewExam {
            title: title.to_owned(),
            exam_date: exam_date.map(str::to_owned),
            deadline_tz_mode: DeadlineTzMode::Local,
            max_score,
            description: "Covers weeks 1-4".to_owned(),
        };
        let created = self.create_course_exam(&self.course, &exam).await;
        created.expect("the exam is made").id
    }

    async fn enroll(&self, user_id: &str) {
        let viewer = member(&self.course, user_id, ContainerRole::Viewer);
        save_members(self, &[viewer]).await;
    }

    /// Somebody of the workspace, enrolled on the course.
    async fn student(&self, name: &str) -> String {
        let user_id = common::user(self, name).await;
        common::works_in(self, &self.workspace, &user_id).await;
        self.enroll(&user_id).await;
        user_id
    }

    async fn score(&self, user_id: &str, score: f64) -> Result<ExamScoreOutcome, StoreError> {
        let score = ValidatedMyExamScore {
            score,
            note: format!("note of {user_id}"),
        };
        self.upsert_my_exam_score(&self.course, &self.id, user_id, &score)
            .await
    }

    /// The user scores so much.
    async fn scored(&self, user_id: &str, score: f64) {
        let outcome = self.score(user_id, score).await.expect("asked");
        assert!(matches!(outcome, ExamScoreOutcome::Saved(_)), "{outcome:?}");
    }

    /// The exam as the viewer sees it.
    async fn seen_by(&self, viewer: ExamViewer<'_>) -> CourseExam {
        let listed = self.list_course_exams(&self.course, viewer).await;
        let mut listed = listed.expect("listed").into_iter();
        listed.find(|exam| exam.id == self.id).expect("the exam")
    }

    async fn publish(&self) -> Result<CourseExam, ExamPublishError> {
        let manager = ExamViewer::Manager(&self.admin);
        let published = self.publish_course_exam_results(&self.course, &self.id, manager);
        published.await.expect("asked")
    }

    async fn unpublish(&self) -> CourseExam {
        let manager = ExamViewer::Manager(&self.admin);
        let hidden = self.unpublish_course_exam_results(&self.course, &self.id, manager);
        hidden.await.expect("unpublished")
    }

    /// The scorer count the stored snapshot counted, which no view shows.
    async fn counted(&self) -> Vec<String> {
        let id = &self.id;
        let counted =
            format!("SELECT published_submission_count::text FROM course_exams WHERE id = '{id}'");
        read(self, counted).await
    }
}

/// Asserts how many scorers a view of the exam shows, and the average of its published
/// results with the bucket of who they counted; one without shows none, nor when.
#[track_caller]
fn shows(exam: &CourseExam, scorers: u32, results: Option<(f64, u32)>, what: &str) {
    assert_eq!(exam.score_count, scorers, "{what}: scorers");
    let is_published = exam.results_published_at.is_some();
    assert_eq!(is_published, results.is_some(), "{what}: published");
    let bucket = results.map(|(_, bucket)| bucket);
    assert_eq!(exam.published_score_bucket, bucket, "{what}: bucket");
    match (exam.average_score, results) {
        (None, None) => {}
        (Some(average), Some((expected, _))) if (average - expected).abs() < 1e-9 => {}
        (average, _) => panic!("{what}: {average:?} is not the average of {results:?}"),
    }
}

/// Exam CRUD, ordering (dated first, undated last), score bounds, per-caller isolation,
/// scorer count, and score/exam deletion.
#[tokio::test]
async fn exams_crud_score_isolation_and_active_member_aggregates() {
    let exam = Exam::start().await;
    let admin = exam.admin.as_str();
    let undated = exam.another("Undated", None, 50.0).await;
    let last = exam.another("Final", Some("2026-12-20"), 100.0).await;
    let listed = exam.list_course_exams(&exam.course, ExamViewer::Manager(admin));
    let listed = listed.await.expect("listed").into_iter();
    let listed: Vec<String> = listed.map(|exam| exam.id).collect();
    let by_date = [exam.id.clone(), last, undated];
    assert_eq!(listed, by_date, "dated ascending, undated last");

    // Beyond the maximum, or no number, a score is rejected cleanly without writing.
    for beyond in [100.5, f64::NAN] {
        let refused = exam.score(admin, beyond).await.expect("asked");
        let expected = ExamScoreOutcome::ExceedsMaxScore { max_score: 100.0 };
        assert_eq!(refused, expected, "{beyond}");
    }
    shows(
        &exam.seen_by(ExamViewer::Manager(admin)).await,
        0,
        None,
        "refused",
    );
    let bob = exam.student("bob").await;
    let mut scorers = vec![(admin.to_owned(), 90.0), (bob.clone(), 70.0)];
    for name in ["c", "d", "e", "f"] {
        scorers.push((exam.student(name).await, 80.0));
    }
    for (user_id, score) in &scorers {
        exam.scored(user_id, *score).await;
    }
    for viewer in [ExamViewer::Manager(admin), ExamViewer::Learner(&bob)] {
        let (user_id, scorers, score) = match viewer {
            ExamViewer::Manager(user_id) => (user_id, 6, 90.0),
            ExamViewer::Learner(user_id) => (user_id, 5, 70.0),
            ExamViewer::Unjoined => unreachable!("not asked"),
        };
        let seen = exam.seen_by(viewer).await;
        shows(&seen, scorers, None, "unpublished");
        let mine = seen.my_score.expect("a score of their own");
        assert_eq!(mine.note, format!("note of {user_id}"));
        assert!((mine.score - score).abs() < 1e-9, "their own score");
    }

    // Patching the exam preserves the scores, and Clear clears its date.
    let change = CourseExamChange {
        title: Some("Midterm Revised".to_owned()),
        exam_date: ExamDateChange::Clear,
        max_score: Some(80.0),
        ..CourseExamChange::default()
    };
    let revised =
        exam.patch_course_exam(&exam.course, &exam.id, ExamViewer::Learner(&bob), &change);
    let revised = revised.await.expect("patched");
    let of_the_exam = (revised.title.as_str(), &revised.exam_date);
    assert_eq!(of_the_exam, ("Midterm Revised", &None));
    assert!((revised.max_score - 80.0).abs() < 1e-9, "the new maximum");
    shows(&revised, 5, None, "in the learner's buckets");
    let note = revised.my_score.map(|mine| mine.note);
    assert_eq!(note, Some(format!("note of {bob}")), "bob's own still");

    let deleted = exam.delete_my_exam_score(&exam.course, &exam.id, admin);
    deleted.await.expect("their score is deleted");
    let seen = exam.seen_by(ExamViewer::Manager(admin)).await;
    assert_eq!(seen.my_score, None);
    shows(&seen, 5, None, "the others remain");
    exact_not_found(exam.delete_course_exam(&exam.course, "not-a-uuid").await);
    let deleted = exam.delete_course_exam(&exam.course, &exam.id).await;
    deleted.expect("the exam is deleted");
    let rows = exam.count_rows("exam_scores").await.expect("counted");
    assert_eq!(rows, 0, "and its scores with it");
}

/// The results are published in a snapshot that counts at least five scorers, stays as it
/// is until three more have come, also when it is hidden and shown again, and is never
/// shown to a reader who is not on the course. While there is none, a learner sees no
/// average, and never the exact count.
#[tokio::test]
async fn published_results_are_a_snapshot_that_is_frozen_until_three_more_scorers_came() {
    let exam = Exam::start().await;
    let manager = ExamViewer::Manager(&exam.admin);
    let mut students = Vec::new();
    for name in ["bob", "carol", "dave", "erin", "frank", "grace", "heidi"] {
        students.push(exam.student(name).await);
    }
    let learner = ExamViewer::Learner(&students[0]);
    let too_few = |active_scorers| {
        Err(ExamPublishError::TooFewScorers {
            active_scorers,
            minimum: 5,
        })
    };
    exam.scored(&exam.admin, 90.0).await;
    exam.scored(&students[0], 70.0).await;
    exam.scored(&students[1], 80.0).await;
    for (viewer, scorers) in [
        (manager, 3),
        (learner, 0),
        (ExamViewer::Learner(&students[2]), 0),
    ] {
        shows(&exam.seen_by(viewer).await, scorers, None, "of three");
    }
    assert_eq!(exam.publish().await, too_few(3), "k-anonymity minimum");
    exam.scored(&students[2], 81.0).await;
    assert_eq!(exam.publish().await, too_few(4));

    // The fifth: mean = 401.3 / 5 = 80.26 -> rounded to 80.3, bucket = 5.
    exam.scored(&students[3], 80.3).await;
    let first = Some((80.3, 5));
    let published = exam.publish().await.expect("five scorers");
    shows(&published, 5, first, "rounded to one decimal place");
    let seen = exam.seen_by(ExamViewer::Unjoined).await;
    shows(&seen, 0, None, "nothing for a reader");
    assert_eq!(seen.my_score, None, "a reader has no score");

    exam.scored(&students[4], 100.0).await;
    shows(&exam.seen_by(manager).await, 6, first, "frozen");
    shows(&exam.seen_by(learner).await, 5, first, "never exactly 6");
    let too_few_more = Err(ExamPublishError::TooFewChangesSincePublish {
        current_scorers: 6,
        previous_scorers: 5,
        minimum_delta: 3,
    });
    assert_eq!(exam.publish().await, too_few_more);
    // Hidden and shown again with 6 scorers (delta 1 < 3), it MUST be the frozen 5-scorer
    // snapshot (80.3), never the 6-scorer mean (83.6).
    shows(&exam.unpublish().await, 6, None, "hidden");
    let restored = exam.publish().await.expect("the frozen snapshot");
    shows(&restored, 6, first, "not computed again");

    for student in &students[5..] {
        exam.scored(student, 100.0).await;
    }
    let second = exam.publish().await.expect("three more");
    shows(&second, 8, Some((87.7, 5)), "the bucket of 8 is 5");
    shows(&exam.unpublish().await, 8, None, "hidden");
}

/// Workspace removal, account erasure, and permanent course purge clean up `exam_scores`
/// and immediately exclude departed/erased users from averages and counts.
#[tokio::test]
async fn exam_scores_removed_on_workspace_removal_erasure_and_course_purge() {
    let exam = Exam::start().await;
    let owner = exam.admin.as_str();
    let [bob, carol, dave] = [
        exam.student("bob").await,
        exam.student("carol").await,
        exam.student("dave").await,
    ];
    for (user_id, score) in [(owner, 80.0), (&bob, 60.0), (&carol, 100.0)] {
        exam.scored(user_id, score).await;
    }
    // The owner sees how many there are, and a learner none of so few.
    let are_left = async |scorers: u32, what: &str| {
        let seen = exam.seen_by(ExamViewer::Manager(owner)).await;
        shows(&seen, scorers, None, what);
        let seen = exam.seen_by(ExamViewer::Learner(&dave)).await;
        shows(&seen, 0, None, what);
    };
    are_left(3, "before").await;
    let removed = exam.remove_workspace_member(&exam.workspace, &bob, owner);
    removed.await.expect("bob is removed");
    are_left(2, "without bob").await;
    erase(&exam, &carol, Erasing::AtOnce, T0 + 1000).await;
    are_left(1, "without carol").await;

    let trashed = exam.delete_container(&exam.course, owner).await;
    trashed.expect("trashed");
    exam.purge_trash(i64::MAX).await.expect("purged");
    for table in ["course_exams", "exam_scores"] {
        let rows = exam.count_rows(table).await.expect("counted");
        assert_eq!(rows, 0, "{table}: gone with the course");
    }
}

/// `upsert_my_exam_score` enforces active course enrollment atomically, and `end_joining`
/// removes scores only on courses where the org admin has no remaining membership.
#[tokio::test]
async fn exam_score_enrollment_guard_and_org_admin_end_joining() {
    let mut exam = Exam::start().await;
    let org_admin = exam.admin.clone();
    // A workspace, and a course of it, that are not the organization administrator's.
    let teacher = common::user(&exam, "teacher").await;
    let unjoined = common::user(&exam, "unjoined").await;
    exam.workspace = common::workspace(&exam).await;
    for user_id in [&teacher, &unjoined] {
        common::works_in(&exam, &exam.workspace, user_id).await;
    }
    let scores_while_joined = async |exam: &Exam| {
        let joined = exam.join_workspace_as_org_admin(&exam.workspace, &org_admin);
        assert_eq!(joined.await.expect("asked"), Joining::Joined);
        exam.enroll(&org_admin).await;
        exam.scored(&org_admin, 77.0).await;
        let left = exam.leave_workspace_as_org_admin(&exam.workspace, &org_admin);
        assert!(left.await.expect("asked"), "the joining ends");
        exam.seen_by(ExamViewer::Manager(&teacher)).await
    };

    // Joined temporarily, they were nothing before: the score goes.
    exam.course = create_course(&exam, &exam.workspace, &teacher).await;
    exam.id = exam.another("Guard Exam", None, 100.0).await;
    exact_not_found(exam.score(&unjoined, 50.0).await);
    let seen = scores_while_joined(&exam).await;
    shows(&seen, 0, None, "the score went with the joining");

    // A member of the workspace before, and enrolled: the score stays.
    let role = WorkspaceRole::Member;
    let before = exam.add_workspace_member(&exam.workspace, &org_admin, role);
    before.await.expect("a member before");
    exam.course = create_course(&exam, &exam.workspace, &teacher).await;
    exam.id = exam.another("Kept", None, 100.0).await;
    exam.enroll(&org_admin).await;
    shows(&scores_while_joined(&exam).await, 1, None, "kept");
    let seen = exam.seen_by(ExamViewer::Learner(&org_admin)).await;
    shows(&seen, 0, None, "in the learner's buckets");
    let note = seen.my_score.map(|mine| mine.note);
    assert_eq!(note, Some(format!("note of {org_admin}")));
}

/// How the three scorers who came after the first snapshot leave again.
#[derive(Debug, Clone, Copy)]
enum Leaving {
    /// They delete their own scores.
    DeleteTheirScores,
    /// The course administrator removes them from the course; their scores stay behind
    /// but no longer count.
    RemovedFromTheCourse,
}

/// Publishes 5 scorers, then 9, then lets 3 of them leave: the third snapshot would
/// count 6, one scorer more than the first, and give X's score away as
/// `6 × avg₃ − 5 × avg₁`. The count fell, so it is refused and the 9-scorer snapshot
/// stays. With 11 scorers the results are not counted again, 11 being too few more than
/// the 9 the snapshot counted; with 12 they are, in a new snapshot.
async fn a_snapshot_is_not_taken_one_scorer_apart(leaving: Leaving) {
    let exam = Exam::start().await;
    let score_as = async |name: &str, score: f64| {
        let student = exam.student(name).await;
        exam.scored(&student, score).await;
        student
    };
    let too_few_more = |current_scorers| {
        Err(ExamPublishError::TooFewChangesSincePublish {
            current_scorers,
            previous_scorers: 9,
            minimum_delta: 3,
        })
    };

    for (name, score) in [
        ("a", 70.0),
        ("b", 80.0),
        ("c", 90.0),
        ("d", 60.0),
        ("e", 75.0),
    ] {
        score_as(name, score).await;
    }
    let first = exam.publish().await.expect("5 scorers publish");
    shows(&first, 5, Some((75.0, 5)), "the first snapshot");
    score_as("x", 37.0).await;
    let mut came_and_went = Vec::new();
    for name in ["p", "q", "r"] {
        came_and_went.push(score_as(name, 50.0).await);
    }
    let second = exam.publish().await.expect("9 scorers, 4 more than 5");
    // (375 + 37 + 150) / 9 = 62.44…
    let of_nine = Some((62.4, 5));
    shows(&second, 9, of_nine, "the second snapshot");
    assert_eq!(exam.counted().await, ["9"], "as it was taken");

    for user_id in &came_and_went {
        let gone = match leaving {
            Leaving::DeleteTheirScores => {
                exam.delete_my_exam_score(&exam.course, &exam.id, user_id)
                    .await
            }
            Leaving::RemovedFromTheCourse => exam.delete_member(&exam.course, user_id).await,
        };
        gone.expect("their score counts no more");
    }
    let refused = exam.publish().await;
    assert_eq!(refused, too_few_more(6), "a count that fell: {leaving:?}");
    let kept = exam.seen_by(ExamViewer::Manager(&exam.admin)).await;
    shows(&kept, 6, of_nine, "the 9-scorer snapshot stays");
    assert_eq!(exam.counted().await, ["9"], "as it was taken");

    // Hiding the results and showing them again gives the frozen snapshot back, and
    // does not count again.
    shows(&exam.unpublish().await, 6, None, "hidden");
    let restored = exam.publish().await.expect("it is shown again");
    shows(&restored, 6, of_nine, "the 9-scorer snapshot again");
    assert_eq!(exam.counted().await, ["9"], "it did not count 6");

    for name in ["s", "t", "u", "v", "w"] {
        score_as(name, 80.0).await;
    }
    let refused = exam.publish().await;
    assert_eq!(refused, too_few_more(11), "not 3 more than 9: {leaving:?}");
    score_as("y", 80.0).await;
    let third = exam.publish().await.expect("12 scorers, 3 more than 9");
    // (412 + 6 * 80) / 12 = 74.33…
    shows(&third, 12, Some((74.3, 10)), "the third snapshot");
    assert_eq!(exam.counted().await, ["12"], "taken anew");
}

#[tokio::test]
async fn deleted_scores_do_not_take_a_snapshot_one_scorer_apart() {
    a_snapshot_is_not_taken_one_scorer_apart(Leaving::DeleteTheirScores).await;
}

#[tokio::test]
async fn removed_members_do_not_take_a_snapshot_one_scorer_apart() {
    a_snapshot_is_not_taken_one_scorer_apart(Leaving::RemovedFromTheCourse).await;
}
