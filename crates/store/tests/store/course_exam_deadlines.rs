//! Deadlines of a whole day: the day of a course exam, or of a card's due date, ends at
//! each reader's midnight, in UTC, or Anywhere on Earth (UTC−12), as its course or its
//! property says, and the store keeps which, and the instant it comes to.

use fvoci_model::scheduling::deadline::DeadlineTzMode;
use fvoci_model::{
    Block, BlockType, CourseExamPatch, ExamDateChange, NewCourseExam, ValidatedMyExamScore, new_id,
};
use fvoci_store::{ExamViewer, Store};
use serde_json::json;

use crate::common;
use crate::course_exams::create_course;

/// 2026-12-01 ends Anywhere on Earth at 2026-12-02T11:59:59Z: 20:59:59 in Seoul.
const DECEMBER_FIRST_AOE: i64 = 1_796_212_799_000;
/// Seoul's clock at that instant, 2026-12-02 20:59:59, as if it were UTC's: nine hours
/// ahead (UTC+9, without daylight saving time).
const SEOUL_CLOCK: i64 = 1_796_245_199_000;

#[tokio::test]
async fn an_exam_due_anywhere_on_earth_ends_at_the_same_instant_for_every_reader() {
    let test = common::setup().await;
    let admin = common::user(&test, "admin").await;
    let course_id = create_course(&test, &test.workspace_id, &admin).await;
    seed_tenancy(&test, &course_id, &admin).await;
    let exams = test
        .list_course_exams(&course_id, ExamViewer::Unjoined)
        .await
        .expect("read");
    let [exam] = exams.as_slice() else {
        panic!("one exam: {exams:?}");
    };
    assert_eq!(exam.deadline_tz_mode, DeadlineTzMode::Aoe);
    assert_eq!(exam.deadline_at(), Some(DECEMBER_FIRST_AOE));
    assert_eq!(
        DECEMBER_FIRST_AOE + 9 * 3_600_000,
        SEOUL_CLOCK,
        "20:59:59 in Seoul"
    );

    let patch = CourseExamPatch {
        deadline_tz_mode: Some(DeadlineTzMode::Local),
        exam_date: ExamDateChange::Keep,
        ..CourseExamPatch::default()
    };
    let change = patch.check_request().expect("a valid patch");
    let local = test
        .patch_course_exam(&course_id, &exam.id, ExamViewer::Manager(&admin), &change)
        .await
        .expect("patched");
    assert_eq!(local.deadline_tz_mode, DeadlineTzMode::Local);
    assert_eq!(local.deadline_at(), None, "each reader's own midnight");
    test.teardown().await;
}

/// When the card `card_id` is due, as its row holds it (`due_date`, `due_at`).
async fn due_of(test: &common::TestStore, card_id: &str) -> (String, String) {
    let query = format!(
        "SELECT due_date || ' ' || COALESCE(CAST(\
         (extract(epoch FROM due_at) * 1000)::bigint AS TEXT), '-') \
         FROM blocks WHERE id = '{card_id}'"
    );
    let found = test.system().texts_unchecked(&query).await.expect("read");
    let [row] = &found[..] else {
        panic!("one card: {found:?}");
    };
    let (day, at) = row.split_once(' ').expect("two values");
    (day.to_owned(), at.to_owned())
}

#[tokio::test]
async fn a_card_due_on_a_day_is_due_when_the_day_ends_where_its_property_says() {
    let test = common::setup().await;
    let user = common::user(&test, "user").await;
    let board_id = crate::booking_pages::board(&test, &test.workspace_id, &user).await;
    let mut card = Block {
        id: new_id(),
        container_id: board_id.clone(),
        block_type: BlockType::Card,
        title: "Paper".to_owned(),
        ..Block::default()
    };
    card.fields.insert(
        "properties".to_owned(),
        json!({"due": {"from": "2026-12-01"}}),
    );
    common::insert_blocks(&test, std::slice::from_mut(&mut card), &user).await;
    let local = ("2026-12-01".to_owned(), "-".to_owned());
    assert_eq!(
        due_of(&test, &card.id).await,
        local,
        "each reader's midnight"
    );

    let mut board = test.get_container(&board_id).await.expect("the board");
    for (mode, day, at) in [
        (DeadlineTzMode::Aoe, "2026-12-02", DECEMBER_FIRST_AOE),
        (
            DeadlineTzMode::Utc,
            "2026-12-01",
            DECEMBER_FIRST_AOE - 12 * 3_600_000,
        ),
    ] {
        board.card_properties[0].deadline_tz_mode = mode;
        test.insert_container(&mut board, &user)
            .await
            .expect("the property is changed");
        let due = due_of(&test, &card.id).await;
        assert_eq!(due, (day.to_owned(), at.to_string()), "{mode:?}");
    }
    test.teardown().await;
}

/// An exam of the course, due Anywhere on Earth, and the score of `user_id` on it: what
/// the tables of exams hold in `tenancy_tables`.
pub(crate) async fn seed_tenancy(store: &Store, course_id: &str, user_id: &str) {
    let exam = store
        .create_course_exam(
            course_id,
            &NewCourseExam {
                title: "quiz 1".to_owned(),
                exam_date: Some("2026-12-01".to_owned()),
                deadline_tz_mode: DeadlineTzMode::Aoe,
                max_score: 100.0,
                description: "chapter 1".to_owned(),
            }
            .check_request()
            .expect("valid exam"),
        )
        .await
        .expect("course exam is stored");
    store
        .upsert_my_exam_score(
            course_id,
            &exam.id,
            user_id,
            &ValidatedMyExamScore {
                score: 92.5,
                note: "solid".to_owned(),
            },
        )
        .await
        .expect("exam score is stored");
}
