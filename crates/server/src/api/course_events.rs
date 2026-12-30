//! Course study meetings, shared attendance, exams, and strictly personal exam scores.
//!
//! All routes live under `/w/{workspaceId}/courses/{courseId}/...` behind [`InCourse`],
//! enforcing session authentication, workspace membership, SSO policy, personal-space
//! password confirmation, and `ContainerKind::Course` isolation.

mod exams;

use axum::body::Bytes;
use axum::extract::Path;
use fvoci_model::{
    CourseMeeting, CourseMeetingPatch, MeetingAttendance, MeetingAttendanceUpdate, NewCourseMeeting,
};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::contract::params::{CourseId, MeetingId, MemberWorkspaceId, UserId};
use super::contract::tag;
use super::workspace::InCourse;
use super::{
    ApiResult, created, decode_object, json_response, no_content, require_container_permission,
    require_granted,
};
use super::{Delegated, Read};
use crate::app::{App, ContainerAccess};
use crate::error::AppError;
use crate::permissions::{ContainerPermission, Grant};

pub(super) fn routes() -> OpenApiRouter<App> {
    OpenApiRouter::new()
        .routes(routes!(
            handle_list_course_meetings,
            handle_create_course_meeting
        ))
        .routes(routes!(
            handle_patch_course_meeting,
            handle_delete_course_meeting
        ))
        .routes(routes!(handle_put_meeting_attendance))
        .merge(exams::routes())
}

async fn course_view_access(
    app: &App,
    user_id: &str,
    course_id: &str,
    denial: &str,
) -> Result<ContainerAccess, AppError> {
    let access = app.container_access(user_id, course_id).await?;
    let grant = access.as_ref().map_or(Grant::NONE, |found| found.grant);
    require_granted(grant, ContainerPermission::View, denial)?;
    access.ok_or_else(|| AppError::not_found("course"))
}

/// Study meetings of a course
///
/// Returns every study meeting of the course ordered by `startsAt` ascending, then by `id`.
/// Enrolled course members and course role managers (`ManageRoles`) receive per-member
/// `attendance` records (ordered by `userId`), with `updatedAt` populated only for
/// `ManageRoles` managers (`0` for non-manager members); unjoined open-course readers and
/// non-enrolled guests receive `attendance: []`. Non-course containers and
/// unreadable private courses answer 404.
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/courses/{courseId}/meetings",
    operation_id = "listCourseMeetings",
    tag = tag::COURSES,
    params(MemberWorkspaceId, CourseId),
    responses((status = 200, description = "The study meetings of the course.", body = Vec<CourseMeeting>)),
)]
async fn handle_list_course_meetings(
    Delegated(InCourse(ws), ..): Delegated<Read, InCourse>,
    Path((_, course_id)): Path<(String, String)>,
) -> ApiResult {
    let access = course_view_access(
        &ws.app,
        &ws.caller.user_id,
        &course_id,
        "access denied to course meetings",
    )
    .await?;
    let mut meetings = ws.app.list_course_meetings(&course_id).await?;
    let is_manager = access.grant.allows(ContainerPermission::ManageRoles);
    if !access.has_membership() && !is_manager {
        for meeting in &mut meetings {
            meeting.attendance.clear();
        }
    } else if !is_manager {
        for meeting in &mut meetings {
            for record in &mut meeting.attendance {
                record.updated_at = 0;
            }
        }
    }
    Ok(json_response(&meetings))
}

/// Create a study meeting in a course
///
/// Creates a study meeting on the course. Requires editor permission or above on the
/// course (or ownership of a personal-space course); viewers, commenters, and unjoined
/// open-course readers are refused with 403. Non-course containers, unreadable private
/// courses, and `presenterId`/`hostId` values that are not active enrolled course members
/// answer 404.
#[utoipa::path(
    post,
    path = "/w/{workspaceId}/courses/{courseId}/meetings",
    operation_id = "createCourseMeeting",
    tag = tag::COURSES,
    params(MemberWorkspaceId, CourseId),
    request_body = NewCourseMeeting,
    responses((status = 201, description = "The created study meeting.", body = CourseMeeting)),
)]
async fn handle_create_course_meeting(
    InCourse(ws): InCourse,
    Path((_, course_id)): Path<(String, String)>,
    body: Bytes,
) -> ApiResult {
    require_container_permission(
        &ws.app,
        &ws.caller.user_id,
        &course_id,
        ContainerPermission::ManageCards,
        "access denied to create course meeting",
    )
    .await?;
    let req: NewCourseMeeting = decode_object(&body)?;
    let validated = req.check_request()?;
    let meeting = ws.app.create_course_meeting(&course_id, &validated).await?;
    Ok(created(&meeting))
}

/// Update a study meeting in a course
///
/// Updates fields of a study meeting. Omitted fields are left unchanged; sending `null`
/// for `presenterId` or `hostId` clears that assignment. Requires editor permission or
/// above on the course (or ownership of a personal-space course).
#[utoipa::path(
    patch,
    path = "/w/{workspaceId}/courses/{courseId}/meetings/{meetingId}",
    operation_id = "patchCourseMeeting",
    tag = tag::COURSES,
    params(MemberWorkspaceId, CourseId, MeetingId),
    request_body = CourseMeetingPatch,
    responses((status = 200, description = "The updated study meeting.", body = CourseMeeting)),
)]
async fn handle_patch_course_meeting(
    InCourse(ws): InCourse,
    Path((_, course_id, meeting_id)): Path<(String, String, String)>,
    body: Bytes,
) -> ApiResult {
    require_container_permission(
        &ws.app,
        &ws.caller.user_id,
        &course_id,
        ContainerPermission::ManageCards,
        "access denied to update course meeting",
    )
    .await?;
    let patch: CourseMeetingPatch = decode_object(&body)?;
    let change = patch.check_request()?;
    let meeting = ws
        .app
        .patch_course_meeting(&course_id, &meeting_id, &change)
        .await?;
    Ok(json_response(&meeting))
}

/// Delete a study meeting in a course
///
/// Permanently deletes a study meeting and its attendance records. Requires editor
/// permission or above on the course (or ownership of a personal-space course).
#[utoipa::path(
    delete,
    path = "/w/{workspaceId}/courses/{courseId}/meetings/{meetingId}",
    operation_id = "deleteCourseMeeting",
    tag = tag::COURSES,
    params(MemberWorkspaceId, CourseId, MeetingId),
    responses((status = 204, description = "The study meeting was deleted.")),
)]
async fn handle_delete_course_meeting(
    InCourse(ws): InCourse,
    Path((_, course_id, meeting_id)): Path<(String, String, String)>,
) -> ApiResult {
    require_container_permission(
        &ws.app,
        &ws.caller.user_id,
        &course_id,
        ContainerPermission::ManageCards,
        "access denied to delete course meeting",
    )
    .await?;
    ws.app
        .delete_course_meeting(&course_id, &meeting_id)
        .await?;
    Ok(no_content())
}

/// Record attendance on a course study meeting
///
/// Creates or updates `userId`'s attendance status (`present`, `late`, `absent`, or
/// `excused`) on the meeting.
///
/// Permission rules:
/// - Course editors, course admins, and personal-space owners may record attendance for
///   any active enrolled course member.
/// - Any enrolled course member (including viewers, commenters, and invited guests) may
///   record their own attendance when `userId` matches the caller.
/// - Unjoined open-course readers, and viewers/commenters attempting to modify another
///   member's attendance, are refused with 403.
/// - Non-course containers, unreadable private courses, unknown meetings, and target
///   users who are not active enrolled course members answer 404.
#[utoipa::path(
    put,
    path = "/w/{workspaceId}/courses/{courseId}/meetings/{meetingId}/attendance/{userId}",
    operation_id = "putMeetingAttendance",
    tag = tag::COURSES,
    params(MemberWorkspaceId, CourseId, MeetingId, UserId),
    request_body = MeetingAttendanceUpdate,
    responses((status = 200, description = "The updated attendance record.", body = MeetingAttendance)),
)]
async fn handle_put_meeting_attendance(
    InCourse(ws): InCourse,
    Path((_, course_id, meeting_id, target_user_id)): Path<(String, String, String, String)>,
    body: Bytes,
) -> ApiResult {
    let caller_id = ws.caller.user_id.as_str();
    let access = course_view_access(
        &ws.app,
        caller_id,
        &course_id,
        "access denied to record meeting attendance",
    )
    .await?;
    let can_edit_any = access.grant.allows(ContainerPermission::ManageCards);
    let can_edit_self = caller_id == target_user_id && access.has_membership();
    if !can_edit_any && !can_edit_self {
        return Err(AppError::forbidden(
            "only course editors or the member themselves may update attendance",
        ));
    }
    let update: MeetingAttendanceUpdate = decode_object(&body)?;
    let attendance = ws
        .app
        .put_meeting_attendance(&course_id, &meeting_id, &target_user_id, update.status)
        .await?;
    Ok(json_response(&attendance))
}
