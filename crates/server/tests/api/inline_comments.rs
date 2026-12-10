//! API integration tests for anchored inline text-range comment threads:
//! CRUD on Wiki pages & Board cards, comment-only permissions without edit rights,
//! author-only edit vs admin delete, resolve/reopen roles, `@mention` notification
//! delivery, visibility parity, and strict Diary isolation.

use fvoci_model::inline_comment::{InlineCommentMessage, InlineCommentStatus, InlineCommentThread};
use fvoci_model::{
    Block, BlockType, ContainerRole, ContainerVisibility, Notification, NotificationKind, OrgKind,
    UserWorkspace, new_id,
};
use reqwest::StatusCode;
use serde_json::json;

use crate::common::{Setup, TEST_WORKSPACE_ID, TEST_WS};

async fn create_wiki_page(
    th: &crate::common::TestServer,
    visibility: ContainerVisibility,
) -> (String, String) {
    let wiki: fvoci_model::Container = th
        .client
        .post(
            &format!("{TEST_WS}/wikis"),
            &json!({"title": "Review Wiki", "visibility": visibility}),
        )
        .await
        .created_json();
    let page: fvoci_model::Page = th
        .client
        .post(
            &format!("{TEST_WS}/wikis/{}/pages", wiki.id),
            &json!({"title": "RFC Doc"}),
        )
        .await
        .created_json();
    (wiki.id, page.id)
}

async fn add_container_role(
    th: &crate::common::TestServer,
    container_id: &str,
    user_id: &str,
    role: ContainerRole,
) {
    th.client
        .post(
            &format!("{TEST_WS}/containers/{container_id}/members"),
            &json!({"userId": user_id, "role": role}),
        )
        .await
        .check_ok();
}

#[tokio::test]
async fn inline_comments_lifecycle_on_wiki_and_board_card() {
    let th = Setup::local_mode().start().await.init_basic().await;
    let (_wiki_id, page_id) = create_wiki_page(&th, ContainerVisibility::Open).await;

    let base = format!("{TEST_WS}/blocks/{page_id}/inline-threads");
    let created: InlineCommentThread = th
        .client
        .post(
            &base,
            &json!({
                "anchorQuote": "important sentence",
                "body": "Please clarify this assumption",
            }),
        )
        .await
        .created_json();
    assert_eq!(created.anchor_quote, "important sentence");
    assert_eq!(created.status, InlineCommentStatus::Open);
    assert_eq!(created.messages.len(), 1);

    let reply: InlineCommentMessage = th
        .client
        .post(
            &format!("{base}/{}/messages", created.id),
            &json!({"body": "Added benchmark link"}),
        )
        .await
        .created_json();

    let edited: InlineCommentMessage = th
        .client
        .patch(
            &format!("{base}/{}/messages/{}", created.id, reply.id),
            &json!({"body": "Added PG18 benchmark link"}),
        )
        .await
        .ok_json();
    assert_eq!(edited.body, "Added PG18 benchmark link");
    assert!(edited.edited_at.is_some());

    let resolved: InlineCommentThread = th
        .client
        .post(&format!("{base}/{}/resolve", created.id), &json!({}))
        .await
        .ok_json();
    assert_eq!(resolved.status, InlineCommentStatus::Resolved);
    assert!(resolved.resolved_at.is_some());

    let open_list: Vec<InlineCommentThread> = th
        .client
        .get(&format!("{base}?status=open"))
        .await
        .ok_json();
    assert_eq!(open_list, Vec::new());

    let resolved_list: Vec<InlineCommentThread> = th
        .client
        .get(&format!("{base}?status=resolved"))
        .await
        .ok_json();
    assert_eq!(resolved_list.len(), 1);
    assert_eq!(resolved_list[0].messages.len(), 2);

    assert_eq!(
        th.client.get(&format!("{base}?status=bogus")).await.status,
        StatusCode::BAD_REQUEST
    );

    let reopened: InlineCommentThread = th
        .client
        .post(&format!("{base}/{}/reopen", created.id), &json!({}))
        .await
        .ok_json();
    assert_eq!(reopened.status, InlineCommentStatus::Open);
    assert_eq!(reopened.resolved_at, None);

    // Also works on a Board card body.
    let board = th
        .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Private)
        .await;
    let card_block = Block {
        id: new_id(),
        container_id: board.id.clone(),
        block_type: BlockType::Card,
        title: "Review Card".to_owned(),
        ..Block::default()
    };
    let cards = crate::blocks::insert(&th.client, &board.id, &[card_block]).await;
    let card_thread: InlineCommentThread = th
        .client
        .post(
            &format!("{TEST_WS}/blocks/{}/inline-threads", cards[0].id),
            &json!({"anchorQuote": "card prose", "body": "Inline card note"}),
        )
        .await
        .created_json();
    assert_eq!(card_thread.block_id, cards[0].id);

    th.teardown().await;
}

#[tokio::test]
async fn inline_comments_comment_only_and_viewer_rules() {
    let th = Setup::local_mode().start().await.init_basic().await;
    let commenter_client = &th.client2;
    let commenter = commenter_client.me().await;
    let viewer_client = th.add_user("inline-viewer").await;
    let viewer = viewer_client.me().await;

    let (wiki_id, page_id) = create_wiki_page(&th, ContainerVisibility::Private).await;
    add_container_role(&th, &wiki_id, &commenter.id, ContainerRole::Commenter).await;
    add_container_role(&th, &wiki_id, &viewer.id, ContainerRole::Viewer).await;

    let base = format!("{TEST_WS}/blocks/{page_id}/inline-threads");

    // Viewer can read, cannot create.
    viewer_client.get(&base).await.check_ok();
    assert_eq!(
        viewer_client
            .post(&base, &json!({"anchorQuote": "x", "body": "nope"}))
            .await
            .status,
        StatusCode::FORBIDDEN
    );

    // Commenter CANNOT edit the page itself, yet CAN create inline threads!
    assert_eq!(
        commenter_client
            .patch(
                &format!("{TEST_WS}/wikis/{wiki_id}/pages/{page_id}"),
                &json!({"title": "hijack"}),
            )
            .await
            .status,
        StatusCode::FORBIDDEN
    );
    let own_thread: InlineCommentThread = commenter_client
        .post(
            &base,
            &json!({
                "anchorQuote": "comment-only clause",
                "body": "Commenter feedback",
            }),
        )
        .await
        .created_json();

    // Commenter can edit & resolve/reopen their own thread.
    let own_msg_id = &own_thread.messages[0].id;
    commenter_client
        .patch(
            &format!("{base}/{}/messages/{own_msg_id}", own_thread.id),
            &json!({"body": "Edited commenter feedback"}),
        )
        .await
        .check_ok();
    commenter_client
        .post(&format!("{base}/{}/resolve", own_thread.id), &json!({}))
        .await
        .check_ok();
    commenter_client
        .post(&format!("{base}/{}/reopen", own_thread.id), &json!({}))
        .await
        .check_ok();

    // Admin creates a thread: commenter cannot resolve/edit/delete admin's thread.
    let admin_thread: InlineCommentThread = th
        .client
        .post(
            &base,
            &json!({"anchorQuote": "admin line", "body": "Admin note"}),
        )
        .await
        .created_json();
    let admin_msg_id = &admin_thread.messages[0].id;
    assert_eq!(
        commenter_client
            .post(&format!("{base}/{}/resolve", admin_thread.id), &json!({}))
            .await
            .status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        commenter_client
            .patch(
                &format!("{base}/{}/messages/{admin_msg_id}", admin_thread.id),
                &json!({"body": "tamper"}),
            )
            .await
            .status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        commenter_client
            .delete(&format!(
                "{base}/{}/messages/{admin_msg_id}",
                admin_thread.id
            ))
            .await
            .status,
        StatusCode::FORBIDDEN
    );

    th.teardown().await;
}

#[tokio::test]
async fn inline_comments_editor_and_admin_moderation_rules() {
    let th = Setup::local_mode().start().await.init_basic().await;
    let admin = th.client.me().await;
    let commenter_client = &th.client2;
    let commenter = commenter_client.me().await;
    let editor_client = th.add_user("inline-editor").await;
    let editor = editor_client.me().await;

    let (wiki_id, page_id) = create_wiki_page(&th, ContainerVisibility::Private).await;
    add_container_role(&th, &wiki_id, &commenter.id, ContainerRole::Commenter).await;
    add_container_role(&th, &wiki_id, &editor.id, ContainerRole::Editor).await;

    let base = format!("{TEST_WS}/blocks/{page_id}/inline-threads");
    let own_thread: InlineCommentThread = commenter_client
        .post(
            &base,
            &json!({"anchorQuote": "clause", "body": "Commenter note"}),
        )
        .await
        .created_json();
    let own_msg_id = &own_thread.messages[0].id;
    let admin_thread: InlineCommentThread = th
        .client
        .post(
            &base,
            &json!({"anchorQuote": "admin line", "body": "Admin note"}),
        )
        .await
        .created_json();
    let admin_msg_id = &admin_thread.messages[0].id;

    // Editor CAN resolve/reopen admin's thread, but CANNOT edit or delete admin's message.
    editor_client
        .post(&format!("{base}/{}/resolve", admin_thread.id), &json!({}))
        .await
        .check_ok();
    assert_eq!(
        editor_client
            .delete(&format!(
                "{base}/{}/messages/{admin_msg_id}",
                admin_thread.id
            ))
            .await
            .status,
        StatusCode::FORBIDDEN
    );

    // Admin CANNOT edit commenter's message (author-only), CAN delete commenter's message!
    assert_ne!(admin.id, commenter.id);
    assert_eq!(
        th.client
            .patch(
                &format!("{base}/{}/messages/{own_msg_id}", own_thread.id),
                &json!({"body": "admin overwrite"}),
            )
            .await
            .status,
        StatusCode::FORBIDDEN
    );
    th.client
        .delete(&format!("{base}/{}/messages/{own_msg_id}", own_thread.id))
        .await
        .check_no_content();
    let remaining: Vec<InlineCommentThread> = th.client.get(&base).await.ok_json();
    assert_eq!(
        remaining.len(),
        1,
        "deleting last message removed empty thread"
    );

    th.teardown().await;
}

#[tokio::test]
async fn inline_comments_mentions_and_diary_isolation_and_visibility_parity() {
    let th = Setup::local_mode().start().await.init_basic().await;
    let peer = th.client2.me().await;
    let outsider = th.add_user("inline-outsider").await;

    let (wiki_id, page_id) = create_wiki_page(&th, ContainerVisibility::Private).await;
    add_container_role(&th, &wiki_id, &peer.id, ContainerRole::Viewer).await;

    // Outsider cannot tell a private page from a missing or malformed block ID.
    let hidden = outsider
        .get(&format!("{TEST_WS}/blocks/{page_id}/inline-threads"))
        .await;
    let missing = outsider
        .get(&format!("{TEST_WS}/blocks/{}/inline-threads", new_id()))
        .await;
    let malformed = outsider
        .get(&format!("{TEST_WS}/blocks/not-a-uuid/inline-threads"))
        .await;
    assert_eq!(hidden.status, StatusCode::NOT_FOUND);
    assert_eq!(hidden.status, missing.status);
    assert_eq!(hidden.status, malformed.status);

    // Mentioning @peer delivers a Mention notification after tend; outsider gets none.
    th.client
        .post(
            &format!("{TEST_WS}/blocks/{page_id}/inline-threads"),
            &json!({
                "anchorQuote": "review me",
                "body": format!("Please check @{}", peer.username),
                "mentions": [outsider.me().await.id],
            }),
        )
        .await
        .check_created();
    fvoci_server::app::tend_notifications(&th.app).await;

    let peer_notifs: Vec<Notification> = th.client2.get("/notifications").await.ok_json();
    assert!(
        peer_notifs.iter().any(|n| {
            n.subject
                .as_ref()
                .is_some_and(|s| s.kind == NotificationKind::Mention)
        }),
        "mentioned reader received notification: {peer_notifs:?}"
    );
    let outsider_notifs: Vec<Notification> = outsider.get("/notifications").await.ok_json();
    assert_eq!(
        outsider_notifs,
        Vec::new(),
        "unreadable outsider must never receive notification"
    );

    // Diary isolation: inline comment routes refuse diary entries with 404 & emit 0 notifications.
    let workspaces: Vec<UserWorkspace> = th.client.get("/users/me/workspaces").await.ok_json();
    let own_ws = workspaces
        .iter()
        .find(|ws| ws.kind == OrgKind::Personal)
        .expect("personal workspace");
    let diary: fvoci_model::Container = th
        .client
        .post(
            &format!("/w/{}/diaries", own_ws.id),
            &json!({"title": "Secret Journal"}),
        )
        .await
        .created_json();
    let entry: fvoci_model::DiaryEntry = th
        .client
        .post(
            &format!("/w/{}/diaries/{}/entries", own_ws.id, diary.id),
            &json!({"date": "2026-12-09"}),
        )
        .await
        .created_json();
    let diary_base = format!("/w/{}/blocks/{}/inline-threads", own_ws.id, entry.id);
    assert_eq!(
        th.client.get(&diary_base).await.status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        th.client
            .post(
                &diary_base,
                &json!({"anchorQuote": "secret", "body": format!("@{}", peer.username)}),
            )
            .await
            .status,
        StatusCode::NOT_FOUND
    );

    th.teardown().await;
}

/// The next message of `kind` the socket hears, past any other.
async fn told(socket: &mut crate::websocket::Socket, kind: &str) -> serde_json::Value {
    while let Some(message) = socket.next_json(crate::websocket::PATIENCE).await {
        if message["type"] == json!(kind) {
            return message;
        }
    }
    panic!("the socket was never told {kind}");
}

/// Whoever reads the page as a member is told when its threads change (a thread started,
/// a reply, a thread resolved), with the block alone: they read the threads again.
#[tokio::test]
async fn inline_thread_changes_are_told_to_the_readers_of_the_block() {
    let th = Setup::local_mode().start().await.init_basic().await;
    let (wiki_id, page_id) = create_wiki_page(&th, ContainerVisibility::Private).await;
    let reader = th.client2.me().await;
    add_container_role(&th, &wiki_id, &reader.id, ContainerRole::Viewer).await;
    let mut socket = crate::websocket::Socket::connect_as(&th.client2).await;
    crate::websocket::subscribe_to_workspace(&th, &mut socket, TEST_WORKSPACE_ID, &reader.id).await;
    let changed = json!({
        "type": "inlineThreadsChanged",
        "workspaceId": TEST_WORKSPACE_ID,
        "containerId": wiki_id,
        "blockId": page_id,
    });

    let base = format!("{TEST_WS}/blocks/{page_id}/inline-threads");
    let thread: InlineCommentThread = th
        .client
        .post(&base, &json!({"anchorQuote": "q", "body": "a note"}))
        .await
        .created_json();
    assert_eq!(told(&mut socket, "inlineThreadsChanged").await, changed);
    th.client
        .post(
            &format!("{base}/{}/messages", thread.id),
            &json!({"body": "a reply"}),
        )
        .await
        .check_status(StatusCode::CREATED);
    assert_eq!(told(&mut socket, "inlineThreadsChanged").await, changed);
    th.client
        .post(&format!("{base}/{}/resolve", thread.id), &json!({}))
        .await
        .check_ok();
    assert_eq!(told(&mut socket, "inlineThreadsChanged").await, changed);

    th.teardown().await;
}

/// The relative positions, version 1, in base64, of `from` and `to` in the text of the
/// first line of the document of `state`: as a commenter's editor holds what it chose.
fn held_in(state: &[u8], from: u32, to: u32) -> serde_json::Value {
    use base64::Engine as _;
    use fvoci_collab::yrs::updates::decoder::Decode as _;
    use fvoci_collab::yrs::updates::encoder::Encode as _;
    use fvoci_collab::yrs::{
        Assoc, Doc, StickyIndex, Transact as _, Update, XmlFragment as _, XmlOut,
    };

    let doc = Doc::new();
    let update = Update::decode_v1(state).expect("a state");
    doc.transact_mut().apply_update(update).expect("applied");
    let root = doc.get_or_insert_xml_fragment(fvoci_collab::FIELD);
    let txn = doc.transact();
    let Some(XmlOut::Element(line)) = root.get(&txn, 0) else {
        panic!("no first line");
    };
    let Some(text @ XmlOut::Text(_)) = line.get(&txn, 0) else {
        panic!("no text in the first line");
    };
    let at = text.as_ptr();
    let encode = |index| {
        let held = StickyIndex::at(&txn, at, index, Assoc::After).expect("a position");
        base64::engine::general_purpose::STANDARD.encode(held.encode_v1())
    };
    json!({"start": encode(from), "end": encode(to)})
}

/// A commenter's editor writes nothing into a body: the server marks the text a new
/// thread of theirs quotes, where its `anchor` holds it, and the room sends it to them.
#[tokio::test]
async fn a_commenters_thread_is_marked_in_the_body_by_the_server() {
    let th = Setup::native().start().await.init_basic().await;
    let body = crate::rooms::paragraphs(&["Confirm rollout safety"]);
    let t = crate::rooms::table(&th, &body).await;
    let commenter = th.client2.me().await.id;
    crate::rooms::give(&th, &t.board_id, &commenter, "commenter").await;
    let mut reader = crate::rooms::Peer::connect(&th.client2, 102).await;
    let joined = reader.joined(TEST_WORKSPACE_ID, &t.card_id).await;
    assert_eq!(joined["mode"], json!("read"), "{joined}");
    let user = th.client.me().await.id;
    let app = th
        .app
        .enter_workspace_as(
            fvoci_server::app::Asker::with_password(&user),
            TEST_WORKSPACE_ID,
        )
        .await
        .expect("the membership is read")
        .expect("a member")
        .app;
    let state = th
        .app
        .collab()
        .open(&app, &t.card_id)
        .await
        .expect("open")
        .state;

    let base = format!("{TEST_WS}/blocks/{}/inline-threads", t.card_id);
    let thread: InlineCommentThread = th
        .client2
        .post(
            &base,
            &json!({"anchorQuote": "rollout safety", "body": "Who checks it?",
                "anchor": held_in(&state, 8, 22)}),
        )
        .await
        .created_json();
    assert_eq!(thread.anchored, Some(true));
    reader.settle().await;
    let marked = json!({"type": "paragraph", "content": [
        {"type": "text", "text": "Confirm "},
        {"type": "text", "text": "rollout safety",
            "marks": [{"type": "inlineComment", "attrs": {"threadId": thread.id}}]},
    ]});
    assert_eq!(reader.body().expect("a body")["content"], json!([marked]));

    // Text that is no longer the quote is not marked; the thread is kept all the same.
    let other: InlineCommentThread = th
        .client2
        .post(
            &base,
            &json!({"anchorQuote": "rollback plan", "body": "Missing?",
                "anchor": held_in(&state, 0, 7)}),
        )
        .await
        .created_json();
    assert_eq!(other.anchored, Some(false));
    let refused = th
        .client2
        .post(
            &base,
            &json!({"anchorQuote": "q", "body": "b", "anchor": {"start": "!", "end": "!"}}),
        )
        .await;
    assert_eq!(refused.status, StatusCode::BAD_REQUEST);

    th.teardown().await;
}

/// A board's card template takes no inline thread (it would note mentions for a card
/// nobody reads): its threads answer as a block that is not there.
#[tokio::test]
async fn a_card_template_takes_no_inline_thread() {
    let th = Setup::local_mode().start().await.init_basic().await;
    let board = th
        .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Private)
        .await;
    let mut template = Block {
        id: new_id(),
        container_id: board.id.clone(),
        block_type: BlockType::Card,
        title: "Template".to_owned(),
        ..Block::default()
    };
    template.mark_template();
    let cards = crate::blocks::insert(&th.client, &board.id, &[template]).await;
    let base = format!("{TEST_WS}/blocks/{}/inline-threads", cards[0].id);

    let started = th
        .client
        .post(&base, &json!({"anchorQuote": "q", "body": "@alice look"}))
        .await;
    assert_eq!(started.status, StatusCode::NOT_FOUND);
    assert_eq!(th.client.get(&base).await.status, StatusCode::NOT_FOUND);

    th.teardown().await;
}
