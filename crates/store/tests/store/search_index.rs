//! The index of the workspace search in PostgreSQL (`search_blocks`, the files'
//! vectors): a card is found as soon as it is written and not once it went, and again
//! when it comes back; what a transaction leaves to the index job, and what an older
//! analyzer made, is found once the job ran; a file is found by its text, by a part of
//! its name and by a typo in it, named where it matched and the card's own text did not,
//! and alone where the search looks at the files alone, again once a board that shows
//! it comes back; a query at the analyzer's bound, and a word in every card, are
//! answered within the search's time; past 400 that match the rest are not ranked;
//! marks alone are looked for by no letters; and what the job is still to analyze is
//! read an entry a group, not a row.

use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use fvoci_model::{Block, BlockType, CardsPlan, SpreadsheetWarnings, new_id};
use fvoci_store::{PlannedAppend, Projection, Store, TextFound, TextHit, TextSearch};

use crate::attachment_search::{index, insert_card_with_files, plain_body, save_doc_file};
use crate::common;

/// The version of the analysis the rows are made by.
const VERSION: i32 = fvoci_analyzer::ANALYZER_VERSION;

/// The rows of the search, `id:version`, in order.
async fn rows(store: &Store) -> Vec<String> {
    store
        .system()
        .texts_unchecked(
            "SELECT block_id::text || ':' || analyzer_version::text FROM search_blocks ORDER BY 1",
        )
        .await
        .expect("the rows are read")
}

/// What the search of `workspace_id` finds for `typed` now, without running the job.
pub(crate) async fn found_now(store: &Store, workspace_id: &str, typed: &str) -> Vec<String> {
    found_within(store, workspace_id, typed, 50, Duration::from_secs(10))
        .await
        .expect("answered in its time")
}

/// What the search finds, at most `limit`, within `time`; `None` if it was stopped.
async fn found_within(
    store: &Store,
    workspace_id: &str,
    typed: &str,
    limit: i64,
    time: Duration,
) -> Option<Vec<String>> {
    let hits = hits_within(store, workspace_id, typed, Looking::Everywhere, limit, time).await?;
    Some(hits.into_iter().map(|hit| hit.id).collect())
}

/// Where a search looks: at the cards' own text and the files they show, or at the files
/// alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Looking {
    Everywhere,
    AtFiles,
}

/// What it finds now, each with the name of the file that matched.
async fn found_with_files(
    store: &Store,
    workspace_id: &str,
    typed: &str,
    looking: Looking,
) -> Vec<(String, Option<String>)> {
    hits_within(
        store,
        workspace_id,
        typed,
        looking,
        50,
        Duration::from_secs(10),
    )
    .await
    .expect("answered in its time")
    .into_iter()
    .map(|hit| (hit.id, hit.file))
    .collect()
}

async fn hits_within(
    store: &Store,
    workspace_id: &str,
    typed: &str,
    looking: Looking,
    limit: i64,
    time: Duration,
) -> Option<Vec<TextHit>> {
    let query = fvoci_analyzer::analyze_query(typed);
    let begun = AtomicBool::new(false);
    let search = TextSearch {
        workspace_id,
        containers: None,
        kind: None,
        own: looking == Looking::Everywhere,
        query: query.as_ref(),
        typed,
        begun: &begun,
    };
    match store
        .search_text(&search, limit, Instant::now() + time)
        .await
        .expect("the search runs")
    {
        TextFound::Found(hits) => Some(hits),
        TextFound::OutOfTime => None,
    }
}

/// A workspace, a writer and a board of theirs.
async fn a_board(store: &Store) -> (String, String, String) {
    let user_id = common::user(store, "writer").await;
    let workspace_id = common::workspace(store).await;
    let board = common::create_test_boards(store, &workspace_id, &user_id, 1)
        .await
        .remove(0);
    (user_id, workspace_id, board.id)
}

#[tokio::test]
async fn a_card_is_found_as_soon_as_it_is_written_not_in_the_trash_and_again_back() {
    let test = common::setup().await;
    let store = &test.store;
    let (user_id, workspace_id, board_id) = a_board(store).await;
    let body = "결제 후 7일이 지나면 환불규정을 따라 처리합니다.";
    let card = insert_card_with_files(store, &board_id, &user_id, "약관", body, &[]).await;
    // The write analyzed it: no job ran.
    assert_eq!(rows(store).await, [format!("{}:{VERSION}", card.id)]);
    assert_eq!(
        found_now(store, &workspace_id, "환불 규정").await,
        [card.id.as_str()]
    );

    store
        .delete_block(&card.id, &user_id)
        .await
        .expect("trashed");
    assert_eq!(rows(store).await, Vec::<String>::new());
    assert_eq!(
        found_now(store, &workspace_id, "환불 규정").await,
        Vec::<String>::new()
    );
    store
        .undelete_block(&card.id, &user_id)
        .await
        .expect("restored");
    assert_eq!(
        found_now(store, &workspace_id, "환불 규정").await,
        [card.id.as_str()]
    );

    // The board with its cards: gone with it, and back with it.
    store
        .delete_container(&board_id, &user_id)
        .await
        .expect("board trashed");
    assert_eq!(rows(store).await, Vec::<String>::new());
    store
        .undelete_container(&board_id, &user_id)
        .await
        .expect("board restored");
    index(store).await;
    assert_eq!(rows(store).await, [format!("{}:{VERSION}", card.id)]);
    assert_eq!(
        found_now(store, &workspace_id, "환불 규정").await,
        [card.id.as_str()]
    );
    test.teardown().await;
}

#[tokio::test]
async fn what_a_transaction_leaves_and_an_older_analyzer_made_is_found_once_the_job_ran() {
    let test = common::setup().await;
    let store = &test.store;
    let (user_id, workspace_id, board_id) = a_board(store).await;
    // Past what a transaction analyzes itself (about 37 KB of 32 KiB), within what is
    // indexed (64 KiB): written with an empty vector.
    let long = format!("{} 환불규정을 따릅니다", "가나다라마바사 ".repeat(1_700));
    let card = insert_card_with_files(store, &board_id, &user_id, "긴 카드", &long, &[]).await;
    assert_eq!(rows(store).await, [format!("{}:0", card.id)]);
    assert_eq!(
        found_now(store, &workspace_id, "환불 규정").await,
        Vec::<String>::new()
    );
    index(store).await;
    assert_eq!(rows(store).await, [format!("{}:{VERSION}", card.id)]);
    assert_eq!(
        found_now(store, &workspace_id, "환불 규정").await,
        [card.id.as_str()]
    );

    // As an older analyzer left it: analyzed again by the job.
    common::execute_raw(
        &test.database_connection(),
        "UPDATE search_blocks SET analyzer_version = 0, search_vector = ''::tsvector",
    )
    .await;
    assert_eq!(
        found_now(store, &workspace_id, "환불 규정").await,
        Vec::<String>::new()
    );
    index(store).await;
    assert_eq!(
        found_now(store, &workspace_id, "환불 규정").await,
        [card.id.as_str()]
    );
    test.teardown().await;
}

#[tokio::test]
async fn a_file_is_found_by_its_text_by_a_part_of_its_name_and_by_a_typo_in_it() {
    let test = common::setup().await;
    let store = &test.store;
    let (user_id, workspace_id, board_id) = a_board(store).await;
    let org_id = store.tenant().org_id().expect("an organization");
    let file = save_doc_file(
        store,
        &org_id,
        &board_id,
        "q3.pdf",
        "quarterly-report.pdf",
        ".pdf",
        "3분기 매출 집계표",
    )
    .await;
    let card = insert_card_with_files(
        store,
        &board_id,
        &user_id,
        "첨부",
        "파일",
        &[&file.stored_name],
    )
    .await;
    // The name is looked for by its letters at once; the text once the job analyzed it.
    assert_eq!(
        found_now(store, &workspace_id, "report").await,
        [card.id.as_str()]
    );
    assert_eq!(
        found_now(store, &workspace_id, "quartely").await,
        [card.id.as_str()]
    );
    assert_eq!(
        found_now(store, &workspace_id, "매출 집계").await,
        Vec::<String>::new()
    );
    index(store).await;
    assert_eq!(
        found_now(store, &workspace_id, "매출 집계").await,
        [card.id.as_str()]
    );
    assert_eq!(
        found_now(store, &workspace_id, "invoice").await,
        Vec::<String>::new()
    );
    // The file that matched is named where the card's own text did not; looking at the
    // files alone finds the card by its file, and not by its own text.
    let named = |file: Option<&str>| vec![(card.id.clone(), file.map(str::to_owned))];
    let by_file = named(Some("quarterly-report.pdf"));
    assert_eq!(
        found_with_files(store, &workspace_id, "매출 집계", Looking::Everywhere).await,
        by_file
    );
    assert_eq!(
        found_with_files(store, &workspace_id, "매출 집계", Looking::AtFiles).await,
        by_file
    );
    assert_eq!(
        found_with_files(store, &workspace_id, "quartely", Looking::AtFiles).await,
        by_file
    );
    assert_eq!(
        found_with_files(store, &workspace_id, "첨부", Looking::Everywhere).await,
        named(None)
    );
    let none: Vec<(String, Option<String>)> = Vec::new();
    assert_eq!(
        found_with_files(store, &workspace_id, "첨부", Looking::AtFiles).await,
        none
    );
    test.teardown().await;
}

#[tokio::test]
async fn the_longest_query_and_a_word_of_every_card_are_answered_in_time() {
    let test = common::setup().await;
    let store = &test.store;
    let (user_id, workspace_id, board_id) = a_board(store).await;
    // 341 distinct words of two letters, 1,022 characters: within the analyzer's bound
    // of 1,024.
    let letters = b"abcdefghijklmnopqrstu";
    let words: Vec<String> = letters
        .iter()
        .flat_map(|a| {
            letters
                .iter()
                .map(move |b| format!("{}{}", char::from(*a), char::from(*b)))
        })
        .take(341)
        .collect();
    let typed = words.join(" ");
    assert_eq!(typed.chars().count(), 1_022);
    // Cards written to match it many times over, and a word every card has.
    let body = format!("{} 공통", typed.repeat(8));
    for n in 0..60 {
        insert_card_with_files(store, &board_id, &user_id, &format!("카드 {n}"), &body, &[]).await;
    }
    index(store).await;
    for (asked, limit) in [(typed.as_str(), 50), ("공통", 50), ("공통", 1)] {
        // The time the server gives a search (`config::search::SEARCH_TIMEOUT`).
        let found = found_within(store, &workspace_id, asked, limit, Duration::from_secs(3))
            .await
            .expect("answered within three seconds");
        assert_eq!(
            found.len(),
            usize::try_from(limit).expect("a count"),
            "{asked:.20}"
        );
    }
    test.teardown().await;
}

#[tokio::test]
async fn a_file_a_restored_board_shows_is_found_by_its_text_once_the_job_ran() {
    let test = common::setup().await;
    let store = &test.store;
    let (user_id, workspace_id, board_id) = a_board(store).await;
    let org_id = store.tenant().org_id().expect("an organization");
    let file = save_doc_file(
        store,
        &org_id,
        &board_id,
        "back.pdf",
        "restored.pdf",
        ".pdf",
        "복원된 첨부의 본문",
    )
    .await;
    let card = insert_card_with_files(
        store,
        &board_id,
        &user_id,
        "첨부",
        "파일",
        &[&file.stored_name],
    )
    .await;
    index(store).await;
    assert_eq!(
        found_now(store, &workspace_id, "복원 본문").await,
        [card.id.as_str()]
    );

    store
        .delete_container(&board_id, &user_id)
        .await
        .expect("board trashed");
    assert_eq!(
        found_now(store, &workspace_id, "복원 본문").await,
        Vec::<String>::new()
    );
    store
        .undelete_container(&board_id, &user_id)
        .await
        .expect("board restored");
    index(store).await;
    assert_eq!(
        found_now(store, &workspace_id, "복원 본문").await,
        [card.id.as_str()],
        "found by the file it shows, analyzed again"
    );
    test.teardown().await;
}

/// The search ranks at most 400 of what matches, taken in the order the index gives
/// them, and documents so (`searchWorkspaceContent`): of 400 cards that match by their
/// bodies and one written after them, of a greater identifier, that matches by its
/// title, the title is not ranked, though it would come first; of 399 and it, it does.
#[tokio::test]
async fn past_four_hundred_that_match_the_rest_are_not_ranked() {
    let test = common::setup().await;
    let store = &test.store;
    let (user_id, workspace_id, board_id) = a_board(store).await;
    let org_id = store.tenant().org_id().expect("an organization");
    let body = "회의 공통 메모";
    let analysis = fvoci_analyzer::analyze(body);
    let vector = format!(
        "setweight(to_tsvector('simple', '{} {}'), 'B')",
        analysis.best.as_str(),
        analysis.added.as_str()
    );
    store
        .execute_unchecked(&format!(
            // Identifiers below any `new_id()`: before the last card in every order.
            "WITH g AS (SELECT g, ('00000000-0000-7000-8000-' || lpad(g::text, 12, '0'))::uuid \
                        AS id FROM generate_series(1, 400) AS g), \
             made AS (INSERT INTO blocks (id, org_id, container_id, type, title, fields, \
                      body_text, created_by, modified_by, created_at, updated_at) \
                      SELECT id, '{org_id}', '{board_id}', 'card', '카드 ' || g, '{{}}', \
                             '{body}', '{user_id}', '{user_id}', now(), now() FROM g \
                      RETURNING id) \
             INSERT INTO search_blocks (org_id, block_id, title, body, search_vector, \
                                        analyzer_version, updated_at) \
             SELECT '{org_id}', g.id, '카드 ' || g.g, '{body}', {vector}, {VERSION}, now() \
             FROM g JOIN made ON made.id = g.id"
        ))
        .await
        .expect("the 400 cards are seeded");
    let titled =
        insert_card_with_files(store, &board_id, &user_id, "공통 제목", "다른 내용", &[]).await;

    let found = found_now(store, &workspace_id, "공통").await;
    assert_eq!(found.len(), 50, "the most asked for");
    assert!(
        !found.contains(&titled.id),
        "the 401st that matches is not ranked: {found:?}"
    );
    store
        .execute_unchecked(&format!(
            "DELETE FROM blocks WHERE id = (SELECT id FROM blocks WHERE container_id = \
             '{board_id}' AND title = '카드 1')"
        ))
        .await
        .expect("a card of the 400 is deleted");
    let found = found_now(store, &workspace_id, "공통").await;
    assert_eq!(
        found.first(),
        Some(&titled.id),
        "of 400 that match, all are ranked, its title first"
    );
    test.teardown().await;
}

/// A query of marks alone (`...`, `???`) has no trigram: the store looks for it by no
/// letters, and the helper refuses it too, rather than read the whole index.
#[tokio::test]
async fn marks_alone_are_looked_for_by_no_letters() {
    let test = common::setup().await;
    let store = &test.store;
    let (user_id, workspace_id, board_id) = a_board(store).await;
    let card = insert_card_with_files(
        store,
        &board_id,
        &user_id,
        "잠깐...",
        "그래서... 다음은???",
        &[],
    )
    .await;
    for marks in ["...", "???", "a.b.c"] {
        assert_eq!(
            found_now(store, &workspace_id, marks).await,
            Vec::<String>::new(),
            "{marks}"
        );
    }
    let by_the_helper = async |text: &str| {
        store
            .count_rows(&format!(
                "workspace_search_trgm('{workspace_id}'::uuid, NULL, ARRAY['card'], true, \
                 '{text}', 20)"
            ))
            .await
            .expect("the helper answers")
    };
    assert_eq!(
        by_the_helper("다음은").await,
        1,
        "by its letters: {}",
        card.id
    );
    assert_eq!(by_the_helper("...").await, 0, "every card holds `...`");
    assert_eq!(by_the_helper("???").await, 0);
    test.teardown().await;
}

/// Of `table`, the rows read by every scan of it and of its indexes so far, as the
/// statistics of `store`'s one connection have them, flushed.
async fn tuples_read(store: &Store, table: &str) -> i64 {
    store
        .execute_unchecked("SELECT pg_stat_force_next_flush()")
        .await
        .expect("flushed");
    let read = store
        .texts_unchecked(&format!(
            "SELECT (COALESCE((SELECT sum(idx_tup_read) FROM pg_stat_user_indexes \
             WHERE relname = '{table}'), 0) + COALESCE((SELECT sum(seq_tup_read) \
             FROM pg_stat_user_tables WHERE relname = '{table}'), 0))::text"
        ))
        .await
        .expect("the statistics");
    read[0].parse().expect("a number")
}

#[tokio::test]
async fn what_the_job_is_still_to_analyze_is_read_an_entry_a_group_not_a_row() {
    let test = common::setup().await;
    let store = &test.store;
    let (user_id, _, board_id) = a_board(store).await;
    let org_id = store.tenant().org_id().expect("an organization");
    // 600 rows an older analyzer made, of one organization.
    store
        .execute_unchecked(&format!(
            "WITH g AS (SELECT g, gen_random_uuid() AS id FROM generate_series(1, 600) AS g), \
             made AS (INSERT INTO blocks (id, org_id, container_id, type, title, fields, \
                      body_text, created_by, modified_by, created_at, updated_at) \
                      SELECT id, '{org_id}', '{board_id}', 'card', '카드 ' || g, '{{}}', \
                             '', '{user_id}', '{user_id}', now(), now() FROM g \
                      RETURNING id) \
             INSERT INTO search_blocks (org_id, block_id, title, body, search_vector, \
                                        analyzer_version, updated_at) \
             SELECT '{org_id}', id, '', '', ''::tsvector, 0, now() FROM made"
        ))
        .await
        .expect("the stale rows are seeded");
    // Its statistics, as autovacuum keeps them: all of it is stale after a new analyzer.
    common::execute_raw(
        &test.administrator_database_connection(),
        "ANALYZE search_blocks",
    )
    .await;
    let alone = Store::open_with_max_connections(&test.database_connection(), 1)
        .await
        .expect("one connection");
    let before = tuples_read(&alone, "search_blocks").await;
    let groups = alone
        .system()
        .stale_search_groups()
        .await
        .expect("the groups");
    let read = tuples_read(&alone, "search_blocks").await - before;
    alone.close().await;

    let found: Vec<(String, i32)> = groups
        .iter()
        .map(|group| (group.org_id.clone(), group.version))
        .collect();
    assert_eq!(found, [(org_id, 0)], "one group, of the one organization");
    assert!(read < 60, "{read} rows read of 600 stale, for one group");
    test.teardown().await;
}

/// What the index holds of the cards of `board_id`, by their titles: the text, the vector
/// and the version of each, and its organization.
async fn indexed_of(store: &Store, board_id: &str) -> Vec<String> {
    store
        .system()
        .texts_unchecked(&format!(
            "SELECT concat_ws('|', t.title, md5(t.body), length(t.body), md5(t.search_vector::text), \
             length(t.search_vector), t.analyzer_version, t.org_id) FROM search_blocks AS t \
             JOIN blocks AS b ON b.id = t.block_id WHERE b.container_id = '{board_id}' ORDER BY 1"
        ))
        .await
        .expect("the rows are read")
}

/// Cards stored all at once are indexed in a few statements, and as each is that is stored
/// after the other in one transaction: the same of them analyzed at once, in their order,
/// while there is room, the rest left to the job, over the bytes and the rows one statement
/// writes too.
#[tokio::test]
async fn cards_stored_all_at_once_are_indexed_as_each_is() {
    let test = common::setup().await;
    let store = &test.store;
    let (user_id, workspace_id, each) = a_board(store).await;
    let all = common::create_test_boards(store, &workspace_id, &user_id, 1)
        .await
        .remove(0);
    let word = "환불규정 ";
    let of_bytes = |bytes: usize| word.repeat(bytes / word.len());
    let mut texts = vec![
        ("01 안에".to_owned(), of_bytes(20_000)),
        ("02 넘어".to_owned(), of_bytes(20_000)),
        ("03 남은 곳에".to_owned(), of_bytes(6_000)),
        ("04 빈 카드".to_owned(), String::new()),
    ];
    // Past the bytes of one statement, then past its rows.
    texts.extend((0..20).map(|n| (format!("05 긴 {n:02}"), of_bytes(70_000))));
    texts.extend((0..600).map(|n| (format!("06 짧은 {n:03}"), format!("{n}번째 결제"))));
    let cards = |board_id: &str| -> Vec<Block> {
        let card = |(title, body): &(String, String)| Block {
            id: new_id(),
            container_id: board_id.to_owned(),
            block_type: BlockType::Card,
            title: title.clone(),
            body: (!body.is_empty()).then(|| plain_body(body)),
            ..Block::default()
        };
        texts.iter().map(card).collect()
    };
    store
        .insert_blocks(&mut cards(&each), &user_id)
        .await
        .expect("stored one by one");
    let plan = CardsPlan {
        card_properties: all.card_properties.clone(),
        added_property_ids: Vec::new(),
        cards: cards(&all.id),
        warnings: SpreadsheetWarnings::new(),
    };
    let stored = store
        .append_planned_cards(&all.id, &all.card_properties, plan, &user_id)
        .await
        .expect("the write answers");
    assert!(matches!(stored, PlannedAppend::Stored(_)), "{stored:?}");

    let indexed = indexed_of(store, &all.id).await;
    assert_eq!(indexed.len(), texts.len());
    assert_eq!(indexed, indexed_of(store, &each).await);
    let versions: Vec<&str> = indexed
        .iter()
        .take(4)
        .filter_map(|row| row.rsplit('|').nth(1))
        .collect();
    let now = VERSION.to_string();
    assert_eq!(versions, [now.as_str(), "0", &now, &now]);
    index(store).await;
    assert_eq!(
        indexed_of(store, &all.id).await,
        indexed_of(store, &each).await
    );
    test.teardown().await;
}

/// A handle of every organization indexes each block in its board's; and a row left to the
/// job keeps the vector it had, whose words are found until the job makes its own.
#[tokio::test]
async fn a_block_is_indexed_in_its_own_organization_and_found_by_what_it_said_until_the_job() {
    let test = common::setup().await;
    let store = &test.store;
    let (user_id, workspace_id, board_id) = a_board(store).await;
    let (other_org, _) = common::organization(store, "other").await;
    let other = store.for_org(&other_org).expect("an identifier");
    let other_workspace = common::workspace(&other).await;
    let other_board = common::create_test_boards(&other, &other_workspace, &user_id, 1)
        .await
        .remove(0);
    let card = insert_card_with_files(store, &board_id, &user_id, "약관", "초안", &[]).await;
    let theirs =
        insert_card_with_files(&other, &other_board.id, &user_id, "약관", "초안", &[]).await;
    // As the server writes the body of a document being edited: whatever organization it is of.
    let system = store.system();
    let says = async |id: &str, text: &str| {
        let body = Some(plain_body(text));
        let digest = fvoci_store::body_digest(body.as_ref());
        let read_at = system.get_block(id).await.expect("read").updated_at;
        let as_read = crate::body_docs::as_read(&system, id).await;
        let written = Projection::Written { body, read_at };
        system
            .project_body(id, written, as_read.log_end, &digest, &user_id, as_read)
            .await
            .expect("written");
    };
    for (store, card) in [(store, &card), (&other, &theirs)] {
        let digest = fvoci_store::body_digest(card.body.as_ref());
        store
            .create_body_doc(&card.id, b"a document", &digest)
            .await
            .expect("opened");
    }
    for (card, board, org) in [
        (&card, &board_id, &test.org_id),
        (&theirs, &other_board.id, &other_org),
    ] {
        says(&card.id, "환불").await;
        let indexed = indexed_of(store, board).await;
        assert!(
            indexed.len() == 1 && indexed[0].ends_with(org.as_str()),
            "{indexed:?}"
        );
    }

    says(&card.id, &"결제 ".repeat(6_000)).await;
    let finds = async |typed: &str| !found_now(store, &workspace_id, typed).await.is_empty();
    assert_eq!(rows_of(store, &card.id).await, ["0"]);
    assert!(finds("환불").await, "by what it said");
    index(store).await;
    assert!(!finds("환불").await, "it says so no more");
    assert!(finds("결제").await);
    test.teardown().await;
}

/// The version of the row of a block.
async fn rows_of(store: &Store, block_id: &str) -> Vec<String> {
    store
        .system()
        .texts_unchecked(&format!(
            "SELECT analyzer_version::text FROM search_blocks WHERE block_id = '{block_id}'"
        ))
        .await
        .expect("the row is read")
}
