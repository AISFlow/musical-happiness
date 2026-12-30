//! Rows for the tables that came after boards and cards, which `something_in_every_table`
//! stores for each organization: a time entry, an assignee with a notice of what is due, a
//! team on a board, and a course with all it holds.

use super::*;

/// A completed time entry of the user on a card of the organization.
pub(super) async fn a_time_entry(store: &Store, board: &Container, card_id: &str, user_id: &str) {
    let entry = fvoci_store::NewStoredTimeEntry {
        workspace_id: Some(&board.workspace_id),
        container_id: Some(&board.id),
        block_id: Some(card_id),
        target_kind: Some(fvoci_model::TimeTargetKind::Card),
        target_title: Some("tenancy card"),
        kind: fvoci_model::TimeEntryKind::Work,
        note: "tenancy entry",
    };
    store
        .create_time_entry(user_id, &entry, 1000, 2000, 2000)
        .await
        .expect("a time entry is stored");
}

pub(super) async fn a_card_assignee_and_due_notice(
    store: &Store,
    board: &Container,
    card_id: &str,
    user_id: &str,
) {
    let assignee_prop = new_id();
    let due_prop = new_id();
    store
        .patch_container(
            &board.id,
            &fvoci_model::ContainerPatch {
                updated_card_properties: vec![
                    fvoci_model::CardPropertyDefinition::new(
                        assignee_prop.clone(),
                        "Assignee",
                        fvoci_model::PropertyType::Person,
                    ),
                    fvoci_model::CardPropertyDefinition::new(
                        due_prop.clone(),
                        "Due",
                        fvoci_model::PropertyType::Date,
                    ),
                ],
                ..fvoci_model::ContainerPatch::default()
            },
            user_id,
        )
        .await
        .expect("board properties patched");
    let mut updated_props = fvoci_model::JsonMap::new();
    updated_props.insert(assignee_prop, serde_json::Value::String(user_id.to_owned()));
    updated_props.insert(due_prop, serde_json::json!({"from": "2026-11-26"}));
    store
        .patch_block(
            card_id,
            &fvoci_model::BlockPatch {
                property_changes: fvoci_model::PropertyChanges {
                    updated: updated_props,
                    deleted: Vec::new(),
                },
                ..fvoci_model::BlockPatch::default()
            },
            user_id,
        )
        .await
        .expect("card assigned with due date");
    let org_id = store
        .tenant()
        .org_id()
        .expect("organization-scoped store handle");
    store
        .notify_due_soon_card(
            &fvoci_store::DueSoonCardCandidate {
                org_id,
                org_kind: fvoci_model::OrgKind::Shared,
                workspace_id: board.workspace_id.clone(),
                board_id: board.id.clone(),
                board_title: board.title.clone(),
                card_id: card_id.to_owned(),
                card_title: String::new(),
                user_id: user_id.to_owned(),
                user_email: String::new(),
                due_date: "2026-11-26".to_owned(),
                due_millis: None,
                user_time_zone: "auto".to_owned(),
                user_language: "auto".to_owned(),
            },
            "2026-11-26",
            fvoci_model::DueReminderKind::DayBefore,
            3000,
            100,
            None,
        )
        .await
        .expect("due notice stored");
}

/// Real rows in all three group tables, so every organization wall is exercised.
pub(super) async fn a_team_on_board(store: &Store, board: &Container, user_id: &str) {
    let group = store
        .create_team(&board.workspace_id, user_id, user_id)
        .await
        .expect("a team is stored");
    store
        .add_team_member(&board.workspace_id, &group, user_id, user_id)
        .await
        .expect("a team member is stored");
    store.execute_unchecked(&format!(
        "INSERT INTO container_teams (container_id, team_id, workspace_id, role) VALUES ('{}', '{group}', '{}', 'editor')",
        board.id, board.workspace_id
    )).await.expect("the team has a board role");
}

/// Course with unit, progress, meetings, exams, reviews, notes, schedule, FSRS cards, routines.
pub(super) async fn a_course_with_progress(store: &Store, workspace_id: &str, user_id: &str) {
    let mut course = Container {
        id: new_id(),
        workspace_id: workspace_id.to_owned(),
        visibility: ContainerVisibility::Private,
        kind: ContainerKind::Course,
        title: "a course".to_owned(),
        ..Container::default()
    };
    store
        .insert_container_with_admin(&mut course, user_id)
        .await
        .expect("a course is stored");
    let unit = store
        .create_unit(
            &course.id,
            &NewUnit {
                title: "unit 1".to_owned(),
                ..NewUnit::default()
            },
            CourseLimits::DEFAULT,
            user_id,
        )
        .await
        .expect("a unit is stored")
        .first;
    store
        .upsert_unit_progress(
            &course.id,
            &unit.id,
            user_id,
            &UnitProgressChange {
                completion: CompletionChange::Complete,
                last_position: LastPositionChange::Set("p1".to_owned()),
            },
        )
        .await
        .expect("unit progress is stored");
    seed_course_meetings_and_exams(store, &course.id, &unit.id, user_id).await;
    store
        .schedule_unit_review(
            &course.id,
            &unit.id,
            user_id,
            &NewUnitReview {
                scheduled_date: "2026-11-25".to_owned(),
                interval_days: 1,
            },
            None,
        )
        .await
        .expect("unit review is stored");
    store
        .create_unit_note(
            &course.id,
            &unit.id,
            user_id,
            &NewUnitNote {
                kind: UnitNoteKind::Question,
                content: "why does RLS hold?".to_owned(),
            },
        )
        .await
        .expect("unit note is stored");
    store
        .upsert_course_schedule(
            &course.id,
            &ValidatedCourseSchedule {
                start_date: "2026-11-01".parse().expect("start date"),
                target_date: "2026-11-30".parse().expect("target date"),
                study_days: StudyDays::try_new(STUDY_DAYS_WEEKDAYS).expect("weekdays"),
                auto_assign: false,
            },
            user_id,
        )
        .await
        .expect("course schedule is stored");
    crate::routines::seed_tenancy(store, workspace_id, &course.id, &unit.id, user_id).await;
}

async fn seed_course_meetings_and_exams(
    store: &Store,
    course_id: &str,
    unit_id: &str,
    user_id: &str,
) {
    let meeting = store
        .create_course_meeting(
            course_id,
            &NewCourseMeeting {
                title: "weekly sync".to_owned(),
                starts_at: 1_800_000_000_000,
                location: "room 1".to_owned(),
                unit_ids: vec![unit_id.to_owned()],
                presenter_id: Some(user_id.to_owned()),
                host_id: Some(user_id.to_owned()),
                notes: "agenda".to_owned(),
            }
            .check_request()
            .expect("valid meeting"),
        )
        .await
        .expect("course meeting is stored");
    store
        .upsert_meeting_attendance(course_id, &meeting.id, user_id, AttendanceStatus::Present)
        .await
        .expect("meeting attendance is stored");
    crate::course_exam_deadlines::seed_tenancy(store, course_id, user_id).await;
}
