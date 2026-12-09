//! The index of the workspace search in PostgreSQL (`search_blocks`, the files'
//! vectors): a card is found as soon as it is written and not once it went, and again
//! when it comes back; what a transaction leaves to the index job, and what an older
//! analyzer made, is found once the job ran; a file is found by its text, by a part of
//! its name and by a typo in it; a query at the analyzer's bound, and a word in every
//! card, are answered within the search's time.

use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use fvoci_store::{Store, TextFound, TextSearch};

use crate::attachment_search::{index, insert_card_with_files, save_doc_file};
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
    let query = fvoci_analyzer::analyze_query(typed);
    let begun = AtomicBool::new(false);
    let search = TextSearch {
        workspace_id,
        containers: None,
        kind: None,
        query: query.as_ref(),
        typed,
        begun: &begun,
    };
    match store
        .search_text(&search, limit, Instant::now() + time)
        .await
        .expect("the search runs")
    {
        TextFound::Ids(ids) => Some(ids),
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
        let started = Instant::now();
        let found = found_within(store, &workspace_id, asked, limit, Duration::from_secs(5))
            .await
            .expect("answered within five seconds");
        assert_eq!(
            found.len(),
            usize::try_from(limit).expect("a count"),
            "{asked:.20}"
        );
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "{:?}",
            started.elapsed()
        );
    }
    test.teardown().await;
}
