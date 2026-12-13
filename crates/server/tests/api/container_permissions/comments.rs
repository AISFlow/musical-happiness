//! S8 API integration tests: per-comment `canEdit` and `canDelete` on block comments
//! (cards, wiki pages, course units, trip notes) and inline comments, each verified
//! against the actual `PATCH` and `DELETE` handlers in both allowed and denied cases.

use fvoci_model::Container;
use serde_json::{Value, json};

use super::{doc, find_by_key, post_container, put_member};
use crate::common::{Client, Setup, TEST_WS};

#[derive(Clone, Copy)]
enum CommentRights {
    None,
    EditAndDelete,
}

fn assert_comment_flags(list: &Value, id: &str, rights: CommentRights) {
    let (can_edit, can_delete) = match rights {
        CommentRights::None => (false, false),
        CommentRights::EditAndDelete => (true, true),
    };
    let item = find_by_key(list, "id", id);
    assert_eq!(item["canEdit"], json!(can_edit), "comment canEdit mismatch");
    assert_eq!(
        item["canDelete"],
        json!(can_delete),
        "comment canDelete mismatch"
    );
}

/// Verifies `canEdit`/`canDelete` flags AND actual `PATCH`/`DELETE` handler responses for
/// both author (`commenter`) and container admin (`admin`) on any comment parent route.
async fn assert_parent_comment_rights_and_handlers(
    comments_path: &str,
    admin: &Client,
    commenter: &Client,
) {
    let admin_c: Value = admin
        .post(comments_path, &json!({"body": doc("admin comment")}))
        .await
        .created_json();
    let com_c: Value = commenter
        .post(comments_path, &json!({"body": doc("commenter comment")}))
        .await
        .created_json();
    let com_own_del: Value = commenter
        .post(comments_path, &json!({"body": doc("commenter temp")}))
        .await
        .created_json();
    let admin_c_id = admin_c["id"].as_str().expect("admin comment id");
    let com_c_id = com_c["id"].as_str().expect("commenter comment id");
    let com_del_id = com_own_del["id"].as_str().expect("temp comment id");

    // Commenter sees own comments as true/true and admin's comment as false/false.
    let c_list: Value = commenter.get(comments_path).await.ok_json();
    assert_comment_flags(&c_list, admin_c_id, CommentRights::None);
    assert_comment_flags(&c_list, com_c_id, CommentRights::EditAndDelete);
    assert_comment_flags(&c_list, com_del_id, CommentRights::EditAndDelete);

    // Where flags are false, PATCH and DELETE return 403.
    commenter
        .patch(
            &format!("{comments_path}/{admin_c_id}"),
            &json!({"body": doc("hijack"), "readAt": admin_c["updatedAt"]}),
        )
        .await
        .check_forbidden();
    commenter
        .delete(&format!("{comments_path}/{admin_c_id}"))
        .await
        .check_forbidden();

    // Where flags are true for the author, PATCH returns 200 and DELETE returns 204.
    let com_edited: Value = commenter
        .patch(
            &format!("{comments_path}/{com_c_id}"),
            &json!({"body": doc("commenter edited"), "readAt": com_c["updatedAt"]}),
        )
        .await
        .ok_json();
    commenter
        .delete(&format!("{comments_path}/{com_del_id}"))
        .await
        .check_no_content();

    // Admin sees commenter's comment as true/true, and both PATCH (200) and DELETE (204) work.
    let a_list: Value = admin.get(comments_path).await.ok_json();
    assert_comment_flags(&a_list, com_c_id, CommentRights::EditAndDelete);
    admin
        .patch(
            &format!("{comments_path}/{com_c_id}"),
            &json!({"body": doc("admin moderated"), "readAt": com_edited["updatedAt"]}),
        )
        .await
        .check_ok();
    admin
        .delete(&format!("{comments_path}/{com_c_id}"))
        .await
        .check_no_content();
}

/// S8: Block comment lists on cards and wiki pages return `canEdit` and `canDelete`
/// matching the exact `PATCH`/`DELETE` handlers across roles and demotion.
#[tokio::test]
async fn card_and_page_comments_can_edit_and_can_delete_match_handlers() {
    let th = Setup::native().start().await.init_basic().await;
    let (admin, commenter) = (&th.client, &th.client2);
    let commenter_id = commenter.me().await.id;
    let editor = th.add_user("editor-user").await;
    let viewer = th.add_user("viewer-user").await;

    let board = post_container(
        admin,
        TEST_WS,
        "boards",
        json!({"visibility": "private", "title": "Comment Board"}),
    )
    .await;
    put_member(admin, TEST_WS, &board.id, &commenter_id, "commenter").await;
    put_member(admin, TEST_WS, &board.id, &editor.me().await.id, "editor").await;
    put_member(admin, TEST_WS, &board.id, &viewer.me().await.id, "viewer").await;

    let card: Value = admin
        .post(
            &format!("{TEST_WS}/boards/{}/cards", board.id),
            &json!({"title": "Card 1"}),
        )
        .await
        .created_json();
    let card_comments = format!(
        "{TEST_WS}/boards/{}/cards/{}/comments",
        board.id,
        card["id"].as_str().expect("card id")
    );
    assert_parent_comment_rights_and_handlers(&card_comments, admin, commenter).await;

    // Verify viewer/editor non-author flags and demotion clears former author's rights.
    let com_c: Value = commenter
        .post(&card_comments, &json!({"body": doc("to demote")}))
        .await
        .created_json();
    let com_c_id = com_c["id"].as_str().expect("id");
    assert_comment_flags(
        &viewer.get(&card_comments).await.ok_json(),
        com_c_id,
        CommentRights::None,
    );
    assert_comment_flags(
        &editor.get(&card_comments).await.ok_json(),
        com_c_id,
        CommentRights::None,
    );
    admin
        .put(
            &format!("{TEST_WS}/containers/{}/members/{commenter_id}", board.id),
            &json!({"role": "viewer"}),
        )
        .await
        .check_ok();
    assert_comment_flags(
        &commenter.get(&card_comments).await.ok_json(),
        com_c_id,
        CommentRights::None,
    );
    commenter
        .patch(
            &format!("{card_comments}/{com_c_id}"),
            &json!({"body": doc("demoted"), "readAt": com_c["updatedAt"]}),
        )
        .await
        .check_forbidden();
    commenter
        .delete(&format!("{card_comments}/{com_c_id}"))
        .await
        .check_forbidden();

    // Wiki page comments: verify flags + actual PATCH/DELETE handlers in both directions.
    let wiki = post_container(
        admin,
        TEST_WS,
        "wikis",
        json!({"visibility": "private", "title": "Comment Wiki"}),
    )
    .await;
    put_member(admin, TEST_WS, &wiki.id, &commenter_id, "commenter").await;
    let page: Value = admin
        .post(
            &format!("{TEST_WS}/wikis/{}/pages", wiki.id),
            &json!({"title": "Spec"}),
        )
        .await
        .created_json();
    let page_comments = format!(
        "{TEST_WS}/wikis/{}/pages/{}/comments",
        wiki.id,
        page["id"].as_str().expect("page id")
    );
    assert_parent_comment_rights_and_handlers(&page_comments, admin, commenter).await;

    th.teardown().await;
}

/// S8: Course unit and trip note comments return `canEdit` and `canDelete` matching the
/// actual `PATCH` and `DELETE` handlers in both allowed and denied directions.
#[tokio::test]
async fn course_unit_and_trip_note_comments_carry_can_edit_and_can_delete() {
    let th = Setup::native().start().await.init_basic().await;
    let (admin, commenter) = (&th.client, &th.client2);
    let commenter_id = commenter.me().await.id;

    let course: Container = admin
        .post(
            &format!("{TEST_WS}/courses"),
            &json!({"visibility": "private", "title": "Comment Course"}),
        )
        .await
        .created_json();
    put_member(admin, TEST_WS, &course.id, &commenter_id, "commenter").await;
    let chapter: Value = admin
        .post(
            &format!("{TEST_WS}/courses/{}/units", course.id),
            &json!({"kind": "chapter", "title": "Ch1"}),
        )
        .await
        .created_json();
    let unit: Value = admin
        .post(
            &format!("{TEST_WS}/courses/{}/units", course.id),
            &json!({"parentId": chapter["id"], "title": "U1"}),
        )
        .await
        .created_json();
    let unit_comments = format!(
        "{TEST_WS}/courses/{}/units/{}/comments",
        course.id,
        unit["id"].as_str().expect("unit id")
    );
    assert_parent_comment_rights_and_handlers(&unit_comments, admin, commenter).await;

    let trip: Container = admin
        .post(
            &format!("{TEST_WS}/trips"),
            &json!({"visibility": "private", "title": "Comment Trip"}),
        )
        .await
        .created_json();
    put_member(admin, TEST_WS, &trip.id, &commenter_id, "commenter").await;
    let note: Value = admin
        .post(
            &format!("{TEST_WS}/trips/{}/notes", trip.id),
            &json!({"sectionKind": "overview", "title": "Overview"}),
        )
        .await
        .created_json();
    let trip_comments = format!(
        "{TEST_WS}/trips/{}/notes/{}/comments",
        trip.id,
        note["id"].as_str().expect("note id")
    );
    assert_parent_comment_rights_and_handlers(&trip_comments, admin, commenter).await;

    th.teardown().await;
}

/// S8: Inline comment threads and messages stamp `canEdit` (author-only) and `canDelete`
/// (author or container admin) matching `PATCH` (403 for admin on other's message) and
/// `DELETE` (204 for admin on other's message).
#[tokio::test]
async fn inline_comment_can_edit_and_can_delete_match_handlers() {
    let th = Setup::native().start().await.init_basic().await;
    let (admin, commenter) = (&th.client, &th.client2);
    let commenter_id = commenter.me().await.id;
    let viewer = th.add_user("inline-viewer").await;
    let viewer_id = viewer.me().await.id;

    let wiki: Container = admin
        .post(
            &format!("{TEST_WS}/wikis"),
            &json!({"visibility": "private", "title": "Inline Wiki"}),
        )
        .await
        .created_json();
    put_member(admin, TEST_WS, &wiki.id, &commenter_id, "commenter").await;
    put_member(admin, TEST_WS, &wiki.id, &viewer_id, "viewer").await;

    let page: Value = admin
        .post(
            &format!("{TEST_WS}/wikis/{}/pages", wiki.id),
            &json!({"title": "Spec Page"}),
        )
        .await
        .created_json();
    let page_id = page["id"].as_str().expect("page id");

    let inline_base = format!("{TEST_WS}/blocks/{page_id}/inline-threads");
    let thread: Value = commenter
        .post(
            &inline_base,
            &json!({"anchorQuote": "key line", "body": "commenter inline"}),
        )
        .await
        .created_json();
    let thread_id = thread["id"].as_str().expect("thread id");
    let m1_id = thread["messages"][0]["id"].as_str().expect("m1 id");
    assert_eq!(thread["messages"][0]["canEdit"], json!(true));
    assert_eq!(thread["messages"][0]["canDelete"], json!(true));

    let m2: Value = admin
        .post(
            &format!("{inline_base}/{thread_id}/messages"),
            &json!({"body": "admin reply"}),
        )
        .await
        .created_json();
    let m2_id = m2["id"].as_str().expect("m2 id");
    assert_eq!(m2["canEdit"], json!(true));
    assert_eq!(m2["canDelete"], json!(true));

    let msg_by_id = |threads: &Value, mid: &str| -> Value {
        threads[0]["messages"]
            .as_array()
            .expect("messages")
            .iter()
            .find(|m| m["id"] == json!(mid))
            .cloned()
            .expect("inline comment message missing")
    };

    let admin_threads: Value = admin.get(&inline_base).await.ok_json();
    assert_eq!(msg_by_id(&admin_threads, m1_id)["canEdit"], json!(false));
    assert_eq!(msg_by_id(&admin_threads, m1_id)["canDelete"], json!(true));
    assert_eq!(msg_by_id(&admin_threads, m2_id)["canEdit"], json!(true));
    assert_eq!(msg_by_id(&admin_threads, m2_id)["canDelete"], json!(true));

    let com_threads: Value = commenter.get(&inline_base).await.ok_json();
    assert_eq!(msg_by_id(&com_threads, m1_id)["canEdit"], json!(true));
    assert_eq!(msg_by_id(&com_threads, m1_id)["canDelete"], json!(true));
    assert_eq!(msg_by_id(&com_threads, m2_id)["canEdit"], json!(false));
    assert_eq!(msg_by_id(&com_threads, m2_id)["canDelete"], json!(false));

    let view_threads: Value = viewer.get(&inline_base).await.ok_json();
    assert_eq!(msg_by_id(&view_threads, m1_id)["canEdit"], json!(false));
    assert_eq!(msg_by_id(&view_threads, m1_id)["canDelete"], json!(false));

    admin
        .patch(
            &format!("{inline_base}/{thread_id}/messages/{m1_id}"),
            &json!({"body": "admin edit denied"}),
        )
        .await
        .check_forbidden();
    admin
        .delete(&format!("{inline_base}/{thread_id}/messages/{m1_id}"))
        .await
        .check_no_content();

    th.teardown().await;
}
