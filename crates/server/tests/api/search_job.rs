//! The index job (`search::tend`): takes the organizations whose rows are stale in turn,
//! so that one organization's backlog keeps no other's rows waiting, and leaves a row
//! whose write fails alone for a while, the rows after it going on.

use fvoci_model::{Block, BlockType, ContainerVisibility, User, Workspace, new_id};

use crate::boards::new_board;
use crate::common::{Setup, TEST_WORKSPACE_ID, TestServer};
use crate::content_search::stored_card;

/// The version of the analysis the job writes.
const VERSION: i32 = fvoci_analyzer::ANALYZER_VERSION;

/// The version of the row of the search of `block_id`.
async fn version_of(th: &TestServer, block_id: &str) -> String {
    th.app
        .store()
        .system()
        .texts_unchecked(&format!(
            "SELECT analyzer_version::text FROM search_blocks WHERE block_id = '{block_id}'"
        ))
        .await
        .expect("the row is read")
        .remove(0)
}

/// Runs `statement` as the server's role past the wall.
async fn run(th: &TestServer, statement: &str) {
    th.app
        .store()
        .system()
        .execute_unchecked(statement)
        .await
        .unwrap_or_else(|error| panic!("{error}: {statement:.300}"));
}

#[tokio::test]
async fn an_organization_of_many_stale_rows_keeps_no_other_waiting() {
    let th = Setup::native().start().await.init_basic().await;
    let me = th.client.me().await.id;
    let board = th
        .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Private)
        .await;
    let ours = th
        .app
        .store()
        .system()
        .texts_unchecked(&format!(
            "SELECT org_id::text FROM workspaces WHERE id = '{TEST_WORKSPACE_ID}'"
        ))
        .await
        .expect("the organization")
        .remove(0);
    // More stale rows than a run of the job takes (16 batches of 64).
    run(
        &th,
        &format!(
            "WITH g AS (SELECT g, gen_random_uuid() AS id FROM generate_series(1, 1100) AS g), \
             made AS (INSERT INTO blocks (id, org_id, container_id, type, title, fields, \
                      body_text, created_by, modified_by, created_at, updated_at) \
                      SELECT id, '{ours}', '{board}', 'card', '카드 ' || g, '{{}}', '본문', \
                             '{me}', '{me}', now(), now() FROM g RETURNING id) \
             INSERT INTO search_blocks (org_id, block_id, title, body, search_vector, \
                                        analyzer_version, updated_at) \
             SELECT '{ours}', g.id, '카드 ' || g.g, '본문', ''::tsvector, 0, now() \
             FROM g JOIN made ON made.id = g.id",
            board = board.id,
        ),
    )
    .await;
    // One stale row of an organization made after ours: after ours in every order.
    let workspace_id = new_id();
    let theirs = th
        .app
        .store()
        .create_organization(
            "theirs",
            &Workspace {
                id: workspace_id.clone(),
                title: "theirs".to_owned(),
                ..Workspace::default()
            },
        )
        .await
        .expect("another organization");
    let other = th.app.store().for_org(&theirs).expect("an identifier");
    // Made in the one workspace of their organization, where they work.
    let mut owner = User {
        id: new_id(),
        username: "owner.theirs".to_owned(),
        email: "owner.theirs@sample.com".to_owned(),
        ..User::default()
    };
    other.create_user(&mut owner).await.expect("their user");
    let mut their_board = new_board(&workspace_id, ContainerVisibility::Private, "Theirs");
    their_board.id = new_id();
    other
        .insert_container_with_admin(&mut their_board, &owner.id)
        .await
        .expect("their board");
    let their_card = stored_card(&other, &their_board.id, "그들의 카드").await;
    run(
        &th,
        &format!(
            "UPDATE search_blocks SET analyzer_version = 0, search_vector = ''::tsvector \
             WHERE block_id = '{their_card}'"
        ),
    )
    .await;

    let analyzed = fvoci_server::search::tend(&th.app).await;
    let theirs_now = version_of(&th, &their_card).await;
    th.teardown().await;

    assert!(analyzed > 64, "{analyzed} rows in a run");
    assert_eq!(
        theirs_now,
        VERSION.to_string(),
        "their one row is analyzed in the first run, behind ours"
    );
}

#[tokio::test]
async fn a_row_whose_write_fails_is_left_alone_and_the_rows_after_it_go_on() {
    let th = Setup::native().start().await.init_basic().await;
    let board = th
        .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Private)
        .await;
    let mut cards = Vec::new();
    for title in ["첫째", "둘째", "셋째"] {
        let mut card = Block {
            id: new_id(),
            container_id: board.id.clone(),
            block_type: BlockType::Card,
            title: title.to_owned(),
            ..Block::default()
        };
        th.app
            .store()
            .insert_block(&mut card, "")
            .await
            .expect("the card is stored");
        cards.push(card.id);
    }
    cards.sort();
    let refused = &cards[0];
    run(
        &th,
        "UPDATE search_blocks SET analyzer_version = 0, search_vector = ''::tsvector",
    )
    .await;
    // Every write of the first row's vector fails, and is counted where a rollback
    // does not take the count back.
    th.execute_as_administrator("CREATE SEQUENCE index_attempts")
        .await;
    th.execute_as_administrator("GRANT SELECT ON SEQUENCE index_attempts TO PUBLIC")
        .await;
    th.execute_as_administrator(&format!(
        "CREATE FUNCTION refuse_one() RETURNS trigger LANGUAGE plpgsql SECURITY DEFINER \
         SET search_path FROM CURRENT AS $refuse$ BEGIN \
           IF NEW.block_id = '{refused}' AND NEW.analyzer_version > 0 THEN \
             PERFORM nextval('index_attempts'); \
             RAISE EXCEPTION 'refused for the test'; \
           END IF; \
           RETURN NEW; \
         END $refuse$"
    ))
    .await;
    th.execute_as_administrator(
        "CREATE TRIGGER refuse_one BEFORE UPDATE ON search_blocks \
         FOR EACH ROW EXECUTE FUNCTION refuse_one()",
    )
    .await;
    let attempts = async || {
        th.app
            .store()
            .system()
            .texts_unchecked(
                "SELECT CASE WHEN is_called THEN last_value ELSE 0 END::text FROM index_attempts",
            )
            .await
            .expect("the attempts")
            .remove(0)
    };

    fvoci_server::search::tend(&th.app).await;
    let mut after_first = Vec::new();
    for card in &cards {
        after_first.push(version_of(&th, card).await);
    }
    let tried_once = attempts().await;
    fvoci_server::search::tend(&th.app).await;
    let tried_after = attempts().await;
    th.teardown().await;

    let version = VERSION.to_string();
    assert_eq!(
        after_first,
        ["0", version.as_str(), version.as_str()],
        "the refused row stays stale and the others are analyzed"
    );
    assert_eq!(tried_once, "1");
    assert_eq!(tried_after, "1", "left alone by the next run");
}
