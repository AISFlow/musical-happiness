//! The searches by vectors: an organization of five chunks, or a workspace of five
//! beside one of ten thousand, gets its full top-k at k = 10 and k = 50 and nothing of
//! the other; a page of a file in the trash is no hit, and is once the file is back; and
//! a member's own papers are never another member's nearest pages, nor among the papers
//! like one, nor give the vector those are found by.

use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use fvoci_model::paper::PaperScope;
use fvoci_store::Store;
use fvoci_store::TextSearch;
use fvoci_store::dav::{DavRestoreOutcome, DavTrashTarget};
use fvoci_store::embeddings::{EmbeddingSource, VectorFound, VectorQuery};
use fvoci_store::paper::{PaperSearchInput, prepare_pages_for_storage};

use super::{activate, embed, model, take_all, vector};
use crate::attachment_search::insert_card_with_files;
use crate::common::{self, TestStore};
use crate::paper_rag::{FREE, upload_dav_file};

/// The blocks of `workspace_id` nearest the vector of `seed`, at most `k`, and how long
/// the search took.
async fn nearest(store: &Store, workspace_id: &str, seed: u64, k: i64) -> (Vec<String>, Duration) {
    let begun = AtomicBool::new(false);
    let search = TextSearch {
        workspace_id,
        containers: None,
        kind: None,
        own: true,
        query: None,
        typed: "",
        begun: &begun,
    };
    let active = model("BAAI/bge-m3");
    let embedding = vector(seed);
    let query = VectorQuery {
        model: &active,
        embedding: &embedding,
    };
    let started = Instant::now();
    let found = store
        .nearest_blocks(&search, query, k, Instant::now() + Duration::from_secs(10))
        .await
        .expect("the search runs");
    let VectorFound::Found(ids) = found else {
        panic!("answered in its time");
    };
    (ids, started.elapsed())
}

/// `count` cards of one chunk each on a new board of `workspace_id`, embedded.
async fn five_cards(store: &Store, org_id: &str, workspace_id: &str, user_id: &str) -> Vec<String> {
    common::works_in(store, workspace_id, user_id).await;
    let board = common::create_test_boards(store, workspace_id, user_id, 1)
        .await
        .remove(0);
    let mut ids = Vec::new();
    for at in 0..5 {
        let card = insert_card_with_files(
            store,
            &board.id,
            user_id,
            &format!("작은 {at}"),
            "본문",
            &[],
        )
        .await;
        ids.push(card.id);
    }
    let active = model("BAAI/bge-m3");
    for (at, job) in take_all(store, org_id).await.iter().enumerate() {
        if matches!(&job.source, EmbeddingSource::Block(id) if ids.contains(id)) {
            embed(
                store,
                org_id,
                job,
                &active,
                &[100 + u64::try_from(at).expect("small")],
            )
            .await;
        }
    }
    ids.sort();
    ids
}

/// 160 cards on a board of `workspace_id` with 10,000 chunks between them, written past
/// the store: random unit vectors of the active model, the HNSW index built over them.
async fn ten_thousand_chunks(test: &TestStore, store: &Store, org_id: &str, workspace_id: &str) {
    let user_id = common::user(store, "many").await;
    common::works_in(store, workspace_id, &user_id).await;
    let board = common::create_test_boards(store, workspace_id, &user_id, 1)
        .await
        .remove(0);
    for at in 0..160 {
        insert_card_with_files(store, &board.id, &user_id, &format!("큰 {at}"), "본문", &[]).await;
    }
    common::execute_raw(
        &test.owner_database_connection(),
        &format!(
            "DELETE FROM embedding_jobs WHERE org_id = '{org_id}'; \
             SELECT setseed(0.26); \
             INSERT INTO block_vectors (org_id, block_id, chunk, provider, model, dimensions, embedding) \
             SELECT s.org_id, s.block_id, g, 'hosted', 'BAAI/bge-m3', 1024, \
               l2_normalize(ARRAY(SELECT random() - 0.5 FROM generate_series(1, 1024) \
                 WHERE g >= 0)::halfvec(1024)) \
             FROM search_blocks AS s JOIN blocks AS b ON b.org_id = s.org_id AND b.id = s.block_id \
             CROSS JOIN generate_series(0, 63) AS g \
             WHERE s.org_id = '{org_id}' AND b.container_id = '{}' LIMIT 10000; \
             ANALYZE block_vectors",
            board.id
        ),
    )
    .await;
}

#[tokio::test]
async fn five_chunks_get_their_full_top_k_beside_ten_thousand_and_nothing_of_them() {
    let test = common::setup().await;
    let active = model("BAAI/bge-m3");
    let (big_org, big_workspace) = common::organization(&test, "big").await;
    let big = test.for_org(&big_org).expect("an identifier");
    activate(&test, &test.org_id, &active).await;
    activate(&big, &big_org, &active).await;
    ten_thousand_chunks(&test, &big, &big_org, &big_workspace).await;
    assert_eq!(super::rows(&test, "block_vectors").await, 10_000);

    let small_user = common::user(&test, "small").await;
    let small = five_cards(&test, &test.org_id, &test.workspace_id, &small_user).await;
    // A second workspace of the big organization, of five chunks too.
    let beside = common::workspace(&big).await;
    let beside_user = common::user(&big, "beside").await;
    let beside_cards = five_cards(&big, &big_org, &beside, &beside_user).await;

    for k in [10, 50] {
        for (store, workspace_id, cards, label) in [
            (
                &test.store,
                &test.workspace_id,
                &small,
                "an organization of five",
            ),
            (
                &big,
                &beside,
                &beside_cards,
                "a workspace of five beside 10,000",
            ),
        ] {
            let (mut ids, took) = nearest(store, workspace_id, 7, k).await;
            ids.sort();
            assert_eq!(
                &ids, cards,
                "{label}: every one of its five, and none other, at k={k}"
            );
            eprintln!(
                "nearest_blocks {label} k={k}: {} hits in {took:?}",
                ids.len()
            );
        }
        let (ids, took) = nearest(&big, &big_workspace, 7, k).await;
        assert_eq!(
            ids.len(),
            usize::try_from(k).expect("small"),
            "the big workspace fills k={k}"
        );
        assert!(
            ids.iter().all(|id| !beside_cards.contains(id)),
            "of its own workspace alone"
        );
        eprintln!(
            "nearest_blocks 10,000 chunks k={k}: {} hits in {took:?}",
            ids.len()
        );
    }
    test.teardown().await;
}

/// A file of the library in `parent_id` with one page of `text`, its page embedded by
/// the vector of `seed`.
async fn a_paper(
    test: &TestStore,
    parent_id: &str,
    name: &str,
    user_id: &str,
    seed: u64,
) -> String {
    let tag = u8::try_from(seed % 200).expect("small");
    let file = upload_dav_file(test, parent_id, name, user_id, tag).await;
    let pages = prepare_pages_for_storage(&[(1, format!("{name} 본문"))]);
    let replaced = test
        .replace_library_pages(&file.id, &file.etag, &pages)
        .await;
    assert!(
        replaced.expect("pages"),
        "the pages are of the file as uploaded"
    );
    let active = model("BAAI/bge-m3");
    for job in take_all(test, &test.org_id).await {
        if matches!(&job.source, EmbeddingSource::Page { dav_node_id, .. } if *dav_node_id == file.id)
        {
            embed(test, &test.org_id, &job, &active, &[seed, seed + 1]).await;
        }
    }
    file.id
}

/// The files of the pages nearest the vector of `seed` that `caller_id` reads.
async fn nearest_papers(test: &TestStore, caller_id: &str, seed: u64) -> Vec<String> {
    let active = model("BAAI/bge-m3");
    let embedding = vector(seed);
    let input = PaperSearchInput {
        caller_id,
        workspace_id: &test.workspace_id,
        query: "",
        scope: PaperScope::All,
        limit: 10,
        by: Instant::now() + Duration::from_secs(10),
    };
    let query = VectorQuery {
        model: &active,
        embedding: &embedding,
    };
    let pages = test
        .nearest_pages(&input, query)
        .await
        .expect("searched")
        .expect("in time");
    pages
        .into_iter()
        .filter_map(|page| page.dav_node_id)
        .collect()
}

/// The files of the papers like `dav_node_id` for `caller_id`.
async fn like(test: &TestStore, caller_id: &str, dav_node_id: &str) -> Vec<String> {
    let found = test
        .similar_papers(
            caller_id,
            &test.workspace_id,
            dav_node_id,
            &model("BAAI/bge-m3"),
            5,
            Instant::now() + Duration::from_secs(10),
        )
        .await
        .expect("asked")
        .expect("in time");
    found
        .into_iter()
        .filter_map(|page| page.dav_node_id)
        .collect()
}

#[tokio::test]
async fn a_page_of_a_file_in_the_trash_is_no_hit_and_is_once_it_is_back() {
    let test = common::setup().await;
    let alice = common::user(&test, "alice").await;
    common::works_in(&test, &test.workspace_id, &alice).await;
    activate(&test, &test.org_id, &model("BAAI/bge-m3")).await;
    let root = test.ensure_personal_root(&alice).await.expect("a root");
    let file = a_paper(&test, &root.id, "trashed.pdf", &alice, 11).await;
    assert_eq!(
        nearest_papers(&test, &alice, 11).await,
        std::slice::from_ref(&file)
    );

    test.delete_dav_node(&file, &alice, &FREE)
        .await
        .expect("trashed");
    assert!(
        nearest_papers(&test, &alice, 11).await.is_empty(),
        "no hit in the trash"
    );
    let restored = test
        .restore_deleted_dav_node(DavTrashTarget::Personal(&alice), &file)
        .await;
    assert!(
        matches!(restored, Ok(DavRestoreOutcome::Restored(_))),
        "{restored:?}"
    );
    assert_eq!(
        nearest_papers(&test, &alice, 11).await,
        [file],
        "a hit once back"
    );
    test.teardown().await;
}

#[tokio::test]
async fn a_members_own_papers_are_never_anothers_nearest_nor_like_one() {
    let test = common::setup().await;
    let (alice, bob) = (
        common::user(&test, "alice").await,
        common::user(&test, "bob").await,
    );
    for user in [&alice, &bob] {
        common::works_in(&test, &test.workspace_id, user).await;
    }
    activate(&test, &test.org_id, &model("BAAI/bge-m3")).await;
    let alices = test.ensure_personal_root(&alice).await.expect("a root");
    let shared = test
        .ensure_workspace_root(&test.workspace_id, &alice)
        .await
        .expect("a root");
    let private = a_paper(&test, &alices.id, "private.pdf", &alice, 21).await;
    let first = a_paper(&test, &shared.id, "shared-1.pdf", &alice, 31).await;
    let second = a_paper(&test, &shared.id, "shared-2.pdf", &alice, 41).await;

    assert!(
        nearest_papers(&test, &alice, 21).await.contains(&private),
        "her own"
    );
    let bobs = nearest_papers(&test, &bob, 21).await;
    assert!(!bobs.contains(&private), "never Bob's nearest: {bobs:?}");
    assert_eq!(bobs.len(), 2, "the two shared: {bobs:?}");

    let mut bobs_like = like(&test, &bob, &first).await;
    bobs_like.sort();
    assert_eq!(
        bobs_like,
        std::slice::from_ref(&second),
        "the other shared alone, never itself"
    );
    assert!(
        like(&test, &alice, &first).await.contains(&private),
        "Alice's like are hers too"
    );
    assert!(
        like(&test, &bob, &private).await.is_empty(),
        "a paper Bob does not read gives him nothing"
    );
    test.teardown().await;
}
