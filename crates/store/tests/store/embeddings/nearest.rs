//! The searches by vectors: an organization of five chunks, or a workspace of five
//! beside one of ten thousand, gets its full top-k at k = 10 and k = 50 and nothing of
//! the other; a page of a file in the trash is no hit, and is once the file is back; and
//! a member's own papers are never another member's nearest pages, nor among the papers
//! like one, nor give the vector those are found by; and a page replaced at its key while
//! its vectors are made is owed anew, its text before never written over it. A long card
//! or a file shown many times fills no list of blocks, nor a long PDF or copies of the
//! paper the list of papers like one.

use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use fvoci_model::paper::PaperScope;
use fvoci_store::Store;
use fvoci_store::TextSearch;
use fvoci_store::dav::{CopyDavParams, CopyMoveOutcome, DavRestoreOutcome, DavTrashTarget};
use fvoci_store::embeddings::{EmbeddingSource, VectorFound, VectorQuery};
use fvoci_store::paper::{PaperSearchInput, prepare_pages_for_storage};
use sqlx::Row as _;

use fvoci_store::embeddings::{TakenJob, Written};

use super::{activate, embed, model, take_all, vector};
use crate::attachment_search::{insert_card_with_files, save_doc_file};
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

/// The job of the first page of `dav_node_id`, taken.
async fn page_job(test: &TestStore, dav_node_id: &str) -> TakenJob {
    take_all(test, &test.org_id)
        .await
        .into_iter()
        .find(|job| matches!(&job.source, EmbeddingSource::Page { dav_node_id: of, .. } if of == dav_node_id))
        .expect("the page is owed")
}

#[tokio::test]
async fn a_page_replaced_at_its_key_while_it_is_embedded_is_owed_anew_and_never_written_over() {
    let test = common::setup().await;
    let alice = common::user(&test, "alice").await;
    common::works_in(&test, &test.workspace_id, &alice).await;
    let active = model("BAAI/bge-m3");
    activate(&test, &test.org_id, &active).await;
    let root = test.ensure_personal_root(&alice).await.expect("a root");
    let file = upload_dav_file(&test, &root.id, "replaced.pdf", &alice, 21).await;
    let read = |text: &str| prepare_pages_for_storage(&[(1, text.to_owned())]);
    let first = test
        .replace_library_pages(&file.id, &file.etag, &read("첫 판의 본문"))
        .await;
    assert!(first.expect("pages"), "first read");
    let taken = page_job(&test, &file.id).await;
    // Read again while the page's vectors are made: its pages are deleted and written
    // again, at the same keys.
    let again = test
        .replace_library_pages(&file.id, &file.etag, &read("둘째 판의 본문"))
        .await;
    assert!(again.expect("pages"), "read again");
    assert_eq!(
        embed(&test, &test.org_id, &taken, &active, &[5]).await,
        Written::Stale,
        "the vectors of the text before are never written"
    );
    let owed = page_job(&test, &file.id).await;
    assert_eq!(
        owed.text, "둘째 판의 본문",
        "and the page is owed as it is now"
    );
    assert_eq!(
        embed(&test, &test.org_id, &owed, &active, &[6]).await,
        Written::Written
    );
    test.teardown().await;
}

/// Embeds each job `org_id` owes with the seeds `seeds_of` gives it, until none is owed:
/// one of none is left taken.
async fn embed_each(
    store: &Store,
    org_id: &str,
    seeds_of: impl Fn(&EmbeddingSource) -> Option<Vec<u64>>,
) {
    let active = model("BAAI/bge-m3");
    loop {
        let jobs = take_all(store, org_id).await;
        if jobs.is_empty() {
            return;
        }
        for job in &jobs {
            if let Some(seeds) = seeds_of(&job.source) {
                embed(store, org_id, job, &active, &seeds).await;
            }
        }
    }
}

#[tokio::test]
async fn a_long_card_or_a_file_shown_fills_no_list_of_the_nearest_blocks() {
    let test = common::setup().await;
    let user_id = common::user(&test, "writer").await;
    common::works_in(&test, &test.workspace_id, &user_id).await;
    activate(&test, &test.org_id, &model("BAAI/bge-m3")).await;
    let board = common::create_test_boards(&test, &test.workspace_id, &user_id, 1)
        .await
        .remove(0);
    let shown = save_doc_file(
        &test,
        &test.org_id,
        &board.id,
        "long.pdf",
        "긴 보고서.pdf",
        ".pdf",
        "보고서",
    )
    .await;
    let card = async |title: &str, files: &[&str]| {
        insert_card_with_files(&test, &board.id, &user_id, title, "본문", files)
            .await
            .id
    };
    let long = card("긴 카드", &[]).await;
    let showing = card("보여 주는 카드", &[&shown.stored_name]).await;
    let mut short = Vec::new();
    for at in 0..4 {
        short.push(card(&format!("짧은 {at}"), &[]).await);
    }
    // Twenty chunks of the long card and of the file, all nearer the query than any
    // short card.
    embed_each(&test, &test.org_id, |source| match source {
        EmbeddingSource::Block(id) if *id == long => Some(vec![7; 20]),
        EmbeddingSource::File(id) if *id == shown.id => Some(vec![7; 20]),
        EmbeddingSource::Block(id) => short
            .iter()
            .position(|of| of == id)
            .map(|at| vec![50 + u64::try_from(at).expect("small")]),
        _ => None,
    })
    .await;

    let (found, _) = nearest(&test, &test.workspace_id, 7, 5).await;
    assert_eq!(
        found.len(),
        5,
        "five blocks, not the two long ones alone: {found:?}"
    );
    assert!(
        found.contains(&long) && found.contains(&showing),
        "{found:?}"
    );
    assert_eq!(
        found.iter().filter(|id| short.contains(id)).count(),
        3,
        "and the short cards after them"
    );
    test.teardown().await;
}

#[tokio::test]
async fn a_long_pdf_or_copies_of_the_paper_fill_no_list_of_the_papers_like_it() {
    let test = common::setup().await;
    let alice = common::user(&test, "alice").await;
    common::works_in(&test, &test.workspace_id, &alice).await;
    activate(&test, &test.org_id, &model("BAAI/bge-m3")).await;
    let root = test.ensure_personal_root(&alice).await.expect("a root");
    let paper = a_paper(&test, &root.id, "paper.pdf", &alice, 31).await;
    let pages = |count| {
        let texts: Vec<_> = (1..=count)
            .map(|page| (page, format!("{page}쪽")))
            .collect();
        prepare_pages_for_storage(&texts)
    };
    // Three copies of the paper, of its blob and its vectors, nearer than any other.
    let mut copies = Vec::new();
    for at in 0..3 {
        let name = format!("copy {at}.pdf");
        let outcome = test
            .copy_dav_subtree(CopyDavParams {
                source_id: &paper,
                dest_parent_id: &root.id,
                dest_name: &name,
                actor_id: &alice,
                depth_zero: false,
                overwrite: false,
                storage_cap: i64::MAX,
                guard: FREE,
            })
            .await
            .expect("copied");
        let CopyMoveOutcome::Done { node, .. } = outcome else {
            panic!("a copy: {outcome:?}");
        };
        let read = test
            .replace_library_pages(&node.id, &node.etag, &pages(60))
            .await;
        assert!(read.expect("pages"), "read");
        copies.push(node.id);
    }
    // A long PDF, each of its 170 pages nearer than any other paper.
    let long = upload_dav_file(&test, &root.id, "long.pdf", &alice, 77).await;
    let read = test
        .replace_library_pages(&long.id, &long.etag, &pages(170))
        .await;
    assert!(read.expect("pages"), "read");
    embed_each(&test, &test.org_id, |source| match source {
        EmbeddingSource::Page { dav_node_id, .. } if copies.contains(dav_node_id) => {
            Some(vec![31, 32])
        }
        EmbeddingSource::Page { dav_node_id, .. } if *dav_node_id == long.id => Some(vec![31]),
        _ => None,
    })
    .await;
    let mut others = Vec::new();
    for at in 0..5 {
        let name = format!("other {at}.pdf");
        others.push(a_paper(&test, &root.id, &name, &alice, 90 + 2 * at).await);
    }

    let found = like(&test, &alice, &paper).await;
    assert_eq!(found.len(), 5, "five papers: {found:?}");
    assert_eq!(found[0], long.id, "the long PDF once, the likest");
    assert!(
        found[1..].iter().all(|id| others.contains(id)),
        "then the others, never the paper or a copy of it: {found:?}"
    );
    test.teardown().await;
}

async fn upsert_shared_item(
    test: &TestStore,
    owner: &str,
    key: &str,
    title: &str,
    dav_node_id: &str,
) {
    use fvoci_model::dav::library_item::{
        LibraryVisibility, UpsertLibraryItem, ZoteroItemKey, ZoteroLibraryId,
    };
    test.upsert_library_item(&UpsertLibraryItem {
        owner_id: owner.to_owned(),
        library_id: ZoteroLibraryId::User(1),
        item_key: ZoteroItemKey::parse(key).expect("key"),
        visibility: LibraryVisibility::Workspace(test.workspace_id.clone()),
        title: Some(title.to_owned()),
        authors: None,
        year: Some(2026),
        doi: None,
        venue: None,
        citekey: None,
        dav_node_id: Some(dav_node_id.to_owned()),
    })
    .await
    .expect("upsert item");
}

#[tokio::test]
async fn paper_search_pages_nearest_filters_library_items_by_scope_and_dedups_similar_items() {
    let test = common::setup().await;
    let alice = common::user(&test, "alice").await;
    let bob = common::user(&test, "bob").await;
    common::works_in(&test, &test.workspace_id, &alice).await;
    common::works_in(&test, &test.workspace_id, &bob).await;
    let active = model("BAAI/bge-m3");
    activate(&test, &test.org_id, &active).await;
    let shared = test
        .ensure_workspace_root(&test.workspace_id, &alice)
        .await
        .expect("shared root");
    let seed_paper = a_paper(&test, &shared.id, "seed.pdf", &alice, 31).await;
    let multi_paper = a_paper(&test, &shared.id, "multi.pdf", &alice, 31).await;
    for i in 0..4 {
        a_paper(
            &test,
            &shared.id,
            &format!("other-{i}.pdf"),
            &alice,
            40 + i * 2,
        )
        .await;
    }
    upsert_shared_item(&test, &alice, "ALICE001", "Alice's item", &multi_paper).await;
    upsert_shared_item(&test, &bob, "BOB00001", "Bob's item", &multi_paper).await;

    let embedding = vector(31);
    let input = PaperSearchInput {
        caller_id: &bob,
        workspace_id: &test.workspace_id,
        query: "",
        scope: PaperScope::Mine,
        limit: 10,
        by: Instant::now() + Duration::from_secs(10),
    };
    let mine_hits = test
        .nearest_pages(
            &input,
            VectorQuery {
                model: &active,
                embedding: &embedding,
            },
        )
        .await
        .expect("search")
        .expect("in time");
    assert!(
        mine_hits
            .iter()
            .all(|h| h.item_key.as_deref() != Some("ALICE001")),
        "scope=mine must never leak Alice's library_item to Bob: {mine_hits:?}"
    );
    assert!(
        mine_hits
            .iter()
            .any(|h| h.item_key.as_deref() == Some("BOB00001")),
        "Bob's own item must be returned: {mine_hits:?}"
    );

    let sim = test
        .similar_papers(
            &bob,
            &test.workspace_id,
            &seed_paper,
            &active,
            5,
            Instant::now() + Duration::from_secs(10),
        )
        .await
        .expect("similar")
        .expect("in time");
    let sim_nodes: Vec<_> = sim.iter().filter_map(|h| h.dav_node_id.clone()).collect();
    assert_eq!(
        sim_nodes.len(),
        5,
        "all 5 distinct similar papers must appear: {sim_nodes:?}"
    );
    assert_eq!(
        sim_nodes.iter().filter(|id| *id == &multi_paper).count(),
        1,
        "multi-item paper must not occupy two similar-paper slots: {sim_nodes:?}"
    );
    test.teardown().await;
}

#[tokio::test]
async fn a_block_showing_several_long_files_never_crowds_out_another_block() {
    let test = common::setup().await;
    let user_id = common::user(&test, "writer").await;
    common::works_in(&test, &test.workspace_id, &user_id).await;
    let active = model("BAAI/bge-m3");
    activate(&test, &test.org_id, &active).await;
    let board = common::create_test_boards(&test, &test.workspace_id, &user_id, 1)
        .await
        .remove(0);

    // Block A shows 3 files, each with 32 chunks = 96 file_vectors (exceeds 32 * limit=2 = 64!).
    let mut a_files = Vec::new();
    let mut a_names = Vec::new();
    for i in 0..3 {
        let f = save_doc_file(
            &test,
            &test.org_id,
            &board.id,
            &format!("f{i}.pdf"),
            &format!("파일 {i}.pdf"),
            ".pdf",
            "내용",
        )
        .await;
        a_names.push(f.stored_name.clone());
        a_files.push(f.id);
    }
    let a_refs: Vec<&str> = a_names.iter().map(String::as_str).collect();
    let block_a = insert_card_with_files(&test, &board.id, &user_id, "카드 A", "본문", &a_refs)
        .await
        .id;

    let b_file = save_doc_file(
        &test,
        &test.org_id,
        &board.id,
        "b.pdf",
        "비.pdf",
        ".pdf",
        "내용",
    )
    .await;
    let block_b = insert_card_with_files(
        &test,
        &board.id,
        &user_id,
        "카드 B",
        "본문",
        &[&b_file.stored_name],
    )
    .await
    .id;

    embed_each(&test, &test.org_id, |source| match source {
        EmbeddingSource::File(id) if a_files.contains(id) => Some(vec![7; 32]),
        EmbeddingSource::File(id) if *id == b_file.id => Some(vec![99]),
        _ => None,
    })
    .await;

    // File-only search (own = false) with limit = 2: must return both block_a and block_b.
    let begun = AtomicBool::new(false);
    let search = TextSearch {
        workspace_id: &test.workspace_id,
        containers: None,
        kind: None,
        own: false,
        query: None,
        typed: "",
        begun: &begun,
    };
    let embedding = vector(7);
    let VectorFound::Found(found) = test
        .nearest_blocks(
            &search,
            VectorQuery {
                model: &active,
                embedding: &embedding,
            },
            2,
            Instant::now() + Duration::from_secs(10),
        )
        .await
        .expect("search")
    else {
        panic!("in time");
    };
    assert_eq!(
        found,
        vec![block_a, block_b],
        "3 attached files on one block must not crowd out block B"
    );
    test.teardown().await;
}

#[tokio::test]
async fn paper_search_similar_skips_when_mean_vector_is_zero() {
    let test = common::setup().await;
    let alice = common::user(&test, "alice").await;
    common::works_in(&test, &test.workspace_id, &alice).await;
    let active = model("BAAI/bge-m3");
    activate(&test, &test.org_id, &active).await;
    let root = test.ensure_personal_root(&alice).await.expect("root");

    let zero_seed = upload_dav_file(&test, &root.id, "opposite.pdf", &alice, 55).await;
    let pages = prepare_pages_for_storage(&[(1, "page 1".to_owned()), (2, "page 2".to_owned())]);
    assert!(
        test.replace_library_pages(&zero_seed.id, &zero_seed.etag, &pages)
            .await
            .expect("pages")
    );
    let _other = a_paper(&test, &root.id, "other.pdf", &alice, 12).await;

    // Two exact opposite unit vectors -> average is the zero vector!
    let mut pos = vec![0.0_f32; 1024];
    pos[0] = 1.0;
    let mut neg = vec![0.0_f32; 1024];
    neg[0] = -1.0;
    let v_pos = fvoci_model::search::embedding::Embedding::parse(&pos).expect("pos");
    let v_neg = fvoci_model::search::embedding::Embedding::parse(&neg).expect("neg");

    let rev = test.org_embeddings().await.expect("read").revision;
    for job in take_all(&test, &test.org_id).await {
        if let EmbeddingSource::Page {
            dav_node_id,
            page_number,
        } = &job.source
            && *dav_node_id == zero_seed.id
        {
            let v = if *page_number == 1 { &v_pos } else { &v_neg };
            test.system()
                .write_embeddings(&test.org_id, &job, &active, rev, std::slice::from_ref(v))
                .await
                .expect("write");
        }
    }

    let found = like(&test, &alice, &zero_seed.id).await;
    assert!(
        found.is_empty(),
        "a seed whose page vectors average to zero must return no similar papers: {found:?}"
    );
    test.teardown().await;
}

#[tokio::test]
async fn five_chunks_get_their_full_top_k_past_the_20000_scan_cap() {
    let test = common::setup().await;
    let active = model("BAAI/bge-m3");
    let (big_org, big_workspace) = common::organization(&test, "big25k").await;
    let big = test.for_org(&big_org).expect("id");
    activate(&test, &test.org_id, &active).await;
    activate(&big, &big_org, &active).await;

    // Seed 25,000 chunks (past hnsw.max_scan_tuples = 20,000!) in big_org,
    // using a 64-vector pool near the query so HNSW builds quickly and visits all 20,000
    // before any antipodal vector of the small workspace.
    let big_user = common::user(&big, "many25k").await;
    common::works_in(&big, &big_workspace, &big_user).await;
    let board = common::create_test_boards(&big, &big_workspace, &big_user, 1)
        .await
        .remove(0);
    let query_vec = vector(7);
    let q_text = query_vec.to_sql_text();
    common::execute_raw(
        &test.owner_database_connection(),
        &format!(
            "WITH ids AS (SELECT gen_random_uuid() AS id FROM generate_series(1, 400)), \
             ins_b AS (INSERT INTO blocks (id, org_id, container_id, type, title, fields, created_at, updated_at) \
                       SELECT id, '{big_org}', '{}', 'card', '큰', '{{}}'::jsonb, now(), now() FROM ids RETURNING id), \
             ins_s AS (INSERT INTO search_blocks (org_id, block_id, title, body, search_vector, analyzer_version, updated_at) \
                       SELECT '{big_org}', id, '큰', '본문', ''::tsvector, 1, now() FROM ins_b RETURNING block_id), \
             pool AS (SELECT i, l2_normalize(ARRAY(SELECT random() - 0.5 FROM generate_series(1, 1024) WHERE i >= 0)::halfvec(1024)) AS v \
                      FROM generate_series(0, 63) AS i) \
             INSERT INTO block_vectors (org_id, block_id, chunk, provider, model, dimensions, embedding) \
             SELECT '{big_org}', s.block_id, g, 'hosted', 'BAAI/bge-m3', 1024, p.v \
             FROM ins_s AS s CROSS JOIN generate_series(0, 63) AS g \
             JOIN pool AS p ON p.i = g \
             LIMIT 25000; \
             DELETE FROM embedding_jobs WHERE org_id = '{big_org}'; \
             ANALYZE block_vectors; ANALYZE blocks; ANALYZE containers;",
            board.id
        ),
    )
    .await;
    assert_eq!(super::rows(&test, "block_vectors").await, 25_000);

    // Small org (5 chunks) with vectors pointing away from query so HNSW visits the 25k random ones first.
    let small_user = common::user(&test, "small25k").await;
    let small_cards = five_cards(&test, &test.org_id, &test.workspace_id, &small_user).await;
    // Flip small_cards vectors to be antipodal to query_vec so HNSW visits all 25,000 other tuples before them!
    let anti: Vec<f32> = query_vec.components().iter().map(|c| -c).collect();
    let anti_emb = fvoci_model::search::embedding::Embedding::parse(&anti).expect("anti");
    common::execute_raw(
        &test.owner_database_connection(),
        &format!(
            "UPDATE block_vectors SET embedding = '{}'::halfvec(1024) WHERE org_id = '{}'; \
             ANALYZE block_vectors;",
            anti_emb.to_sql_text(),
            test.org_id
        ),
    )
    .await;

    // Small workspace inside big_org (5 chunks) also antipodal to query_vec.
    let beside = common::workspace(&big).await;
    let beside_user = common::user(&big, "beside25k").await;
    let beside_cards = five_cards(&big, &big_org, &beside, &beside_user).await;
    common::execute_raw(
        &test.owner_database_connection(),
        &format!(
            "UPDATE block_vectors SET embedding = '{}'::halfvec(1024) \
             WHERE org_id = '{big_org}' AND block_id IN (SELECT id FROM blocks WHERE container_id IN (SELECT id FROM containers WHERE workspace_id = '{beside}')); \
             ANALYZE block_vectors;",
            anti_emb.to_sql_text()
        ),
    )
    .await;

    for k in [10, 50] {
        for (store, workspace_id, cards, label) in [
            (
                &test.store,
                &test.workspace_id,
                &small_cards,
                "small org of 5 beside 25,000",
            ),
            (
                &big,
                &beside,
                &beside_cards,
                "small workspace of 5 beside 25,000",
            ),
        ] {
            let (mut ids, took) = nearest(store, workspace_id, 7, k).await;
            ids.sort();
            assert_eq!(
                &ids,
                cards,
                "{label}: must get all 5 past the 20,000 HNSW scan cap at k={k} (got {} hits)",
                ids.len()
            );
            eprintln!("past-cap {label} k={k}: {} hits in {took:?}", ids.len());
        }
    }

    let (by_index, exactly) =
        assert_explain_plans_at_25k(&test, &big_org, &big_workspace, &q_text).await;
    eprintln!("past-cap plan of the big workspace, by the index:\n{by_index}");
    eprintln!("past-cap plan of the small workspace, read exactly:\n{exactly}");
    let first_read = small_workspace_first_read(&test, &big_org, &beside, &q_text).await;
    eprintln!("past-cap plan of the small workspace's first read, by the index:\n{first_read}");
    test.teardown().await;
}

/// The plan of `workspace_search_nearest`'s first read for the small workspace `beside`
/// of `big_org`, under the function's own settings: an index scan short of its blocks.
async fn small_workspace_first_read(
    test: &TestStore,
    big_org: &str,
    beside: &str,
    q_text: &str,
) -> String {
    let mut conn = common::connect_past_the_store(&test.owner_database_connection()).await;
    let rows = sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
        "BEGIN; \
         SET LOCAL hnsw.iterative_scan = 'relaxed_order'; \
         SET LOCAL hnsw.ef_search = 100; \
         SET LOCAL hnsw.max_scan_tuples = 20000; \
         EXPLAIN (ANALYZE, BUFFERS) \
         SELECT v.block_id, (v.embedding <=> '{q_text}'::halfvec(1024))::double precision AS d \
         FROM block_vectors AS v \
         JOIN blocks AS b ON b.org_id = v.org_id AND b.id = v.block_id \
         JOIN containers AS c ON c.org_id = b.org_id AND c.id = b.container_id \
         WHERE v.org_id = '{big_org}' AND c.workspace_id = '{beside}' \
           AND v.provider = 'hosted' AND v.model = 'BAAI/bge-m3' AND v.dimensions = 1024 \
         ORDER BY v.embedding <=> '{q_text}'::halfvec(1024) LIMIT 40; \
         COMMIT;"
    )))
    .fetch_all(&mut conn)
    .await
    .expect("the plan");
    let plan: Vec<String> = rows
        .iter()
        .map(|row| row.try_get::<String, _>(0).expect("a line of the plan"))
        .collect();
    plan.join("\n")
}

/// The asserted plans of the big workspace's read by the index and the small one's exact.
async fn assert_explain_plans_at_25k(
    test: &TestStore,
    big_org: &str,
    big_workspace: &str,
    q_text: &str,
) -> (String, String) {
    let explain_hnsw: Vec<String> = test
        .system()
        .texts_unchecked(&format!(
            "EXPLAIN (ANALYZE, BUFFERS) \
             SELECT v.block_id, (v.embedding <=> '{q_text}'::halfvec(1024))::double precision AS d \
             FROM block_vectors AS v \
             JOIN blocks AS b ON b.org_id = v.org_id AND b.id = v.block_id \
             JOIN containers AS c ON c.org_id = b.org_id AND c.id = b.container_id \
             WHERE v.org_id = '{big_org}' AND c.workspace_id = '{big_workspace}' \
               AND v.provider = 'hosted' AND v.model = 'BAAI/bge-m3' AND v.dimensions = 1024 \
             ORDER BY v.embedding <=> '{q_text}'::halfvec(1024) LIMIT 40"
        ))
        .await
        .expect("explain hnsw");
    let hnsw_plan = explain_hnsw.join("\n");
    assert!(
        hnsw_plan.contains("block_vectors_embedding_idx"),
        "big workspace must use HNSW index:\n{hnsw_plan}"
    );

    let explain_exact: Vec<String> = test
        .system()
        .texts_unchecked(&format!(
            "EXPLAIN (ANALYZE, BUFFERS) \
             SELECT v.block_id, (v.embedding <=> '{q_text}'::halfvec(1024))::double precision AS d \
             FROM containers AS c \
             JOIN blocks AS b ON b.org_id = c.org_id AND b.container_id = c.id \
             JOIN block_vectors AS v ON v.org_id = b.org_id AND v.block_id = b.id \
             WHERE c.org_id = '{}' AND c.workspace_id = '{}' \
               AND v.provider = 'hosted' AND v.model = 'BAAI/bge-m3' AND v.dimensions = 1024 \
             LIMIT 20000",
            test.org_id, test.workspace_id
        ))
        .await
        .expect("explain exact");
    let exact_plan = explain_exact.join("\n");
    // Through a key of its organization (its blocks' or its model's, as the statistics
    // make the planner choose): never the index of every organization, nor a scan.
    assert!(
        (exact_plan.contains("block_vectors_pkey")
            || exact_plan.contains("block_vectors_model_idx"))
            && !exact_plan.contains("block_vectors_embedding_idx")
            && !exact_plan.contains("Seq Scan on block_vectors"),
        "the small workspace's vectors are read through a key of its organization:\n{exact_plan}"
    );
    (hnsw_plan, exact_plan)
}
