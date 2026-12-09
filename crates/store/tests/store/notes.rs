//! What a wiki knows of its notes besides their titles and bodies: the rows of a page's
//! front matter follow the page through every write, the trash and back; a link by
//! title waits for its page until a page is called so; a question of the notes finds
//! by tag and property in its order; and its statements are planned on the indexes, as
//! the role the server runs as, behind the wall between organizations.

use fvoci_model::knowledge::{
    FilterOp, NoteQuery, NoteSort, NoteSortDir, PropertyFilter, PropertyScalar,
};
use fvoci_model::{BlockPatch, Body, BodyChange, Container, ContainerKind, NewPage, PageLimits};
use fvoci_store::{Store, StubOutcome};
use serde_json::{Value, json};

use crate::common;
use crate::pages::stored;

/// What a page without any has in a table.
const NO_ROWS: [&str; 0] = [];

/// A page of the wiki called `title`; its identifier.
async fn titled(store: &Store, wiki: &Container, title: &str) -> String {
    let new = NewPage {
        title: title.to_owned(),
        ..NewPage::default()
    };
    store
        .create_page(&wiki.id, &new, PageLimits::default(), &wiki.created_by)
        .await
        .expect("the page is made")
        .first
        .id
}

/// A page of a wiki with another name, a tag and a link by title to no page: a row in
/// each table of what a wiki knows of its notes.
pub(crate) async fn seed_for_tenancy(store: &Store, workspace_id: &str, user_id: &str) {
    let wiki = stored(store, workspace_id, user_id, ContainerKind::Wiki).await;
    let page = titled(store, &wiki, "Ledger").await;
    let value = json!({"aliases": ["Books"], "tags": ["work"]});
    front_matter(store, &page, value, user_id).await;
    says(store, &page, "See [[Nowhere]].", user_id).await;
}

/// Writes the page's front matter.
async fn front_matter(store: &Store, page_id: &str, value: Value, user_id: &str) {
    let mut patch = BlockPatch::default();
    patch.updated_fields.insert("frontmatter".to_owned(), value);
    store
        .patch_block(page_id, &patch, user_id)
        .await
        .expect("the front matter is written");
}

/// Writes the page's body: one paragraph of `text`.
async fn says(store: &Store, page_id: &str, text: &str, user_id: &str) {
    let body = Body::parse(json!({"type": "doc", "content": [
        {"type": "paragraph", "content": [{"type": "text", "text": text}]},
    ]}))
    .expect("a body")
    .expect("not empty");
    let patch = BlockPatch {
        body: BodyChange::Set(body),
        ..BlockPatch::default()
    };
    store
        .patch_block(page_id, &patch, user_id)
        .await
        .expect("the body is written");
}

/// The rows of `sql`, a query of one text column, sorted.
async fn texts(store: &Store, sql: &str) -> Vec<String> {
    let mut rows = store.texts_unchecked(sql).await.expect("the rows are read");
    rows.sort_unstable();
    rows
}

async fn tags_of(store: &Store, page_id: &str) -> Vec<String> {
    texts(
        store,
        &format!("SELECT tag FROM page_tags WHERE CAST(block_id AS TEXT) = '{page_id}'"),
    )
    .await
}

async fn waiting_in(store: &Store, wiki: &Container) -> Vec<String> {
    texts(
        store,
        &format!(
            "SELECT target_title FROM unresolved_wiki_links WHERE CAST(container_id AS TEXT) = '{}'",
            wiki.id
        ),
    )
    .await
}

#[tokio::test]
async fn the_rows_of_front_matter_follow_the_page_through_the_trash() {
    let test = common::setup().await;
    let user = common::user(&test, "angela").await;
    let workspace = common::workspace_of(&test, &[&user]).await;
    let wiki = stored(&test, &workspace, &user, ContainerKind::Wiki).await;
    let page = titled(&test, &wiki, "Ledger").await;
    front_matter(
        &test,
        &page,
        json!({"aliases": ["Books"], "tags": ["Work/Q3", "idea"],
               "properties": [{"key": "Score", "type": "number", "value": 3}]}),
        &user,
    )
    .await;
    assert_eq!(tags_of(&test, &page).await, ["idea", "work/q3"]);
    let aliases =
        format!("SELECT alias_lower FROM page_aliases WHERE CAST(block_id AS TEXT) = '{page}'");
    assert_eq!(texts(&test, &aliases).await, ["books"]);

    // A write of the body alone leaves them; one of the front matter makes them anew.
    says(&test, &page, "words", &user).await;
    assert_eq!(tags_of(&test, &page).await, ["idea", "work/q3"]);
    front_matter(&test, &page, json!({"tags": ["done"]}), &user).await;
    assert_eq!(tags_of(&test, &page).await, ["done"]);
    assert_eq!(texts(&test, &aliases).await, NO_ROWS);

    test.delete_block(&page, &user).await.expect("deleted");
    assert_eq!(tags_of(&test, &page).await, NO_ROWS, "the trash takes them");
    let restored = test
        .undelete_page(&wiki.id, &page, PageLimits::default(), &user)
        .await
        .expect("restored");
    assert_eq!(restored.first.id, page);
    assert_eq!(
        tags_of(&test, &page).await,
        ["done"],
        "and they come back with it"
    );
    test.teardown().await;
}

#[tokio::test]
async fn a_link_by_title_waits_until_a_page_is_called_so() {
    let test = common::setup().await;
    let user = common::user(&test, "oscar").await;
    let workspace = common::workspace_of(&test, &[&user]).await;
    let wiki = stored(&test, &workspace, &user, ContainerKind::Wiki).await;
    let other = stored(&test, &workspace, &user, ContainerKind::Wiki).await;
    let source = titled(&test, &wiki, "Notes").await;
    says(
        &test,
        &source,
        "See [[Ledger]], [[Roadmap|the plan]], [[Café]] and [[notes]].",
        &user,
    )
    .await;
    assert_eq!(
        waiting_in(&test, &wiki).await,
        ["Café", "Ledger", "Roadmap"]
    );

    // A page of another wiki is no page of this one.
    titled(&test, &other, "Ledger").await;
    assert_eq!(
        waiting_in(&test, &wiki).await,
        ["Café", "Ledger", "Roadmap"]
    );
    titled(&test, &wiki, "LEDGER").await;
    let plan = titled(&test, &wiki, "Plan").await;
    front_matter(&test, &plan, json!({"aliases": ["roadmap"]}), &user).await;
    assert_eq!(waiting_in(&test, &wiki).await, ["Café"]);

    // The page made for it finds the page that waited, under the wiki's lock.
    let new = NewPage {
        title: "CAFÉ".to_owned(),
        ..NewPage::default()
    };
    let made = test
        .page_for_stub(&wiki.id, &new, PageLimits::default(), &user)
        .await
        .expect("made");
    let StubOutcome::Made { written, sources } = made else {
        panic!("a page is made: {made:?}");
    };
    assert_eq!(sources, [source.as_str()]);
    assert_eq!(waiting_in(&test, &wiki).await, NO_ROWS);
    let again = test
        .page_for_stub(&wiki.id, &new, PageLimits::default(), &user)
        .await
        .expect("found");
    assert!(matches!(
        again,
        StubOutcome::Found { ref page, ref sources }
            if page.id == written.first.id && sources == &[source.as_str()]
    ));
    test.teardown().await;
}

#[tokio::test]
async fn a_question_of_the_notes_finds_by_tag_and_property_in_its_order() {
    let test = common::setup().await;
    let user = common::user(&test, "kevin").await;
    let workspace = common::workspace_of(&test, &[&user]).await;
    let wiki = stored(&test, &workspace, &user, ContainerKind::Wiki).await;
    let mut pages = Vec::new();
    for (title, tag, score) in [
        ("A", "work", 1),
        ("B", "work/q3", 5),
        ("C", "workshop", 9),
        ("D", "Work/Q4", 7),
    ] {
        let page = titled(&test, &wiki, title).await;
        front_matter(
            &test,
            &page,
            json!({"tags": [tag], "properties": [
                {"key": "score", "type": "number", "value": score},
                {"key": "state", "type": "text", "value": if score > 4 { "Open" } else { "closed" }},
            ]}),
            &user,
        )
        .await;
        pages.push(page);
    }
    let ask = async |query: NoteQuery| {
        let (found, more) = test
            .query_notes(&workspace, &[wiki.id.as_str()], &query)
            .await
            .expect("asked");
        (
            found.into_iter().map(|page| page.title).collect::<Vec<_>>(),
            more,
        )
    };
    let by_score = NoteQuery {
        tag_prefix: "#WORK/".to_owned(),
        sort_by: NoteSort::Property("Score".to_owned()),
        sort_dir: NoteSortDir::Asc,
        ..NoteQuery::default()
    }
    .checked()
    .expect("a question");
    assert_eq!(
        ask(by_score.clone()).await,
        (vec!["A".into(), "B".into(), "D".into()], false)
    );
    let open = NoteQuery {
        property_filters: vec![
            PropertyFilter {
                key: "state".into(),
                op: FilterOp::Eq,
                value: Some(PropertyScalar::Text("OPEN".into())),
            },
            PropertyFilter {
                key: "score".into(),
                op: FilterOp::Lte,
                value: Some(PropertyScalar::Number(7.0)),
            },
        ],
        limit: 1,
        ..by_score
    };
    assert_eq!(ask(open).await, (vec!["B".into()], true));
    test.teardown().await;
}

#[tokio::test]
async fn the_questions_are_planned_on_their_indexes_behind_the_wall() {
    let test = common::setup().await;
    let user = common::user(&test, "toby").await;
    let workspace = common::workspace_of(&test, &[&user]).await;
    let wiki = stored(&test, &workspace, &user, ContainerKind::Wiki).await;
    let page = titled(&test, &wiki, "Ledger").await;
    front_matter(
        &test,
        &page,
        json!({"aliases": ["Books"], "tags": ["work"]}),
        &user,
    )
    .await;
    let query = NoteQuery {
        tag_prefix: "work".to_owned(),
        ..NoteQuery::default()
    };
    let role = test
        .texts_unchecked("SELECT current_user::text")
        .await
        .expect("the role");
    let plan = test
        .plan_of_the_note_query(&workspace, &[wiki.id.as_str()], &query)
        .await
        .expect("a plan");
    eprintln!("note query plan as {role:?}:\n{}", plan.join("\n"));
    // The tag's own condition, leakproof, is the index's: not a filter after the wall.
    assert!(
        plan.iter().any(|line| line.contains("Index Cond:")
            && (line.contains("tag = ") || line.contains("tag ~>=~ "))),
        "{plan:#?}"
    );
    assert!(
        plan.iter().any(|line| line.contains("page_tags_tag_idx")),
        "{plan:#?}"
    );
    let plan = test
        .plan_of_the_alias_search(&workspace, &[wiki.id.as_str()], &["boo".to_owned()])
        .await
        .expect("a plan");
    eprintln!("alias search plan as {role:?}:\n{}", plan.join("\n"));
    assert!(
        plan.iter()
            .any(|line| line.contains("Index Cond:") && line.contains("container_id")),
        "{plan:#?}"
    );
    assert!(
        !plan
            .iter()
            .any(|line| line.contains("Seq Scan on page_aliases")),
        "{plan:#?}"
    );
    test.teardown().await;
}

#[tokio::test]
async fn a_mention_is_a_text_with_the_name_and_no_reference_to_the_note() {
    let test = common::setup().await;
    let user = common::user(&test, "creed").await;
    let workspace = common::workspace_of(&test, &[&user]).await;
    let wiki = stored(&test, &workspace, &user, ContainerKind::Wiki).await;
    let target = titled(&test, &wiki, "Ledger").await;
    let mentions = titled(&test, &wiki, "Mentions").await;
    says(&test, &mentions, "the LEDGER is due", &user).await;
    let silent = titled(&test, &wiki, "Silent").await;
    says(&test, &silent, "nothing here", &user).await;
    let found = test
        .mention_candidates(&[wiki.id.as_str()], &target, &["Ledger".to_owned()])
        .await
        .expect("found");
    let ids: Vec<&str> = found
        .iter()
        .map(|candidate| candidate.block.id.as_str())
        .collect();
    assert_eq!(ids, [mentions.as_str()]);
    assert!(found[0].text.contains("LEDGER"));
    assert!(found[0].block.body.is_some());
    test.teardown().await;
}

#[tokio::test]
async fn pages_by_alias_deduplicates_in_sql_and_honors_limit() {
    let test = common::setup().await;
    let user = common::user(&test, "pam").await;
    let workspace = common::workspace_of(&test, &[&user]).await;
    let wiki = stored(&test, &workspace, &user, ContainerKind::Wiki).await;
    for index in 0..5 {
        let page = titled(&test, &wiki, &format!("Older {index}")).await;
        front_matter(
            &test,
            &page,
            json!({"aliases": [format!("a_other_{index}")]}),
            &user,
        )
        .await;
    }
    let many = titled(&test, &wiki, "Many").await;
    let aliases: Vec<String> = (1..=20).map(|n| format!("a_{n:02}")).collect();
    front_matter(&test, &many, json!({"aliases": aliases}), &user).await;

    let five = test
        .pages_by_alias(&workspace, &[wiki.id.as_str()], &["a".to_owned()], 5)
        .await
        .expect("five");
    assert_eq!(five.len(), 5, "{five:?}");
    let three = test
        .pages_by_alias(&workspace, &[wiki.id.as_str()], &["a".to_owned()], 3)
        .await
        .expect("three");
    assert_eq!(three.len(), 3, "{three:?}");
    test.teardown().await;
}
