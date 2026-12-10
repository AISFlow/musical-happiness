//! What a share link serves of a body that is under review: the body as accepted. The
//! text of a suggested insertion nobody accepted is not there, a suggested deletion's is
//! plain text, and no mark of a suggestion or of an inline comment, nor its writer, its
//! time or its thread, reaches whoever holds the token alone; a member of the workspace
//! still reads the marks.

use serde_json::{Value, json};

use crate::common::{Client, Setup, TEST_WS, TestServer};
use crate::references::made;
use crate::references_to::card_of;

/// The time every suggestion below says it was made at.
const SUGGESTED_AT: &str = "1765000000000";

/// The words of the body's first paragraph, whichever nodes hold them.
fn said(body: &Value) -> String {
    let nodes = body["content"][0]["content"].as_array();
    nodes
        .into_iter()
        .flatten()
        .filter_map(|node| node["text"].as_str())
        .collect()
}

/// A body of one paragraph: a suggested insertion and a suggested deletion by `me`, and
/// the anchor of the thread `thread`.
fn reviewed_body(me: &str, suggestion: &str, thread: &str) -> Value {
    let meta = format!("{suggestion}|{me}|{SUGGESTED_AT}");
    let marked = |text: &str, mark: Value| json!({"type": "text", "text": text, "marks": [mark]});
    json!({"type": "doc", "content": [{"type": "paragraph", "content": [
        {"type": "text", "text": "kept "},
        marked("proposed ", json!({"type": "suggestionInsert", "attrs": {"meta": meta}})),
        marked("withdrawn ", json!({"type": "suggestionDelete", "attrs": {"meta": meta}})),
        marked("noted", json!({"type": "inlineComment", "attrs": {"threadId": thread}})),
    ]}]})
}

/// A thread opened by `owner` on the block: its identifier.
async fn thread_on(owner: &Client, block: &str) -> String {
    let thread = owner
        .post(
            &format!("{TEST_WS}/blocks/{block}/inline-threads"),
            &json!({"anchorQuote": "noted", "body": "a note"}),
        )
        .await;
    thread.check_created();
    thread.value()["id"].as_str().expect("a thread").to_owned()
}

/// Writes `body` to the card, page or unit at `path`, as `owner`.
async fn write_body(owner: &Client, path: &str, body: &Value) {
    let read_at = owner.get(path).await.value()["updatedAt"].clone();
    owner
        .patch(path, &json!({"readAt": read_at, "body": body}))
        .await
        .check_ok();
}

/// The read token of the container's link, which `owner` turns on.
async fn shared(owner: &Client, container: &str) -> String {
    let link = owner
        .post(
            &format!("{TEST_WS}/containers/{container}/public-link"),
            &json!({"enabled": true}),
        )
        .await;
    link.value()["token"].as_str().expect("a token").to_owned()
}

/// What of the review must not be in an answer read by the token alone.
struct Review {
    me: String,
    suggestion: String,
    thread: String,
}

impl Review {
    async fn of(th: &TestServer) -> Self {
        Self {
            me: th.client.me().await.id,
            suggestion: fvoci_model::new_id(),
            thread: String::new(),
        }
    }

    fn body(&self) -> Value {
        reviewed_body(&self.me, &self.suggestion, &self.thread)
    }

    /// Fails if the answer holds anything of the review.
    fn assert_absent_from(&self, answer: &str, what: &str) {
        let marks = [
            "suggestionInsert",
            "suggestionDelete",
            "inlineComment",
            "proposed",
        ];
        let named = [
            self.suggestion.as_str(),
            self.thread.as_str(),
            &self.me,
            SUGGESTED_AT,
        ];
        for gone in marks.into_iter().chain(named) {
            assert!(!answer.contains(gone), "{what} shows {gone}: {answer}");
        }
    }
}

/// A board's link serves a card's body as accepted, in the blocks and in the cards it
/// lists, while a member of the workspace reads the card's marks as before.
#[tokio::test]
async fn a_shared_board_shows_its_cards_as_accepted() {
    let th = Setup::local_mode().start().await.init_basic().await;
    let owner = &th.client;
    let mine = made(owner, TEST_WS, "private", "Reviewed board").await;
    let card = card_of(owner, TEST_WS, &mine.board, "reviewed").await;
    let mut review = Review::of(&th).await;
    review.thread = thread_on(owner, &card).await;
    let path = format!("{TEST_WS}/cards/{card}");
    write_body(owner, &path, &review.body()).await;
    let token = shared(owner, &mine.board).await;
    let anyone = th.anonymous();

    let blocks = anyone
        .get(&format!(
            "/shared/{}/blocks?blockId={card}&readToken={token}",
            mine.board
        ))
        .await;
    blocks.check_ok();
    let block = &blocks.value()[0];
    assert_eq!(
        said(&block["body"]),
        "kept withdrawn noted",
        "{}",
        blocks.text()
    );
    review.assert_absent_from(&blocks.text(), "getSharedBlocks");
    let cards = anyone
        .get(&format!(
            "/shared/{}/cards?preview=true&readToken={token}",
            mine.board
        ))
        .await;
    cards.check_ok();
    review.assert_absent_from(&cards.text(), "getSharedCards");

    let member = owner.get(&path).await;
    for kept in ["suggestionInsert", "proposed", review.thread.as_str()] {
        assert!(member.text().contains(kept), "a member reads {kept}");
    }
    th.teardown().await;
}

/// A wiki's link serves a page's body as accepted.
#[tokio::test]
async fn a_shared_wiki_shows_its_page_as_accepted() {
    let th = Setup::local_mode().start().await.init_basic().await;
    let owner = &th.client;
    let mine = made(owner, TEST_WS, "private", "Reviewed wiki").await;
    let mut review = Review::of(&th).await;
    review.thread = thread_on(owner, &mine.page).await;
    let path = format!("{TEST_WS}/wikis/{}/pages/{}", mine.wiki, mine.page);
    write_body(owner, &path, &review.body()).await;
    let token = shared(owner, &mine.wiki).await;

    let page = th
        .anonymous()
        .get(&format!(
            "/shared/{}/pages/{}?readToken={token}",
            mine.wiki, mine.page
        ))
        .await;
    page.check_ok();
    assert_eq!(
        said(&page.value()["body"]),
        "kept withdrawn noted",
        "{}",
        page.text()
    );
    review.assert_absent_from(&page.text(), "getSharedPage");
    assert!(owner.get(&path).await.text().contains("suggestionDelete"));
    th.teardown().await;
}

/// A course's link serves a unit's body as accepted.
#[tokio::test]
async fn a_shared_course_shows_its_unit_as_accepted() {
    let th = Setup::local_mode().start().await.init_basic().await;
    let owner = &th.client;
    let course = owner
        .post(
            &format!("{TEST_WS}/courses"),
            &json!({"visibility": "private", "title": "Reviewed course"}),
        )
        .await;
    course.check_created();
    let course = course.value()["id"].as_str().expect("a course").to_owned();
    let units = format!("{TEST_WS}/courses/{course}/units");
    let unit = owner.post(&units, &json!({"title": "Reviewed unit"})).await;
    unit.check_created();
    let unit = unit.value()["id"].as_str().expect("a unit").to_owned();
    let mut review = Review::of(&th).await;
    review.thread = thread_on(owner, &unit).await;
    write_body(owner, &format!("{units}/{unit}"), &review.body()).await;
    let token = shared(owner, &course).await;

    let read = th
        .anonymous()
        .get(&format!("/shared/{course}/units/{unit}?readToken={token}"))
        .await;
    read.check_ok();
    assert_eq!(
        said(&read.value()["body"]),
        "kept withdrawn noted",
        "{}",
        read.text()
    );
    review.assert_absent_from(&read.text(), "getSharedUnit");
    th.teardown().await;
}

/// A journal's link serves an entry's body as accepted, and its list says nothing of the
/// suggestion either. No thread opens on a journal entry: its anchor names one in form.
#[tokio::test]
async fn a_shared_journal_shows_its_entry_as_accepted() {
    let th = Setup::local_mode().start().await.init_basic().await;
    let owner = &th.client;
    let journal = owner
        .post(
            &format!("{TEST_WS}/journals"),
            &json!({"title": "Reviewed log"}),
        )
        .await;
    journal.check_created();
    let journal = journal.value()["id"]
        .as_str()
        .expect("a journal")
        .to_owned();
    let mut review = Review::of(&th).await;
    review.thread = fvoci_model::new_id();
    let entry = owner
        .post(
            &format!("{TEST_WS}/journals/{journal}/entries"),
            &json!({"title": "Reviewed entry", "body": review.body()}),
        )
        .await;
    entry.check_created();
    let entry = entry.value()["id"].as_str().expect("an entry").to_owned();
    let token = shared(owner, &journal).await;
    let anyone = th.anonymous();

    let one = anyone
        .get(&format!(
            "/shared/{journal}/journal/entries/{entry}?readToken={token}"
        ))
        .await;
    one.check_ok();
    assert_eq!(
        said(&one.value()["body"]),
        "kept withdrawn noted",
        "{}",
        one.text()
    );
    review.assert_absent_from(&one.text(), "getSharedJournalEntry");
    let listed = anyone
        .get(&format!(
            "/shared/{journal}/journal/entries?readToken={token}"
        ))
        .await;
    listed.check_ok();
    review.assert_absent_from(&listed.text(), "getSharedJournalEntries");
    th.teardown().await;
}
