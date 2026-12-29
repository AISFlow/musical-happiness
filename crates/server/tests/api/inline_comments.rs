//! API integration tests for anchored inline text-range comment threads:
//! CRUD on Wiki pages & Board cards, comment-only permissions without edit rights,
//! author-only edit vs admin delete, resolve/reopen roles, `@mention` notification
//! delivery, visibility parity, and strict Diary isolation.

use fvoci_model::inline_comment::{InlineCommentMessage, InlineCommentStatus, InlineCommentThread};
use fvoci_model::{
    Block, BlockType, Container, ContainerVisibility, Notification, NotificationKind, OrgKind,
    UserWorkspace, new_id,
};
use reqwest::StatusCode;
use serde::de::DeserializeOwned;
use serde_json::json;

use crate::common::{Client, Setup, TEST_WORKSPACE_ID, TEST_WS};
use crate::steps::Steps;

/// Makes a wiki of the first user, `{wiki}`, and a page of it, `{page}`, whose threads
/// are at `{threads}`.
async fn page_of(steps: &mut Steps, visibility: &str) {
    steps.name("visibility", visibility);
    let wiki = r#"POST {ws}/wikis {"title": "Review Wiki", "visibility": "{visibility}"} => 201
    | wiki=/id"#;
    steps.run(wiki).await.json::<Container>();
    let page = r#"POST {ws}/wikis/{wiki}/pages {"title": "RFC Doc"} => 201 | page=/id"#;
    steps.run(page).await.json::<fvoci_model::Page>();
    steps.name("threads", steps.filled("{ws}/blocks/{page}/inline-threads"));
}

/// Gives the user of `client` the role in the wiki, as the first user does: they ask
/// the steps under `who`, and are `{user}` in them.
async fn joins(steps: &mut Steps, who: &str, client: &Client, role: &str) {
    steps.person(who, client);
    steps.name("user", client.me().await.id);
    steps.name("role", role);
    let added =
        r#"POST {ws}/containers/{wiki}/members {"userId": "{user}", "role": "{role}"} => 200"#;
    steps.run(added).await;
}

/// What the last of the steps is answered with.
async fn answered<T: DeserializeOwned>(steps: &mut Steps, asked: &str) -> T {
    steps.run(asked).await.json()
}

/// Starts a thread on the page as `who`, with what it quotes and says: `{name}` is the
/// thread in the steps, and `{name-message}` its first message.
async fn thread(steps: &mut Steps, who: &str, name: &str, [quote, body]: [&str; 2]) {
    let started = json!({"anchorQuote": quote, "body": body});
    let (asker, threads) = (steps.client(who), steps.named("threads"));
    let made = asker.post(threads, &started).await;
    let thread: InlineCommentThread = made.created_json();
    steps.name(name, &thread.id);
    steps.name(&format!("{name}-message"), &thread.messages[0].id);
}

/// A card of the title on the board, as it is before it is stored.
fn card_block(board_id: &str, title: &str) -> Block {
    Block {
        id: new_id(),
        container_id: board_id.to_owned(),
        block_type: BlockType::Card,
        title: title.to_owned(),
        ..Block::default()
    }
}

#[tokio::test]
async fn inline_comments_lifecycle_on_wiki_and_board_card() {
    let th = Setup::local_mode().start().await.init_basic().await;
    let mut steps = Steps::of(&th);
    page_of(&mut steps, "open").await;

    let created = r#"POST {threads}
    {"anchorQuote": "important sentence", "body": "Please clarify this assumption"}
    => 201 | thread=/id"#;
    let created: InlineCommentThread = answered(&mut steps, created).await;
    assert_eq!(created.anchor_quote, "important sentence");
    assert_eq!(created.status, InlineCommentStatus::Open);
    assert_eq!(created.messages.len(), 1);

    let reply = r#"POST {threads}/{thread}/messages {"body": "Added benchmark link"} => 201
    | reply=/id"#;
    answered::<InlineCommentMessage>(&mut steps, reply).await;
    let edited = r#"PATCH {threads}/{thread}/messages/{reply}
    {"body": "Added PG18 benchmark link"} => 200"#;
    let edited: InlineCommentMessage = answered(&mut steps, edited).await;
    assert_eq!(edited.body, "Added PG18 benchmark link");
    assert!(edited.edited_at.is_some());

    let resolved = "POST {threads}/{thread}/resolve {} => 200";
    let resolved: InlineCommentThread = answered(&mut steps, resolved).await;
    assert_eq!(resolved.status, InlineCommentStatus::Resolved);
    assert!(resolved.resolved_at.is_some());

    let open_list = "GET {threads}?status=open => 200";
    let open_list: Vec<InlineCommentThread> = answered(&mut steps, open_list).await;
    assert_eq!(open_list, Vec::new());
    let resolved_list = "GET {threads}?status=resolved => 200";
    let resolved_list: Vec<InlineCommentThread> = answered(&mut steps, resolved_list).await;
    assert_eq!(resolved_list.len(), 1);
    assert_eq!(resolved_list[0].messages.len(), 2);
    steps.run("GET {threads}?status=bogus => 400").await;

    let reopened = "POST {threads}/{thread}/reopen {} => 200";
    let reopened: InlineCommentThread = answered(&mut steps, reopened).await;
    assert_eq!(reopened.status, InlineCommentStatus::Open);
    assert_eq!(reopened.resolved_at, None);

    // Also works on a Board card body.
    let private = ContainerVisibility::Private;
    let board = th.create_board(TEST_WORKSPACE_ID, private).await;
    let card = card_block(&board.id, "Review Card");
    let cards = crate::blocks::insert(&th.client, &board.id, &[card]).await;
    steps.name("card", &cards[0].id);
    let card_thread = r#"POST {ws}/blocks/{card}/inline-threads
    {"anchorQuote": "card prose", "body": "Inline card note"} => 201"#;
    let card_thread: InlineCommentThread = answered(&mut steps, card_thread).await;
    assert_eq!(card_thread.block_id, cards[0].id);

    th.teardown().await;
}

#[tokio::test]
async fn inline_comments_comment_only_and_viewer_rules() {
    let th = Setup::local_mode().start().await.init_basic().await;
    let mut steps = Steps::of(&th);
    let viewer = th.add_user("inline-viewer").await;
    page_of(&mut steps, "private").await;
    joins(&mut steps, "member", &th.client2, "commenter").await;
    joins(&mut steps, "viewer", &viewer, "viewer").await;

    let asked = r#"
# Viewer can read, cannot create.
viewer: GET {threads} => 200
viewer: POST {threads} {"anchorQuote": "x", "body": "nope"} => 403
# Commenter CANNOT edit the page itself, yet CAN create inline threads!
member: PATCH {ws}/wikis/{wiki}/pages/{page} {"title": "hijack"} => 403"#;
    steps.run(asked).await;
    let said = ["comment-only clause", "Commenter feedback"];
    thread(&mut steps, "member", "own", said).await;

    let asked = r#"
# Commenter can edit & resolve/reopen their own thread.
member: PATCH {threads}/{own}/messages/{own-message} {"body": "Edited commenter feedback"} => 200
member: POST {threads}/{own}/resolve {} => 200
member: POST {threads}/{own}/reopen {} => 200"#;
    steps.run(asked).await;

    // Admin creates a thread: commenter cannot resolve/edit/delete admin's thread.
    thread(&mut steps, "", "admin", ["admin line", "Admin note"]).await;
    let asked = r#"
member: POST {threads}/{admin}/resolve {} => 403
member: PATCH {threads}/{admin}/messages/{admin-message} {"body": "tamper"} => 403
member: DELETE {threads}/{admin}/messages/{admin-message} => 403"#;
    steps.run(asked).await;

    th.teardown().await;
}

#[tokio::test]
async fn inline_comments_editor_and_admin_moderation_rules() {
    let th = Setup::local_mode().start().await.init_basic().await;
    let mut steps = Steps::of(&th);
    let admin = th.client.me().await;
    let commenter = th.client2.me().await;
    let editor = th.add_user("inline-editor").await;
    page_of(&mut steps, "private").await;
    joins(&mut steps, "member", &th.client2, "commenter").await;
    joins(&mut steps, "editor", &editor, "editor").await;
    thread(&mut steps, "member", "own", ["clause", "Commenter note"]).await;
    thread(&mut steps, "", "admin", ["admin line", "Admin note"]).await;
    assert_ne!(admin.id, commenter.id);

    let asked = r#"
# Editor CAN resolve/reopen admin's thread, but CANNOT edit or delete admin's message.
editor: POST {threads}/{admin}/resolve {} => 200
editor: DELETE {threads}/{admin}/messages/{admin-message} => 403
# Admin CANNOT edit commenter's message (author-only), CAN delete commenter's message!
PATCH {threads}/{own}/messages/{own-message} {"body": "admin overwrite"} => 403
DELETE {threads}/{own}/messages/{own-message} => 204
GET {threads} => 200"#;
    let remaining: Vec<InlineCommentThread> = answered(&mut steps, asked).await;
    // Deleting the last message removed the empty thread.
    assert_eq!(remaining.len(), 1, "the empty thread went");

    th.teardown().await;
}

#[tokio::test]
async fn inline_comments_mentions_and_diary_isolation_and_visibility_parity() {
    let th = Setup::local_mode().start().await.init_basic().await;
    let mut steps = Steps::of(&th);
    let peer = th.client2.me().await;
    let outsider = th.add_user("inline-outsider").await;
    page_of(&mut steps, "private").await;
    joins(&mut steps, "member", &th.client2, "viewer").await;
    steps.person("outsider", &outsider);
    steps.name("none", new_id());

    // Outsider cannot tell a private page from a missing or malformed block ID.
    let asked = "
outsider: GET {threads} => 404
outsider: GET {ws}/blocks/{none}/inline-threads => 404
outsider: GET {ws}/blocks/not-a-uuid/inline-threads => 404";
    steps.run(asked).await;

    // Mentioning @peer delivers a Mention notification after tend; outsider gets none.
    steps.name("mention", format!("Please check @{}", peer.username));
    steps.name("outsider id", outsider.me().await.id);
    let mentioned = r#"POST {threads} {"anchorQuote": "review me", "body": "{mention}",
    "mentions": ["{outsider id}"]} => 201"#;
    steps.run(mentioned).await;
    fvoci_server::app::tend_notifications(&th.app).await;

    let peer_notifs = "member: GET /notifications => 200";
    let peer_notifs: Vec<Notification> = answered(&mut steps, peer_notifs).await;
    let mention = |n: &Notification| {
        let subject = n.subject.as_ref();
        subject.is_some_and(|s| s.kind == NotificationKind::Mention)
    };
    let notified = peer_notifs.iter().any(mention);
    // The mentioned reader received a notification.
    assert!(notified, "the reader is notified: {peer_notifs:?}");
    let outsider_notifs = "outsider: GET /notifications => 200";
    let outsider_notifs: Vec<Notification> = answered(&mut steps, outsider_notifs).await;
    // An outsider who cannot read the page must never receive a notification.
    assert_eq!(outsider_notifs, Vec::new(), "none for the outsider");

    // Diary isolation: inline comment routes refuse diary entries with 404 & emit 0 notifications.
    let workspaces: Vec<UserWorkspace> = th.client.get("/users/me/workspaces").await.ok_json();
    let own_ws = workspaces.iter().find(|ws| ws.kind == OrgKind::Personal);
    let own_ws = own_ws.expect("personal workspace");
    steps.name("own", format!("/w/{}", own_ws.id));
    let diary = r#"POST {own}/diaries {"title": "Secret Journal"} => 201 | diary=/id"#;
    answered::<Container>(&mut steps, diary).await;
    let entry = r#"POST {own}/diaries/{diary}/entries {"date": "2026-12-09"} => 201 | entry=/id"#;
    answered::<fvoci_model::DiaryEntry>(&mut steps, entry).await;
    steps.name("secret", format!("@{}", peer.username));
    let asked = r#"
GET {own}/blocks/{entry}/inline-threads => 404
POST {own}/blocks/{entry}/inline-threads {"anchorQuote": "secret", "body": "{secret}"} => 404"#;
    steps.run(asked).await;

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
    let mut steps = Steps::of(&th);
    page_of(&mut steps, "private").await;
    joins(&mut steps, "member", &th.client2, "viewer").await;
    let reader = steps.named("user").to_owned();
    let mut socket = crate::websocket::Socket::connect_as(&th.client2).await;
    crate::websocket::subscribe_to_workspace(&th, &mut socket, TEST_WORKSPACE_ID, &reader).await;
    let changed = json!({
        "type": "inlineThreadsChanged",
        "workspaceId": TEST_WORKSPACE_ID,
        "containerId": steps.named("wiki"),
        "blockId": steps.named("page"),
    });

    thread(&mut steps, "", "thread", ["q", "a note"]).await;
    assert_eq!(told(&mut socket, "inlineThreadsChanged").await, changed);
    let reply = r#"POST {threads}/{thread}/messages {"body": "a reply"} => 201"#;
    steps.run(reply).await;
    assert_eq!(told(&mut socket, "inlineThreadsChanged").await, changed);
    steps.run("POST {threads}/{thread}/resolve {} => 200").await;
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
    let asker = fvoci_server::app::Asker::with_password(&user);
    let entered = th.app.enter_workspace_as(asker, TEST_WORKSPACE_ID).await;
    let entered = entered.expect("the membership is read");
    let app = entered.expect("a member").app;
    let opened = th.app.collab().open(&app, &t.card_id).await;
    let state = opened.expect("open").state;

    let base = format!("{TEST_WS}/blocks/{}/inline-threads", t.card_id);
    let started = json!({"anchorQuote": "rollout safety", "body": "Who checks it?",
        "anchor": held_in(&state, 8, 22)});
    let thread = th.client2.post(&base, &started).await;
    let thread: InlineCommentThread = thread.created_json();
    assert_eq!(thread.anchored, Some(true));
    reader.settle().await;
    let marked = json!({"type": "paragraph", "content": [
        {"type": "text", "text": "Confirm "},
        {"type": "text", "text": "rollout safety",
            "marks": [{"type": "inlineComment", "attrs": {"threadId": thread.id}}]},
    ]});
    assert_eq!(reader.body().expect("a body")["content"], json!([marked]));

    // Text that is no longer the quote is not marked; the thread is kept all the same.
    let started = json!({"anchorQuote": "rollback plan", "body": "Missing?",
        "anchor": held_in(&state, 0, 7)});
    let other = th.client2.post(&base, &started).await;
    let other: InlineCommentThread = other.created_json();
    assert_eq!(other.anchored, Some(false));
    let held = json!({"start": "!", "end": "!"});
    let started = json!({"anchorQuote": "q", "body": "b", "anchor": held});
    let refused = th.client2.post(&base, &started).await;
    assert_eq!(refused.status, StatusCode::BAD_REQUEST);

    th.teardown().await;
}

/// A board's card template takes no inline thread (it would note mentions for a card
/// nobody reads): its threads answer as a block that is not there.
#[tokio::test]
async fn a_card_template_takes_no_inline_thread() {
    let th = Setup::local_mode().start().await.init_basic().await;
    let private = ContainerVisibility::Private;
    let board = th.create_board(TEST_WORKSPACE_ID, private).await;
    let mut template = card_block(&board.id, "Template");
    template.mark_template();
    let cards = crate::blocks::insert(&th.client, &board.id, &[template]).await;
    let mut steps = Steps::of(&th);
    steps.name("card", &cards[0].id);
    let asked = r#"
POST {ws}/blocks/{card}/inline-threads {"anchorQuote": "q", "body": "@alice look"} => 404
GET {ws}/blocks/{card}/inline-threads => 404"#;
    steps.run(asked).await;

    th.teardown().await;
}
