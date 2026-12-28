//! The bodies of cards: one document per card, written and read through the card
//! routes, checked before it is stored, and guarded against overwriting a change the
//! writer has not seen.

use fvoci_model::BLOCK_TITLE_MAX_CHARS;
use serde_json::{Value, json};

use crate::body_versions::versions;
use crate::common::{ApiResponse, Setup, TestServer};
use crate::diaries::text_of;
use crate::files::{upload, uploaded_id};
use crate::steps::Steps;

/// A document with a paragraph and a task list of two items, one checked.
const DOCUMENT: &str = r#"{"type": "doc", "content": [
  {"type": "paragraph", "content": [{"type": "text", "text": "Plan"}]}, {"type": "taskList", "content": [
  {"type": "taskItem", "attrs": {"checked": true},
   "content": [{"type": "paragraph", "content": [{"type": "text", "text": "one"}]}]},
  {"type": "taskItem", "attrs": {"checked": false},
   "content": [{"type": "paragraph", "content": [{"type": "text", "text": "two"}]}]}]}]}"#;

/// A server and steps on it: `b` and `other` are private boards of the first user, whose
/// identifier is `me`, `cards` is the path of the cards of `b`, and `document` is
/// [`DOCUMENT`].
async fn with_boards() -> (TestServer, Steps) {
    let ts = Setup::native().start().await.init_basic().await;
    let mut steps = Steps::of(&ts);
    steps.name("me", ts.client.me().await.id);
    steps.identify("member").await;
    let document: Value = serde_json::from_str(DOCUMENT).expect("JSON");
    steps.name("document", document.to_string());
    let asked = r#"
POST {ws}/boards {"visibility": "private"} => 201 | b=/id
POST {ws}/boards {"visibility": "private"} => 201 | other=/id"#;
    steps.run(asked).await;
    steps.name("cards", steps.filled("{ws}/boards/{b}/cards"));
    (ts, steps)
}

/// Uploads a file to the board of that name, and names it `file`; and as `{in-…}` the
/// document with a node of `kind` (an image, a file block) naming it.
async fn a_file(ts: &TestServer, steps: &mut Steps, board: &str, file: &str, kind: &str) {
    let board = steps.named(board);
    let uploaded = uploaded_id(&upload(&ts.client, board, "picture.png", b"png").await);
    naming(steps, file, kind, uploaded);
}

fn naming(steps: &mut Steps, file: &str, kind: &str, id: String) {
    let document = json!({"type": "doc", "content": [
        {"type": "paragraph", "content": [{"type": "text", "text": "Picture"}]},
        {"type": kind, "attrs": {"fileId": id}},
    ]});
    steps.name(&format!("in-{file}"), document.to_string());
    steps.name(file, id);
}

/// A card made with a body is read back with it; the list of cards says that it has
/// one and counts its tasks, without the body.
#[tokio::test]
async fn a_card_is_made_with_its_body_and_listed_without_it() {
    let (ts, mut steps) = with_boards().await;
    // An empty document is no body.
    let asked = r#"
POST {cards} {"title": "With a body", "body": {document}} => 201 | c=/id | made=/
  | has {"body": {document}, "hasBody": true, "tasksTotal": 2, "tasksDone": 1}
GET {ws}/cards/{c} => 200 | is {made}
POST {cards} {"title": "Empty", "body": {"type": "doc", "content": [{"type": "paragraph"}]}} => 201
  | /body is null | /hasBody is false
GET {cards} => 200 | len 2 | some {"id": "{c}", "body": null, "hasBody": true, "tasksTotal": 2, "tasksDone": 1}"#;
    steps.run(asked).await;
    ts.teardown().await;
}

/// A body is changed with the `updatedAt` of the card as the writer read it; with
/// another one the patch is refused and changes nothing.
#[tokio::test]
async fn a_body_is_changed_only_from_the_card_as_it_is() {
    let (ts, mut steps) = with_boards().await;
    steps.name("too-long", "a".repeat(BLOCK_TITLE_MAX_CHARS + 1));
    let asked = r#"
POST {cards} {"title": "Card"} => 201 | c=/id | made=/updatedAt
PATCH {ws}/cards/{c} {"body": {document}} => 400 | at /readAt
PATCH {ws}/cards/{c} {"body": {document}, "readAt": {made}} => 200 | patched=/ | read=/updatedAt
  | has {"hasBody": true, "body": {document}}
GET {cards} => 200 | some {"id": "{c}", "hasBody": true, "tasksTotal": 2, "tasksDone": 1}
# The first version is no longer the card's: a refused patch changes nothing.
PATCH {ws}/cards/{c} {"body": null, "readAt": {made}, "title": "Stale"} => 409 | /type is "/problems/conflict"
GET {ws}/cards/{c} => 200 | is {patched}
# A patch that could not be stored anyway is refused for that first.
PATCH {ws}/cards/{c} {"title": "{too-long}", "readAt": {made}} => 400
# `null` takes the body away; a title alone needs no `readAt`.
PATCH {ws}/cards/{c} {"body": null, "readAt": {read}} => 200
  | has {"body": null, "hasBody": false, "tasksTotal": 0, "tasksDone": 0}
GET {cards} => 200 | some {"id": "{c}", "hasBody": false, "tasksTotal": 0, "tasksDone": 0}
PATCH {ws}/cards/{c} {"title": "Renamed"} => 200"#;
    steps.run(asked).await;
    ts.teardown().await;
}

/// A body that may not be stored is a 400 that names `body`, or the node of it that is
/// refused, on both routes.
#[tokio::test]
async fn a_body_that_is_no_document_is_refused() {
    let (ts, mut steps) = with_boards().await;
    let made = r#"POST {cards} {"title": "Card"} => 201 | c=/id | card=/ | made=/updatedAt"#;
    steps.run(made).await;
    for (body, place) in [
        (r#""text""#, "/body"),
        (r#"{"type": "doc", "content": []}"#, "/body"),
        (
            r#"{"type": "doc", "content": [{"type": "paragraph", "extra": true}]}"#,
            "/body/content/0",
        ),
    ] {
        steps.name("body", body);
        let refused = r#"
POST {cards} {"body": {body}} => 400 | at PLACE
PATCH {ws}/cards/{c} {"body": {body}, "readAt": {made}} => 400 | at PLACE"#;
        steps.run(&refused.replace("PLACE", place)).await;
    }
    steps.run("GET {ws}/cards/{c} => 200 | is {card}").await;
    ts.teardown().await;
}

/// Every change of a card moves its `updatedAt` on, so a `readAt` from before a change
/// is refused even when the change came in the same millisecond, and also when the
/// patch carries no body.
#[tokio::test]
async fn a_read_at_from_before_a_change_is_refused() {
    let (ts, mut steps) = with_boards().await;
    // Two patches made from the same read, one right after the other.
    let asked = r#"
POST {cards} {"title": "Card", "body": null} => 201 | c=/id | made=/updatedAt | /body is null
PATCH {ws}/cards/{c} {"body": {document}, "readAt": {made}} => 200 | first=/ | /updatedAt number"#;
    let first = steps.run(asked).await.value();
    let made: i64 = steps.named("made").parse().expect("a time");
    assert!(
        first["updatedAt"].as_i64() > Some(made),
        "{made} before {first}"
    );
    let asked = r#"
PATCH {ws}/cards/{c} {"title": "Second", "readAt": {made}} => 409
GET {ws}/cards/{c} => 200 | is {first}
PATCH {ws}/cards/{c} {"body": null, "readAt": {made}} => 409
GET {ws}/cards/{c} => 200 | is {first}"#;
    steps.run(asked).await;
    ts.teardown().await;
}

/// A body goes to the trash with its card and comes back with it, and a copy of the
/// card has it too.
#[tokio::test]
async fn a_body_comes_back_from_the_trash_and_is_copied() {
    let (ts, mut steps) = with_boards().await;
    let asked = r#"
POST {cards} {"title": "Card", "body": {document}} => 201 | c=/id
POST {cards}/batch-delete {"cardIds": ["{c}"]} => 204
POST {cards}/batch-restore {"cardIds": ["{c}"]} => 200
GET {ws}/cards/{c} => 200 | has {"body": {document}, "tasksTotal": 2, "tasksDone": 1}
GET {cards} => 200 | some {"id": "{c}", "hasBody": true, "tasksTotal": 2, "tasksDone": 1}
POST {cards}/{c}/duplicate => 201 | copy=/id | /body is {document}
GET {ws}/cards/{copy} => 200 | has {"tasksTotal": 2, "tasksDone": 1}
GET {cards} => 200 | some {"id": "{copy}", "hasBody": true, "tasksTotal": 2, "tasksDone": 1}"#;
    steps.run(asked).await;
    ts.teardown().await;
}

/// An image of a body shows a file of the card's board, on every route that takes one.
#[tokio::test]
async fn the_images_of_a_body_are_files_of_its_board() {
    files_of_a_body_are_files_of_its_board("image").await;
}

#[tokio::test]
async fn the_file_blocks_of_a_body_are_files_of_its_board() {
    files_of_a_body_are_files_of_its_board("file").await;
}

async fn files_of_a_body_are_files_of_its_board(kind: &str) {
    let (ts, mut steps) = with_boards().await;
    a_file(&ts, &mut steps, "b", "file", kind).await;
    a_file(&ts, &mut steps, "other", "elsewhere", kind).await;
    naming(&mut steps, "nothing", kind, "7nofile.png".to_owned());
    // A file of another board, or none, is refused on every route that takes a body.
    let asked = r#"
POST {cards} {"title": "Card", "body": {in-elsewhere}} => 400 | at /body
POST {cards} {"title": "Card", "body": {in-nothing}} => 400 | at /body
POST {cards} {"title": "Card", "body": {in-file}} => 201 | c=/id | card=/ | made=/updatedAt
POST {cards}/{c}/comments {"body": {in-elsewhere}} => 400 | at /body
POST {cards}/{c}/comments {"body": {in-nothing}} => 400 | at /body
PATCH {ws}/cards/{c} {"body": {in-elsewhere}, "readAt": {made}} => 400 | at /body
GET {ws}/cards/{c} => 200 | is {card}"#;
    steps.run(asked).await;
    ts.teardown().await;
}

/// Copies the board `b` to the workspace (`copy-to-workspace`): the copy is `beside`, and
/// its card shows `shown-beside`.
async fn copied_to_the_workspace(steps: &mut Steps) {
    let asked = r#"
POST {ws}/containers/{b}/copy-to-workspace {"targetWorkspaceId": "{workspace}"} => 201 | beside=/container/id
GET {ws}/boards/{beside}/cards => 200 | first=/0/id
GET {ws}/cards/{first} => 200 | shown-beside=/body/content/1/attrs/fileId"#;
    steps.run(asked).await;
}

/// The cards with a body of an answered copy of a board, each as `copied` with the file it
/// shows as `shown`: `steps` hold for each. How many there are.
async fn each_copied_card(steps: &mut Steps, copy: &ApiResponse, asked: &str) -> usize {
    let copy = copy.value();
    let blocks = copy["blocks"].as_array().expect("blocks").iter();
    let cards = blocks.filter(|block| block["type"] == "card" && block["body"].is_object());
    let mut count = 0;
    for card in cards {
        count += 1;
        steps.name("copied", text_of(card, "id"));
        steps.name("copied-at", card["updatedAt"].to_string());
        let shown = &card["body"]["content"][1]["attrs"];
        steps.name("shown", text_of(shown, "fileId"));
        steps.run(asked).await;
    }
    count
}

/// A copy of a card, made from its board or of it or of its board, shows a copy of each
/// file of its body, and is answered as it is stored.
#[tokio::test]
async fn a_copy_of_a_body_shows_copies_of_its_files() {
    Box::pin(copies_of_a_body_show_copies_of_its_files("image")).await;
}

#[tokio::test]
async fn a_copy_of_a_body_shows_copies_of_its_file_blocks() {
    Box::pin(copies_of_a_body_show_copies_of_its_files("file")).await;
}

async fn copies_of_a_body_show_copies_of_its_files(kind: &str) {
    let (ts, mut steps) = with_boards().await;
    a_file(&ts, &mut steps, "b", "file", kind).await;
    let made = r#"POST {cards} {"title": "Card", "body": {in-file}} => 201 | c=/id"#;
    steps.run(made).await;
    copied_to_the_workspace(&mut steps).await;
    // The copy of the card shows a copy of the file, a file of the same board, and is
    // answered as it is stored, to be edited from.
    let asked = r#"
GET {ws}/cards/{first} => 200 | /body/content/1/attrs/fileId not "{file}"
GET {ws}/containers/{beside}/files/{shown-beside} => 200
POST {cards}/{c}/duplicate => 201 | copy=/id | at=/updatedAt | shown=/body/content/1/attrs/fileId
  | /body/content/1/attrs/fileId not "{file}"
GET {ws}/cards/{copy} => 200 | /updatedAt is {at} | /body/content/1/attrs/fileId is "{shown}" | /body/content len 2
GET {ws}/containers/{b}/files/{shown} => 200
POST {ws}/containers/{b}/duplicate => 201 | new=/containers/0/id"#;
    let copy = steps.run(asked).await;
    let stored = r"
GET {ws}/containers/{new}/files/{shown} => 200
GET {ws}/cards/{copied} => 200 | /updatedAt is {copied-at}";
    let with_files = each_copied_card(&mut steps, &copy, stored).await;
    assert_eq!(
        with_files, 2,
        "both cards of the board were copied with their file"
    );
    ts.teardown().await;
}

/// A copy of a card that shows an image begins with one version of its body, as any
/// copy of a card does: the body as copied, which shows the copy's own file, and none
/// of the source card's versions. The cards of a copy of its board begin without versions.
/// The source card keeps its versions.
#[tokio::test]
async fn a_copy_of_a_card_that_shows_an_image_begins_with_one_version() {
    a_copy_of_a_card_with_a_file_begins_with_one_version("image").await;
}

#[tokio::test]
async fn a_copy_of_a_card_with_a_file_block_begins_with_one_version() {
    a_copy_of_a_card_with_a_file_begins_with_one_version("file").await;
}

/// That the card `copy` has one version, its body, written by who copied it.
async fn begins_with_one_version(ts: &TestServer, steps: &Steps) {
    let of_copy = versions(&ts.client, steps.named("copy")).await;
    let said = crate::body_versions::said(&of_copy);
    assert_eq!(said, [(1, vec![steps.named("me")], true)], "one version");
}

async fn a_copy_of_a_card_with_a_file_begins_with_one_version(kind: &str) {
    let (ts, mut steps) = with_boards().await;
    a_file(&ts, &mut steps, "b", "file", kind).await;
    let asked = r#"
POST {cards} {"title": "Card", "body": {says before}} => 201 | c=/id | made=/updatedAt
PATCH {ws}/cards/{c} {"body": {in-file}, "readAt": {made}} => 200
GET {ws}/cards/{c}/body-versions => 200 | len 2 | kept=/
POST {cards}/{c}/duplicate => 201 | copy=/id
GET {ws}/cards/{copy} => 200 | /body/content/1/attrs/fileId not "{file}" | shown=/body/content/1/attrs/fileId
  | /body/content len 2
GET {ws}/cards/{copy}/body-versions/1 => 200 | /body/content/1/attrs/fileId is "{shown}""#;
    steps.run(asked).await;
    begins_with_one_version(&ts, &steps).await;

    let copy = steps.run("POST {ws}/containers/{b}/duplicate => 201").await;
    let stored = r#"
GET {ws}/cards/{copied}/body-versions => 200 | is []
GET {ws}/cards/{copied} => 200 | /body/content/1/attrs/fileId is "{shown}" | /body/content len 2
  | /body/content/1/attrs/fileId not "{file}""#;
    let cards = each_copied_card(&mut steps, &copy, stored).await;
    assert_eq!(cards, 2, "both cards of the board were copied");
    steps
        .run("GET {ws}/cards/{c}/body-versions => 200 | is {kept}")
        .await;
    ts.teardown().await;
}

/// A card with an attachment below it is copied with the attachment pointed at a file of
/// its own, which is written as a patch of the attachment: the copy of the card begins
/// with one version of its body all the same.
#[tokio::test]
async fn a_copy_of_a_card_with_an_attachment_below_it_begins_with_one_version() {
    let (ts, mut steps) = with_boards().await;
    a_file(&ts, &mut steps, "b", "file", "file").await;
    let asked = r#"
POST {cards} {"title": "Card", "body": {says the body}} => 201 | c=/id
POST {cards}/{c}/attachments {"fileId": "{file}"} => 201
POST {cards}/{c}/duplicate => 201 | copy=/id
GET {cards}/{copy}/attachments => 200 | /0/fields/fileId not "{file}""#;
    steps.run(asked).await;
    begins_with_one_version(&ts, &steps).await;
    ts.teardown().await;
}

/// The copies of files that copying a card makes are shown by the copies and are not
/// collected, however much later; a file that was uploaded and never shown is.
#[tokio::test]
async fn copied_files_are_shown_and_an_unused_upload_is_collected() {
    copied_files_are_shown_and_unused_ones_collected("image").await;
}

#[tokio::test]
async fn copied_files_of_file_blocks_are_shown_and_an_unused_upload_is_collected() {
    copied_files_are_shown_and_unused_ones_collected("file").await;
}

/// The files that no block shows, collected however new they are.
async fn collected(ts: &TestServer) -> Vec<String> {
    let collected = ts.app.store().collect_unreferenced_files(i64::MAX).await;
    let collected = collected.expect("the files no block shows are collected");
    let names = collected.iter().map(|file| file.stored_name.clone());
    names.collect()
}

async fn copied_files_are_shown_and_unused_ones_collected(kind: &str) {
    let (ts, mut steps) = with_boards().await;
    a_file(&ts, &mut steps, "b", "file", kind).await;
    a_file(&ts, &mut steps, "b", "unused", kind).await;
    let asked = r#"
POST {cards} {"title": "Card", "body": {in-file}} => 201 | c=/id
POST {cards}/{c}/duplicate => 201 | shown=/body/content/1/attrs/fileId"#;
    steps.run(asked).await;
    copied_to_the_workspace(&mut steps).await;
    let unshown = collected(&ts).await;
    assert_eq!(
        unshown,
        [steps.named("unused")],
        "the upload that nothing shows"
    );
    let asked = r"
GET {ws}/containers/{b}/files/{file} => 200
GET {ws}/containers/{b}/files/{shown} => 200
GET {ws}/containers/{beside}/files/{shown-beside} => 200";
    steps.run(asked).await;
    ts.teardown().await;
}

/// A comment has a body as a card does: checked, changed only with `readAt`, and its
/// images files of its board.
#[tokio::test]
async fn a_comment_has_a_body() {
    let (ts, mut steps) = with_boards().await;
    a_file(&ts, &mut steps, "b", "file", "image").await;
    a_file(&ts, &mut steps, "other", "elsewhere", "image").await;
    // Changed with the `updatedAt` it was read at.
    let asked = r#"
POST {cards} {"title": "Card"} => 201 | c=/id
POST {cards}/{c}/comments {"body": {in-elsewhere}} => 400 | at /body
POST {cards}/{c}/comments {"body": {"type": "doc", "content": [{"type": "table"}]}} => 400 | at /body/content/0
POST {cards}/{c}/comments {"body": {in-file}} => 201 | said=/id | /body is {in-file}
GET {cards}/{c}/comments => 200 | /*/id is ["{said}"] | /0/body is {in-file} | read=/0/updatedAt
PATCH {cards}/{c}/comments/{said} {"body": {document}} => 400 | at /readAt
PATCH {cards}/{c}/comments/{said} {"body": {document}, "readAt": {read}} => 200
GET {cards}/{c}/comments => 200 | /*/id is ["{said}"] | /0/body is {document} | read=/0/updatedAt
PATCH {cards}/{c}/comments/{said} {"body": {in-elsewhere}, "readAt": {read}} => 400 | at /body
PATCH {cards}/{c}/comments/{said} {"body": {in-file}, "readAt": {read}} => 200"#;
    steps.run(asked).await;
    ts.teardown().await;
}

/// A comment's body comes back from the trash with it, and the file it shows is not
/// collected; a patch of a comment takes no `type`, so it stays a comment.
#[tokio::test]
async fn a_comment_body_comes_back_from_the_trash_and_keeps_its_file() {
    let (ts, mut steps) = with_boards().await;
    a_file(&ts, &mut steps, "b", "file", "image").await;
    let asked = r#"
POST {cards} {"title": "Card"} => 201 | c=/id
POST {cards}/{c}/comments {"body": {in-file}} => 201 | said=/id | read=/updatedAt
PATCH {cards}/{c}/comments/{said} {"type": "attachment", "readAt": {read}} => 400
DELETE {cards}/{c}/comments/{said} => 204
POST {cards}/{c}/comments/{said}/restore => 200
GET {cards}/{c}/comments => 200 | len 1 | /0 has {"id": "{said}", "type": "comment", "body": {in-file}}"#;
    steps.run(asked).await;
    // Its image keeps the file.
    let nothing: [String; 0] = [];
    assert_eq!(collected(&ts).await, nothing);
    ts.teardown().await;
}

/// A commenter posts comments with bodies and changes their own, and that is all: they
/// upload no file into the board (the permissions of comments stay).
#[tokio::test]
async fn a_commenter_posts_a_body_but_uploads_no_files() {
    let (ts, mut steps) = with_boards().await;
    a_file(&ts, &mut steps, "b", "file", "image").await;
    let asked = r#"
POST {ws}/containers/{b}/members {"userId": "{member}", "role": "commenter"} => 200
POST {cards} {"title": "Card"} => 201 | c=/id
member: POST {cards}/{c}/comments {"body": {in-file}} => 201 | said=/id | read=/updatedAt | /body is {in-file}
member: PATCH {cards}/{c}/comments/{said} {"body": {document}, "readAt": {read}} => 200"#;
    steps.run(asked).await;
    let refused = upload(&ts.client2, steps.named("b"), "mine.png", b"png").await;
    refused.check_forbidden();
    let stored = crate::blocks::blocks_of(&ts.client, steps.named("b")).await;
    assert_eq!(
        stored.len(),
        2,
        "the card and the first comment: {stored:?}"
    );
    ts.teardown().await;
}

/// A comment whose body was changed says so (`editedAt`), and the board's members read
/// what it said before (`getCardCommentVersions`): the text it was posted with, by its
/// author, and each later one, by who wrote it. A reader by the read token, and anybody
/// who is no member, gets no versions. A client sends no `editedAt` (400).
#[tokio::test]
async fn a_changed_comment_says_so_and_its_members_read_what_it_said() {
    let (ts, mut steps) = with_boards().await;
    let share = ts.share(steps.named("b")).await;
    steps.name_redacted("share", share);
    // Nobody but the members: not who is no member, nor a reader by the token. A card has
    // no versions. In the trash the comment keeps them.
    let asked = r#"
POST {cards} {"title": "Card"} => 201 | c=/id
POST {cards}/{c}/comments {"body": {says first}, "editedAt": 5} => 400
POST {cards}/{c}/comments {"body": {says first}} => 201 | said=/id | lacks editedAt
GET {cards}/{c}/comments => 200 | /*/id is ["{said}"] | /0 lacks editedAt | read=/0/updatedAt | posted=/0/createdAt
GET {cards}/{c}/comments/{said}/versions => 200 | is []
PATCH {cards}/{c}/comments/{said} {"body": {says second}, "readAt": {read}} => 200
GET {cards}/{c}/comments => 200 | changed=/0/updatedAt | /0/editedAt is {changed} | /0/body is {says second}
GET {cards}/{c}/comments/{said}/versions => 200 | versions=/
  | is [{"version": 1, "body": {says first}, "writtenBy": "{me}", "writtenAt": {posted}}]
member: GET {cards}/{c}/comments/{said}/versions => 404 | /detail is "board not found"
nobody: GET {cards}/{c}/comments/{said}/versions?readToken={share} => 401
POST {ws}/containers/{b}/members {"userId": "{member}", "role": "viewer"} => 200
member: GET {cards}/{c}/comments/{said}/versions => 200 | is {versions}
GET {cards}/{c}/comments/{c}/versions => 404 | /detail is "comment not found"
DELETE {cards}/{c}/comments/{said} => 204
GET {cards}/{c}/comments/{said}/versions => 200 | is {versions}"#;
    steps.run(asked).await;
    ts.teardown().await;
}
