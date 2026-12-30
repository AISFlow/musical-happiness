//! What a founder does with a course: its units and their progress, meetings and exams,
//! reviews and notes, the versions of a unit's body and the comments on it.

use serde_json::json;

use super::super::Case;

/// A course of the founder's with a chapter and a unit: made, listed, read, changed,
/// moved, deleted, found in the trash and brought back.
pub(super) async fn exercise(case: &mut Case) {
    let made = case
        .run(
            "createCourse",
            &[],
            json!({"title": format!("secret {} course", case.label), "visibility": "private"}),
        )
        .await
        .value();
    let course = case.remember(&made, "id");
    assert_eq!(made["kind"], "course", "a course is made as one");
    case.present("getCourses", &[], &course).await;
    let at = &[("courseId", course.as_str())];
    let chapter = case
        .run(
            "createUnit",
            at,
            json!({"kind": "chapter", "title": format!("secret {} chapter", case.label)}),
        )
        .await
        .value();
    let chapter = case.remember(&chapter, "id");
    let unit = case
        .run(
            "createUnit",
            at,
            json!({"parentId": chapter, "title": format!("secret {} unit", case.label)}),
        )
        .await
        .value();
    let unit = case.remember(&unit, "id");
    case.present("getUnitTree", at, &unit).await;
    let of_unit = &[("courseId", course.as_str()), ("unitId", unit.as_str())];
    case.present("getUnit", of_unit, &unit).await;
    let told = case
        .run("resolveReferences", &[], json!([unit]))
        .await
        .value();
    assert_eq!(told[0]["id"], unit, "unit reference resolves");
    case.present("searchReferences", &[], &unit).await;
    case.run("getReferencesTo", &[("blockId", unit.as_str())], json!({}))
        .await;
    case.run("patchUnit", of_unit, json!({"title": "changed unit"}))
        .await;
    unit_comments(case, &course, &unit).await;
    unit_versions(case, &course, &unit).await;
    let user = case.user.clone();
    case.run(
        "putUnitProgress",
        of_unit,
        json!({"completed": true, "lastPosition": format!("secret {} progress", case.label)}),
    )
    .await;
    case.present("getMyCourseProgress", at, &unit).await;
    case.present("getCourseProgressSummary", at, &user).await;
    course_events(case, &course, &unit, &user).await;
    unit_reviews_and_notes(case, &course, &unit).await;
    case.run(
        "putCourseSchedule",
        at,
        json!({"startDate": "2026-11-01", "targetDate": "2026-11-30", "studyDays": 127, "autoAssign": true}),
    )
    .await;
    case.present("getCourseSchedule", at, &unit).await;
    case.run(
        "redistributeCourseSchedule",
        at,
        json!({"fromDate": "2026-11-02", "targetDate": "2026-11-30", "studyDays": 127}),
    )
    .await;
    case.run(
        "putUnitSchedule",
        of_unit,
        json!({"plannedDate": "2026-11-24"}),
    )
    .await;
    case.run(
        "redistributeMyCourseSchedule",
        at,
        json!({"fromDate": "2026-11-03", "targetDate": "2026-11-30", "studyDays": 127}),
    )
    .await;
    case.run("getWorkspaceLearningToday", &[], json!({})).await;
    case.run("deleteCourseSchedule", at, json!({})).await;
    case.run("moveUnit", of_unit, json!({"parentId": ""})).await;
    case.run("deleteUnit", of_unit, json!({})).await;
    case.present("getDeletedUnits", at, &unit).await;
    case.run("restoreUnit", of_unit, json!({})).await;
}

/// Course study meetings, attendance, exams, and personal exam scores.
async fn course_events(case: &mut Case, course: &str, unit: &str, user: &str) {
    let at = &[("courseId", course)];
    let meeting = case
        .run(
            "createCourseMeeting",
            at,
            json!({
                "title": format!("secret {} meeting", case.label),
                "startsAt": 1_800_000_000_000_i64,
                "location": "room 1",
                "unitIds": [unit],
                "presenterId": user,
                "hostId": user,
                "notes": format!("secret {} meeting notes", case.label),
            }),
        )
        .await
        .value();
    let meeting_id = case.remember(&meeting, "id");
    case.present("listCourseMeetings", at, &meeting_id).await;
    let of_meeting = &[("courseId", course), ("meetingId", meeting_id.as_str())];
    case.run(
        "patchCourseMeeting",
        of_meeting,
        json!({"title": format!("secret {} meeting updated", case.label)}),
    )
    .await;
    case.run(
        "putMeetingAttendance",
        &[
            ("courseId", course),
            ("meetingId", meeting_id.as_str()),
            ("userId", user),
        ],
        json!({"status": "present"}),
    )
    .await;
    case.run("deleteCourseMeeting", of_meeting, json!({})).await;

    let exam = case
        .run(
            "createCourseExam",
            at,
            json!({
                "title": format!("secret {} exam", case.label),
                "examDate": "2026-12-01",
                "maxScore": 100.0,
                "description": format!("secret {} exam desc", case.label),
            }),
        )
        .await
        .value();
    let exam_id = case.remember(&exam, "id");
    let of_exam = &[("courseId", course), ("examId", exam_id.as_str())];
    case.run(
        "patchCourseExam",
        of_exam,
        json!({"title": format!("secret {} exam updated", case.label)}),
    )
    .await;
    case.run(
        "putMyExamScore",
        of_exam,
        json!({"score": 95.0, "note": format!("secret {} exam note", case.label)}),
    )
    .await;
    case.present("listCourseExams", at, &exam_id).await;
    case.run("deleteMyExamScore", of_exam, json!({})).await;
    case.run("deleteCourseExam", of_exam, json!({})).await;
}

/// Personal review schedules and study notes on a unit.
async fn unit_reviews_and_notes(case: &mut Case, course: &str, unit: &str) {
    let at = &[("courseId", course)];
    let of_unit = &[("courseId", course), ("unitId", unit)];
    let review = case
        .run(
            "scheduleUnitReview",
            of_unit,
            json!({"scheduledDate": "2020-01-01", "intervalDays": 1}),
        )
        .await
        .value()["id"]
        .as_str()
        .expect("a review")
        .to_owned();
    case.present("listMyCourseReviews", at, &review).await;
    case.present("getWorkspaceTodayReviews", &[], &review).await;
    let of_review = &[("courseId", course), ("reviewId", review.as_str())];
    case.run("completeUnitReview", of_review, json!({})).await;
    case.run("deleteUnitReview", of_review, json!({})).await;
    let note = case
        .run(
            "createUnitNote",
            of_unit,
            json!({"kind": "question", "content": format!("secret {} note", case.label)}),
        )
        .await
        .value()["id"]
        .as_str()
        .expect("a note")
        .to_owned();
    case.present("listMyUnitNotes", of_unit, &note).await;
    let of_note = &[("courseId", course), ("noteId", note.as_str())];
    case.run(
        "patchUnitNote",
        of_note,
        json!({"kind": "review", "content": format!("secret {} updated note", case.label)}),
    )
    .await;
    case.run("deleteUnitNote", of_note, json!({})).await;
}

/// The versions of the unit's body: two written, listed, the older read and gone back
/// to, and kept by hand.
async fn unit_versions(case: &mut Case, course: &str, unit: &str) {
    let of_unit = &[("courseId", course), ("unitId", unit)];
    for said in ["first", "second"] {
        let read = case.present("getUnit", of_unit, unit).await.value();
        let body = json!({"type": "doc", "content": [{"type": "paragraph", "content": [
            {"type": "text", "text": format!("secret {} {said} unit body", case.label)}]}]});
        case.run(
            "patchUnit",
            of_unit,
            json!({"readAt": read["updatedAt"], "body": body}),
        )
        .await;
    }
    let listed = case
        .run("getUnitBodyVersions", of_unit, json!({}))
        .await
        .value();
    let version = listed[1]["version"]
        .as_i64()
        .expect("an older unit version")
        .to_string();
    let of_version = &[
        ("courseId", course),
        ("unitId", unit),
        ("version", version.as_str()),
    ];
    case.run("getUnitBodyVersion", of_version, json!({})).await;
    case.run("restoreUnitBodyVersion", of_version, json!({}))
        .await;
    case.run("keepUnitBodyVersion", of_unit, json!({})).await;
}

/// A comment on the unit: written, listed, changed, its versions read, deleted and
/// brought back.
async fn unit_comments(case: &mut Case, course: &str, unit: &str) {
    let of_unit = &[("courseId", course), ("unitId", unit)];
    let said = |text: String| {
        json!({"type": "doc", "content": [{"type": "paragraph", "content": [
            {"type": "text", "text": text}]}]})
    };
    let body = said(format!("secret {} unit comment", case.label));
    let made = case
        .run("createUnitComment", of_unit, json!({ "body": body }))
        .await
        .value();
    let comment = case.remember(&made, "id");
    case.present("getUnitComments", of_unit, &comment).await;
    let of_comment = &[
        ("courseId", course),
        ("unitId", unit),
        ("commentId", comment.as_str()),
    ];
    let change =
        json!({"body": said("changed unit comment".to_owned()), "readAt": made["updatedAt"]});
    case.run("patchUnitComment", of_comment, change).await;
    case.run("getUnitCommentVersions", of_comment, json!({}))
        .await;
    case.run("deleteUnitComment", of_comment, json!({})).await;
    case.run("restoreUnitComment", of_comment, json!({})).await;
}
