//! S8 API integration tests: per-comment `canEdit` and `canDelete` on block comments
//! (cards, wiki pages, course units, trip notes) and inline comments, each verified
//! against the actual `PATCH` and `DELETE` handlers in both allowed and denied cases.

use crate::common::Setup;
use crate::steps::Steps;

/// Verifies `canEdit`/`canDelete` flags AND actual `PATCH`/`DELETE` handler responses for
/// both author (`member`, a commenter) and container admin (the first user) on any comment
/// parent route.
async fn assert_parent_comment_rights_and_handlers(steps: &mut Steps, comments: &str) {
    let comments = steps.filled(comments);
    steps.name("comments", comments);
    // Where flags are false, PATCH and DELETE return 403; where they are true, PATCH returns
    // 200 and DELETE returns 204, for the author and for the admin.
    let asked = r#"
POST {comments} {"body": {says admin comment}} => 201 | of-admin=/id | read-admin=/updatedAt
member: POST {comments} {"body": {says commenter comment}} => 201 | own=/id | read-own=/updatedAt
member: POST {comments} {"body": {says commenter temp}} => 201 | temp=/id
member: GET {comments} => 200 | some {"id": "{of-admin}", "canEdit": false, "canDelete": false}
  | some {"id": "{own}", "canEdit": true, "canDelete": true}
  | some {"id": "{temp}", "canEdit": true, "canDelete": true}
member: PATCH {comments}/{of-admin} {"body": {says hijack}, "readAt": {read-admin}} => 403
member: DELETE {comments}/{of-admin} => 403
member: PATCH {comments}/{own} {"body": {says commenter edited}, "readAt": {read-own}} => 200 | read-own=/updatedAt
member: DELETE {comments}/{temp} => 204
GET {comments} => 200 | some {"id": "{own}", "canEdit": true, "canDelete": true}
PATCH {comments}/{own} {"body": {says admin moderated}, "readAt": {read-own}} => 200
DELETE {comments}/{own} => 204"#;
    steps.run(asked).await;
}

/// S8: Block comment lists on cards and wiki pages return `canEdit` and `canDelete`
/// matching the exact `PATCH`/`DELETE` handlers across roles and demotion.
#[tokio::test]
async fn card_and_page_comments_can_edit_and_can_delete_match_handlers() {
    let th = Setup::native().start().await.init_basic().await;
    let mut steps = Steps::of(&th);
    steps.identify("member").await;
    steps.new_person(&th, "editor").await;
    steps.new_person(&th, "viewer").await;
    let asked = r#"
POST {ws}/boards {"visibility": "private", "title": "Comment Board"} => 201 | board=/id
POST {ws}/containers/{board}/members {"userId": "{member}", "role": "commenter"} => 200
POST {ws}/containers/{board}/members {"userId": "{editor}", "role": "editor"} => 200
POST {ws}/containers/{board}/members {"userId": "{viewer}", "role": "viewer"} => 200
POST {ws}/boards/{board}/cards {"title": "Card 1"} => 201 | card=/id"#;
    steps.run(asked).await;
    let of_card = "{ws}/boards/{board}/cards/{card}/comments";
    assert_parent_comment_rights_and_handlers(&mut steps, of_card).await;

    // Whoever is not the author has no right to it, an editor neither, and demotion clears
    // the former author's. Then the comments of a wiki page.
    let asked = r#"
member: POST {comments} {"body": {says to demote}} => 201 | own=/id | read-own=/updatedAt
viewer, editor: GET {comments} => 200 | some {"id": "{own}", "canEdit": false, "canDelete": false}
PUT {ws}/containers/{board}/members/{member} {"role": "viewer"} => 200
member: GET {comments} => 200 | some {"id": "{own}", "canEdit": false, "canDelete": false}
member: PATCH {comments}/{own} {"body": {says demoted}, "readAt": {read-own}} => 403
member: DELETE {comments}/{own} => 403
POST {ws}/wikis {"visibility": "private", "title": "Comment Wiki"} => 201 | wiki=/id
POST {ws}/containers/{wiki}/members {"userId": "{member}", "role": "commenter"} => 200
POST {ws}/wikis/{wiki}/pages {"title": "Spec"} => 201 | page=/id"#;
    steps.run(asked).await;
    let of_page = "{ws}/wikis/{wiki}/pages/{page}/comments";
    assert_parent_comment_rights_and_handlers(&mut steps, of_page).await;
    th.teardown().await;
}

/// S8: Course unit and trip note comments return `canEdit` and `canDelete` matching the
/// actual `PATCH` and `DELETE` handlers in both allowed and denied directions.
#[tokio::test]
async fn course_unit_and_trip_note_comments_carry_can_edit_and_can_delete() {
    let th = Setup::native().start().await.init_basic().await;
    let mut steps = Steps::of(&th);
    steps.identify("member").await;
    let asked = r#"
POST {ws}/courses {"visibility": "private", "title": "Comment Course"} => 201 | course=/id
POST {ws}/containers/{course}/members {"userId": "{member}", "role": "commenter"} => 200
POST {ws}/courses/{course}/units {"kind": "chapter", "title": "Ch1"} => 201 | chapter=/id
POST {ws}/courses/{course}/units {"parentId": "{chapter}", "title": "U1"} => 201 | unit=/id
POST {ws}/trips {"visibility": "private", "title": "Comment Trip"} => 201 | trip=/id
POST {ws}/containers/{trip}/members {"userId": "{member}", "role": "commenter"} => 200
POST {ws}/trips/{trip}/notes {"sectionKind": "overview", "title": "Overview"} => 201 | note=/id"#;
    steps.run(asked).await;
    for parent in ["courses/{course}/units/{unit}", "trips/{trip}/notes/{note}"] {
        let comments = format!("{{ws}}/{parent}/comments");
        assert_parent_comment_rights_and_handlers(&mut steps, &comments).await;
    }
    th.teardown().await;
}

/// S8: Inline comment threads and messages stamp `canEdit` (author-only) and `canDelete`
/// (author or container admin) matching `PATCH` (403 for admin on other's message) and
/// `DELETE` (204 for admin on other's message).
#[tokio::test]
async fn inline_comment_can_edit_and_can_delete_match_handlers() {
    let th = Setup::native().start().await.init_basic().await;
    let mut steps = Steps::of(&th);
    steps.identify("member").await;
    steps.new_person(&th, "viewer").await;
    let asked = r#"
POST {ws}/wikis {"visibility": "private", "title": "Inline Wiki"} => 201 | wiki=/id
POST {ws}/containers/{wiki}/members {"userId": "{member}", "role": "commenter"} => 200
POST {ws}/containers/{wiki}/members {"userId": "{viewer}", "role": "viewer"} => 200
POST {ws}/wikis/{wiki}/pages {"title": "Spec Page"} => 201 | page=/id
member: POST {ws}/blocks/{page}/inline-threads {"anchorQuote": "key line", "body": "commenter inline"} => 201
  | thread=/id | one=/messages/0/id | /messages/0 has {"canEdit": true, "canDelete": true}
POST {ws}/blocks/{page}/inline-threads/{thread}/messages {"body": "admin reply"} => 201 | two=/id
  | has {"canEdit": true, "canDelete": true}
GET {ws}/blocks/{page}/inline-threads => 200
  | /0/messages some {"id": "{one}", "canEdit": false, "canDelete": true}
  | /0/messages some {"id": "{two}", "canEdit": true, "canDelete": true}
member: GET {ws}/blocks/{page}/inline-threads => 200
  | /0/messages some {"id": "{one}", "canEdit": true, "canDelete": true}
  | /0/messages some {"id": "{two}", "canEdit": false, "canDelete": false}
viewer: GET {ws}/blocks/{page}/inline-threads => 200
  | /0/messages some {"id": "{one}", "canEdit": false, "canDelete": false}
PATCH {ws}/blocks/{page}/inline-threads/{thread}/messages/{one} {"body": "admin edit denied"} => 403
DELETE {ws}/blocks/{page}/inline-threads/{thread}/messages/{one} => 204"#;
    steps.run(asked).await;
    th.teardown().await;
}
