//! The comments on a page of a wiki: what each role of the wiki does to them, as to a
//! card's comments; that a comment is reached through its own page only; what a request
//! of one is held to; who is told of one; and that they go with their page.

use serde_json::{Value, json};

use crate::board_broadcasts::WorkspaceSocket;
use crate::common::{Client, ROOT_WS, Setup, TEST_WORKSPACE_ID, TEST_WS, TestServer, UNKNOWN_ID};
use crate::steps::Steps;
use crate::wiki_isolation::{put_on, wiki_of};

/// A text of a comment: one paragraph, as `{says …}` is in a step.
fn text(said: &str) -> Value {
    json!({"type": "doc", "content": [{"type": "paragraph", "content": [
        {"type": "text", "text": said}
    ]}]})
}

/// Where the comments of the page are.
fn comments_of(at: &str, wiki: &str, page: &str) -> String {
    format!("{at}/wikis/{wiki}/pages/{page}/comments")
}

/// A server with a wiki of the first user that is open or private, and a page of it:
/// the steps, in which they are `{wiki}` and `{page}` and the comments of the page are
/// at `{comments}`, then the wiki and the page.
async fn started(visibility: &str) -> (TestServer, Steps, String, String) {
    let th = Setup::native().start().await.init_basic().await;
    let (wiki, page) = wiki_of(&th.client, visibility).await;
    let mut steps = Steps::of(&th);
    steps.name("wiki", &wiki);
    steps.name("page", &page);
    steps.name("comments", comments_of(TEST_WS, &wiki, &page));
    (th, steps, wiki, page)
}

/// Writes a comment on the page as `client`: its block.
async fn written(client: &Client, wiki: &str, page: &str, said: &str) -> Value {
    let comment = json!({"body": text(said)});
    let comments = comments_of(TEST_WS, wiki, page);
    let made = client.post(&comments, &comment).await;
    made.check_created();
    made.value()
}

fn id(value: &Value) -> String {
    value["id"].as_str().expect("an id").to_owned()
}

/// Names a comment in the steps, and as `{read}` when it was last written.
fn name_comment(steps: &mut Steps, name: &str, comment: &Value) {
    steps.name(name, id(comment));
    steps.name("read", comment["updatedAt"].to_string());
}

/// A comment that is nowhere, as [`on_theirs`] takes one.
fn nothing() -> Value {
    json!({"id": UNKNOWN_ID, "updatedAt": 1})
}

/// What the operations of comments answer about the comment `theirs` of somebody else,
/// in this order: the list, a new comment, the versions of theirs, a change of theirs,
/// the deletion of theirs.
type OnTheirs = [u16; 5];

async fn on_theirs(client: &Client, at: &str, wiki: &str, page: &str, theirs: &Value) -> OnTheirs {
    let comments = comments_of(at, wiki, page);
    let comment = format!("{comments}/{}", id(theirs));
    let change = json!({"body": text("changed"), "readAt": theirs["updatedAt"]});
    [
        client.get(&comments).await,
        client.post(&comments, &json!({"body": text("mine")})).await,
        client.get(&format!("{comment}/versions")).await,
        client.patch(&comment, &change).await,
        client.delete(&comment).await,
    ]
    .map(|response| response.status.as_u16())
}

/// What the operations of comments answer about a comment of `client`'s own, in this
/// order: a change, the versions, the deletion; and whether the versions had the text
/// it was written with.
async fn on_their_own(client: &Client, wiki: &str, page: &str) -> ([u16; 3], bool) {
    let mine = written(client, wiki, page, "first").await;
    let comment = format!("{}/{}", comments_of(TEST_WS, wiki, page), id(&mine));
    let change = json!({"body": text("second"), "readAt": mine["updatedAt"]});
    let changed = client.patch(&comment, &change).await;
    if changed.status.is_success() {
        let edited = changed.value()["editedAt"].as_i64().unwrap_or(0);
        assert!(edited > 0, "{}", changed.text());
    }
    let versions = client.get(&format!("{comment}/versions")).await;
    let kept_first = versions.status.is_success() && versions.value()[0]["body"] == text("first");
    let deleted = client.delete(&comment).await;
    let statuses = [changed, versions, deleted].map(|response| response.status.as_u16());
    (statuses, kept_first)
}

/// A viewer reads the comments, a commenter writes their own and changes and deletes
/// them, an editor no more than that, and the comment of somebody else is the wiki's
/// admins' alone to change or delete: as the comments of a card are.
#[tokio::test]
async fn each_role_of_the_wiki_does_to_the_comments_of_a_page_what_it_does_to_a_cards() {
    let (th, mut steps, wiki, page) = started("private").await;
    let member = th.client2.me().await.id;
    let theirs = written(&th.client, &wiki, &page, "the admin's").await;
    // Changed once, so that its versions are there to read.
    name_comment(&mut steps, "theirs", &theirs);
    let changed = r#"PATCH {comments}/{theirs} {"body": {says again}, "readAt": {read}} => 200"#;
    let theirs = steps.run(changed).await.value();

    for (role, expected) in [
        ("viewer", [200, 403, 200, 403, 403]),
        ("commenter", [200, 201, 200, 403, 403]),
        ("editor", [200, 201, 200, 403, 403]),
    ] {
        put_on(&th.client, &wiki, &member, role).await;
        let answered = on_theirs(&th.client2, TEST_WS, &wiki, &page, &theirs).await;
        assert_eq!(answered, expected, "{role}");
        if role != "viewer" {
            let own = on_their_own(&th.client2, &wiki, &page).await;
            assert_eq!(own, ([200, 200, 204], true), "{role}");
        }
    }
    // The comment of somebody else, by the admin: changed and deleted.
    let mine = written(&th.client2, &wiki, &page, "the member's").await;
    let listed = steps.ask("GET {comments}").await.value();
    let listed: Vec<String> = listed.as_array().expect("a list").iter().map(id).collect();
    assert!(listed.ends_with(&[id(&mine)]), "oldest first: {listed:?}");
    name_comment(&mut steps, "mine", &mine);
    let asked = r#"
PATCH {comments}/{mine} {"body": {says moderated}, "readAt": {read}} => 200
DELETE {comments}/{mine} => 204"#;
    steps.run(asked).await;
    th.teardown().await;
}

/// Who is not on the wiki, and who names it under another workspace, is answered as for
/// a wiki that is nowhere.
#[tokio::test]
async fn who_may_not_read_the_wiki_is_answered_of_its_comments_as_of_none() {
    let (th, _, wiki, page) = started("private").await;
    let theirs = written(&th.client, &wiki, &page, "hidden").await;
    let none = on_theirs(&th.client2, TEST_WS, UNKNOWN_ID, UNKNOWN_ID, &nothing()).await;
    assert_eq!(none, [404; 5]);
    for (client, at) in [(&th.client2, TEST_WS), (&th.client, ROOT_WS)] {
        let answered = on_theirs(client, at, &wiki, &page, &theirs).await;
        assert_eq!(answered, none, "{at}");
        let of_wiki = client.get(&comments_of(at, &wiki, &page)).await;
        let of_none = client.get(&comments_of(at, UNKNOWN_ID, &page)).await;
        assert_eq!(of_wiki.problem(), of_none.problem(), "{at}");
    }
    th.teardown().await;
}

/// Who works in the workspace and did not join an open wiki reads its comments and
/// what they said before, as its viewers do, and writes none: not even, once they
/// left it, a change, deletion or restoring of a comment they wrote while they were in.
#[tokio::test]
async fn an_open_wiki_not_joined_has_its_comments_read_as_a_viewer_does() {
    let (th, mut steps, open, page) = started("open").await;
    let theirs = written(&th.client, &open, &page, "open").await;
    let answered = on_theirs(&th.client2, TEST_WS, &open, &page, &theirs).await;
    assert_eq!(answered, [200, 403, 200, 403, 403]);
    steps.name("theirs", id(&theirs));
    let asked = r#"
# What who did not join the open wiki reads.
member: GET {comments} => 200 | /*/id is ["{theirs}"]
member: POST {ws}/containers/{wiki}/join {} => 200
member: POST {comments} {"body": {says kept}} => 201 | kept=/id | read=/updatedAt
member: POST {comments} {"body": {says gone}} => 201 | gone=/id
member: DELETE {comments}/{gone} => 204
member: POST {ws}/containers/{wiki}/leave {} => 204
# Their own, once they left.
member: PATCH {comments}/{kept} {"body": {says changed}, "readAt": {read}} => 403
member: DELETE {comments}/{kept} => 403
member: POST {comments}/{gone}/restore {} => 403"#;
    steps.run(asked).await;
    th.teardown().await;
}

/// A comment is reached through the page it is on: not through another page of its
/// wiki, a page of another wiki, nor as a page below the page; and a card's comment is
/// no page's.
#[tokio::test]
async fn a_comment_is_reached_through_its_own_page_only() {
    let (th, mut steps, wiki, page) = started("private").await;
    let client = &th.client;
    let (other_wiki, other_page) = wiki_of(client, "private").await;
    steps.name("other", &other_page);
    let asked = r#"
POST {ws}/wikis/{wiki}/pages {"title": "sibling"} => 201 | sibling=/id
POST {ws}/wikis/{wiki}/pages {"title": "below", "parentId": "{page}"} => 201 | child=/id
POST {comments} {"body": {says here}} => 201 | comment=/ | here=/id
POST {ws}/boards {"visibility": "private"} => 201 | board=/id
POST {ws}/boards/{board}/cards {"title": "a card"} => 201 | card=/id
POST {ws}/boards/{board}/cards/{card}/comments {"body": {says on a card}} => 201"#;
    let on_card = steps.run(asked).await.value();
    let comment = steps.json("{comment}");
    let child = json!({"id": steps.named("child"), "updatedAt": 1});
    let sibling = steps.named("sibling").to_owned();

    let none = on_theirs(client, TEST_WS, &wiki, &page, &nothing()).await;
    assert_eq!(none, [200, 201, 404, 404, 404]);
    for (wiki, page, comment, what) in [
        (&wiki, &sibling, &comment, "on another page"),
        (&other_wiki, &other_page, &comment, "under another wiki"),
        (&wiki, &page, &child, "a page below"),
        (&wiki, &page, &on_card, "a card's"),
    ] {
        let answered = on_theirs(client, TEST_WS, wiki, page, comment).await;
        assert_eq!(answered, none, "{what}");
    }
    steps.name("below", steps.filled("{ws}/boards/{board}/cards/{card}"));
    let asked = r#"
# Nor is the page of another wiki one to comment on, nor a card a page.
POST {ws}/wikis/{wiki}/pages/{other}/comments {"body": {says stray}} => 404
POST {ws}/wikis/{board}/pages/{card}/comments {"body": {says stray}} => 404
# Nor is a page's comment one of a card's, under a card the user has.
PATCH {below}/comments/{here} {"body": {says x}, "readAt": 1} => 404
DELETE {below}/comments/{here} => 404
GET {below}/comments/{here}/versions => 404
POST {below}/comments/{here}/restore {} => 404
DELETE {below}/attachments/{here} => 404
POST {below}/attachments/{here}/restore {} => 404
# The comment is still there, as it was.
GET {comments} => 200 | /0/body is {says here}"#;
    steps.run(asked).await;
    th.teardown().await;
}

/// A comment has a text, is changed over what was read of it, and is a comment and no
/// more: the request names nothing else of it.
#[tokio::test]
async fn a_comment_is_a_text_written_over_what_was_read() {
    let (th, mut steps, ..) = started("private").await;
    let asked = r#"
POST {comments} {} => 400 | at /body
POST {comments} {"body": null} => 400 | at /body
POST {comments} {"body": {"type": "doc", "content": []}} => 400 | at /body
# Unknown fields in the request body are rejected by field name.
POST {comments} {"body": {says x}, "parentId": "{unknown}"} => 400 | lacks errors
POST {comments} {"body": {says x}, "type": "card"} => 400 | lacks errors
POST {comments} {"body": {says first}} => 201 | comment=/id | read=/updatedAt"#;
    let comment = steps.run(asked).await.value();
    let stale = comment["updatedAt"].as_i64().expect("a time") - 1;
    steps.name("stale", stale.to_string());
    let asked = r#"
PATCH {comments}/{comment} {"body": {says late}, "readAt": {stale}} => 409
PATCH {comments}/{comment} {"body": {says x}} => 400 | at /readAt
PATCH {comments}/{comment} {"body": null, "readAt": {read}} => 400 | at /body
PATCH {comments}/{comment} {"body": {says x}, "readAt": {read}, "parentId": "{page}"} => 400
    | lacks errors
GET {comments} => 200 | /0/body is {says first} | /0 lacks editedAt
# The tree has the page alone.
GET {ws}/wikis/{wiki}/pages => 200 | len 1"#;
    steps.run(asked).await;
    th.teardown().await;
}

/// The members of the wiki are told of a comment written on a page, as of a card's.
#[tokio::test]
async fn the_members_of_the_wiki_are_told_of_a_comment() {
    let (th, _, wiki, page) = started("private").await;
    let member = th.client2.me().await.id;
    put_on(&th.client, &wiki, &member, "viewer").await;
    let mut listener =
        WorkspaceSocket::subscribe(&th, &th.client2, TEST_WORKSPACE_ID, &member).await;
    let comment = written(&th.client, &wiki, &page, "told").await;
    let of_comment = |told: &Value| told["block"]["id"] == comment["id"];
    let mut heard = Vec::new();
    for _ in 0..20 {
        heard.extend(listener.drain().await);
        if heard.iter().any(of_comment) {
            break;
        }
    }
    let told = heard.iter().find(|told| of_comment(told));
    let told = told.unwrap_or_else(|| panic!("told of the comment: {heard:?}"));
    assert_eq!(told["type"], "blockChanged");
    let block = &told["block"];
    let of = (&block["type"], &block["parentId"], &block["containerId"]);
    assert_eq!(of, (&json!("comment"), &json!(page), &json!(wiki)));
    th.teardown().await;
}

/// The comments of a page in the trash are not there, with the page; and one deleted
/// on its own keeps what it said before for the wiki's members.
#[tokio::test]
async fn the_comments_of_a_page_in_the_trash_are_not_there() {
    let (th, mut steps, wiki, page) = started("private").await;
    let asked = r#"
POST {comments} {"body": {says first}} => 201 | comment=/id | read=/updatedAt | first=/
PATCH {comments}/{comment} {"body": {says second}, "readAt": {read}} => 200
POST {comments} {"body": {says gone}} => 201 | gone=/id
DELETE {comments}/{gone} => 204
GET {comments}/{gone}/versions => 200
GET {comments} => 200 | len 1
DELETE {ws}/wikis/{wiki}/pages/{page} => 204"#;
    steps.run(asked).await;
    let comment = steps.json("{first}");
    let none = on_theirs(&th.client, TEST_WS, &wiki, UNKNOWN_ID, &nothing()).await;
    assert_eq!(none, [404; 5]);
    let answered = on_theirs(&th.client, TEST_WS, &wiki, &page, &comment).await;
    assert_eq!(answered, none);
    steps.run("GET {comments}/{gone}/versions => 404").await;
    // The comment went with the page.
    let deleted = th.app.deleted_block(&id(&comment)).await;
    let deleted = deleted.expect("the trash");
    assert!(deleted.is_some(), "the comment is in the trash");
    th.teardown().await;
}

/// A comment deleted on its own comes back onto its page as a card's does: its author
/// brings back what they deleted, the wiki's admins anyone's, and nobody brings back on
/// their own what somebody else deleted. One that went with its page comes back with
/// it and not alone, and none while the page is in the trash.
#[tokio::test]
async fn a_comment_deleted_on_its_own_comes_back_onto_its_page() {
    let (th, mut steps, wiki, _) = started("private").await;
    let member = th.client2.me().await.id;
    put_on(&th.client, &wiki, &member, "commenter").await;
    let asked = r#"
# Their own, deleted and brought back by them.
member: POST {comments} {"body": {says mine}} => 201 | own=/id
member: DELETE {comments}/{own} => 204
member: POST {comments}/{own}/restore {} => 200 | /body is {says mine}
member: GET {comments} => 200 | len 1
# Twice is not there any more to bring back.
member: POST {comments}/{own}/restore {} => 404
# Theirs, deleted by the admin: the admin's to bring back, not the author's.
DELETE {comments}/{own} => 204
member: POST {comments}/{own}/restore {} => 403 | with somebody else deleted
# The admin's, deleted by the admin: not the commenter's.
POST {comments} {"body": {says the admin's}} => 201 | admins=/id
DELETE {comments}/{admins} => 204
member: POST {comments}/{admins}/restore {} => 403
POST {comments}/{own}/restore {} => 200
# Under another page of the same wiki, as no comment, and as nothing at all: not
# there, to the letter.
POST {ws}/wikis/{wiki}/pages {"title": "sibling"} => 201 | sibling=/id
POST {comments}/{unknown}/restore {} => 404"#;
    let none = steps.run(asked).await;
    for named in [
        "{ws}/wikis/{wiki}/pages/{sibling}/comments/{admins}/restore",
        "{comments}/{page}/restore",
    ] {
        let answer = steps.ask(&format!("POST {named} {{}}")).await;
        assert_eq!(answer.problem(), none.problem(), "{named}");
    }
    // An editor, no admin, does not bring back somebody else's.
    put_on(&th.client, &wiki, &member, "editor").await;
    let refused = "member: POST {comments}/{admins}/restore {} => 403";
    steps.run(refused).await;
    // A viewer brings nothing back, refused before anything is looked for.
    put_on(&th.client, &wiki, &member, "viewer").await;
    let refused = "member: POST {comments}/{unknown}/restore {} => 403";
    steps.run(refused).await;

    th.teardown().await;
}

/// A comment that went to the trash with its page comes back with the page, and not on
/// its own.
#[tokio::test]
async fn a_comment_gone_with_its_page_comes_back_with_the_page() {
    let (th, mut steps, ..) = started("private").await;
    let asked = r#"
POST {comments} {"body": {says deleted on its own}} => 201 | own=/id
DELETE {comments}/{own} => 204
POST {comments} {"body": {says with the page}} => 201 | with=/id
DELETE {ws}/wikis/{wiki}/pages/{page} => 204
# While the page is in the trash, nothing of it comes back.
POST {comments}/{own}/restore {} => 404
POST {ws}/wikis/{wiki}/pages/{page}/restore {} => 200
POST {comments}/{with}/restore {} => 404
GET {comments} => 200"#;
    let listed = steps.run(asked).await.value();
    let listed: Vec<String> = listed.as_array().expect("a list").iter().map(id).collect();
    let (with_page, own) = (
        steps.named("with").to_owned(),
        steps.named("own").to_owned(),
    );
    assert!(
        listed.contains(&with_page),
        "back with its page: {listed:?}"
    );
    // The one deleted on its own before stays in the trash, and comes back on its own.
    assert!(!listed.contains(&own), "{listed:?}");
    steps.run("POST {comments}/{own}/restore {} => 200").await;
    th.teardown().await;
}

/// A page's comment that names a card is the page's naming of it: the page is among
/// what names the card, for the wiki's readers.
#[tokio::test]
async fn a_comment_that_names_a_card_is_its_pages_naming_of_it() {
    let (th, mut steps, ..) = started("private").await;
    let asked = r#"
POST {ws}/boards {"visibility": "private"} => 201 | board=/id
POST {ws}/boards/{board}/cards {"title": "named"} => 201 | card=/id
POST {comments} {"body": {"type": "doc", "content": [{"type": "paragraph", "content": [
    {"type": "reference", "attrs": {"id": "{card}"}}]}]}} => 201"#;
    steps.run(asked).await;
    let naming = steps.ask("GET {ws}/references/to/{card}").await.text();
    assert!(naming.contains(steps.named("page")), "{naming}");
    th.teardown().await;
}
