//! Store regressions of the second review of the papers:
//! - `F4`: sharing an item holds the tree of its file before the item, as its upsert does;
//! - `F6`: the items of `users/1` and `users/12` are held in one order;
//! - a job is ended only by its latest claim, and a file cited alone keeps its name to
//!   who may open it (the line review's Minors);
//! - a file in the Trash of 27A is out of the papers until it is restored (merge train 3),
//!   an item whose file is there is not shared, and a hit of it opens no file;
//! - an answer says that it was cut where more matched than a helper ranks, and a
//!   substring with no trigram is looked for nowhere (26A, R1);
//! - a file read while its plan changes is read again (28A, the line review);
//! - the pages read from a file are refused when it is overwritten as they are stored.
//!
//! `F5`, the owner of the search functions held by the policies, is in `administered_apart.rs`.

use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};

use fvoci_model::dav::library_item::{
    LibraryVisibility, UpsertLibraryItem, ZoteroItemKey, ZoteroLibraryId,
};
use fvoci_model::paper::{CitekeyOrigin, PaperVisibilityKind, ParsedBibEntry};
use fvoci_model::{Block, BlockType, WorkspaceRole, new_id};
use fvoci_store::StoreError;
use fvoci_store::dav::{DavRestoreOutcome, DavTrashTarget};
use fvoci_store::paper::{NewPaperCitation, prepare_pages_for_storage};

use super::{FREE, read_pages_1_to_5, search_hits, upload_dav_file};
use crate::common;

const CAP: i64 = 100 * 1024 * 1024;

fn item(
    owner: &str,
    library_id: ZoteroLibraryId,
    key: &str,
    file: Option<&str>,
) -> UpsertLibraryItem {
    UpsertLibraryItem {
        owner_id: owner.to_owned(),
        library_id,
        item_key: ZoteroItemKey::parse(key).expect("an item key"),
        visibility: LibraryVisibility::Owner,
        title: Some(format!("Paper {key}")),
        authors: None,
        year: Some(2026),
        doi: Some(format!("10.1000/{}", key.to_ascii_lowercase())),
        venue: None,
        citekey: None,
        dav_node_id: file.map(str::to_owned),
    }
}

/// The upsert of an item raced against sharing and unsharing it: each ends without a
/// deadlock, as both hold the tree of the item's file before the item. When the toggle
/// held the item first, about half of such rounds ended in `deadlock detected`.
#[tokio::test]
async fn sharing_an_item_raced_against_its_upsert_never_deadlocks() {
    let test = common::setup().await;
    let alice = common::user(&test, "alice_raced").await;
    common::works_in(&test, &test.workspace_id, &alice).await;
    let root = test
        .ensure_personal_root(&alice)
        .await
        .expect("a personal root");
    let file = upload_dav_file(&test, &root.id, "raced.pdf", &alice, 91).await;
    let upsert = item(&alice, ZoteroLibraryId::User(1), "RACE2345", Some(&file.id));
    test.upsert_library_item(&upsert).await.expect("the item");
    let keys = [(ZoteroLibraryId::User(1), upsert.item_key.clone())];
    let mut deadlocks = Vec::new();
    for round in 0..60 {
        let target = if round % 2 == 0 {
            PaperVisibilityKind::Workspace
        } else {
            PaperVisibilityKind::Owner
        };
        let (upserted, toggled) = tokio::join!(
            test.upsert_library_item(&upsert),
            test.batch_set_library_visibility(&alice, &test.workspace_id, &keys, target, CAP),
        );
        let errors = [upserted.err(), toggled.err()];
        deadlocks.extend(errors.into_iter().flatten().filter_map(|error| {
            let said = format!("{error:?}");
            (said.contains("40P01") || said.contains("deadlock"))
                .then(|| format!("{round}: {said}"))
        }));
    }
    assert!(deadlocks.is_empty(), "deadlocked: {deadlocks:#?}");
    test.teardown().await;
}

/// One batch, and one import, of an item of `users/1` and one of `users/12`: the keys
/// they are held under sort as the pairs do (`users/1` first), which a debug build
/// checks of every lock.
#[tokio::test]
async fn the_items_of_users_1_and_users_12_are_held_in_one_order() {
    let test = common::setup().await;
    let alice = common::user(&test, "alice_twelve").await;
    common::works_in(&test, &test.workspace_id, &alice).await;
    let one = item(&alice, ZoteroLibraryId::User(1), "KEYA2345", None);
    let twelve = item(&alice, ZoteroLibraryId::User(12), "KEYB2345", None);
    for upsert in [&one, &twelve] {
        test.upsert_library_item(upsert).await.expect("the item");
    }
    let keys = [
        (ZoteroLibraryId::User(12), twelve.item_key.clone()),
        (ZoteroLibraryId::User(1), one.item_key.clone()),
    ];
    let shared = test
        .batch_set_library_visibility(
            &alice,
            &test.workspace_id,
            &keys,
            PaperVisibilityKind::Workspace,
            CAP,
        )
        .await
        .expect("both are shared");
    assert_eq!(shared.updated.len(), 2, "{shared:?}");
    let entries: Vec<ParsedBibEntry> = [(&one, "NEWA2345"), (&twelve, "NEWB2345")]
        .map(|(upsert, key)| ParsedBibEntry {
            item_key: ZoteroItemKey::parse(key).expect("an item key"),
            title: Some(format!("Retitled {}", upsert.item_key.as_str())),
            authors: None,
            year: None,
            doi: upsert.doi.clone(),
            venue: None,
            citekey: None,
            citekey_origin: CitekeyOrigin::Source,
        })
        .into();
    let private = test
        .batch_import_bibliography_items(
            &alice,
            &test.workspace_id,
            PaperVisibilityKind::Owner,
            &entries,
        )
        .await
        .expect("a private import");
    assert_eq!(
        (private.updated, private.left_shared),
        (0, 2),
        "a private import leaves the shared items as they are: {private:?}"
    );
    let imported = test
        .batch_import_bibliography_items(
            &alice,
            &test.workspace_id,
            PaperVisibilityKind::Workspace,
            &entries,
        )
        .await
        .expect("both are matched by their DOI");
    assert_eq!(
        (imported.imported, imported.updated),
        (0, 2),
        "{imported:?}"
    );
    test.teardown().await;
}

/// A worker whose lease ran out ends the job no more: another claimed it after, and only
/// that claim ends it.
#[tokio::test]
async fn a_job_is_ended_only_by_its_latest_claim() {
    let test = common::setup().await;
    let alice = common::user(&test, "alice_leased").await;
    let root = test.ensure_personal_root(&alice).await.expect("a root");
    upload_dav_file(&test, &root.id, "leased.pdf", &alice, 93).await;
    let now = test.now_millis();
    let first = test
        .claim_library_ingest_jobs(now + 10, now + 1_000, 10)
        .await
        .expect("claimed");
    let again = test
        .claim_library_ingest_jobs(now + 2_000, now + 60_000, 10)
        .await
        .expect("claimed again, the lease having run out");
    assert_eq!((first.len(), again.len()), (1, 1));
    let late = test.complete_library_ingest_job(&first[0], 3, None).await;
    assert!(!late.expect("the late end"), "the first claim ends nothing");
    let latest = test.complete_library_ingest_job(&again[0], 3, None).await;
    assert!(latest.expect("the end"), "the latest claim ends the job");
    test.teardown().await;
}

/// A citation of a personal file alone takes the file's name for its title: the members
/// who may not open the file read the citation without it.
#[tokio::test]
async fn a_file_cited_alone_keeps_its_name_to_who_may_open_it() {
    let test = common::setup().await;
    let alice = common::user(&test, "alice_cites").await;
    let bob = common::user(&test, "bob_reads").await;
    for user in [&alice, &bob] {
        common::works_in(&test, &test.workspace_id, user).await;
    }
    let root = test.ensure_personal_root(&alice).await.expect("a root");
    let file = upload_dav_file(&test, &root.id, "인사평가_2025.pdf", &alice, 94).await;
    let board = &common::create_test_boards(&test, &test.workspace_id, &alice, 1).await[0];
    let mut card = Block {
        id: new_id(),
        container_id: board.id.clone(),
        block_type: BlockType::Card,
        ..Block::default()
    };
    common::insert_blocks(&test, std::slice::from_mut(&mut card), &alice).await;
    test.create_paper_citation(&NewPaperCitation {
        container_id: &board.id,
        block_id: &card.id,
        item_ref: None,
        dav_node_id: Some(&file.id),
        page_number: None,
        quote: None,
        actor_id: &alice,
        workspace_id: &test.workspace_id,
        actor_role: WorkspaceRole::Member,
    })
    .await
    .expect("the citation");
    for (reader, title) in [(&alice, Some("인사평가_2025.pdf")), (&bob, None)] {
        let read = test
            .list_citations_for_block(
                reader,
                &test.workspace_id,
                &board.id,
                &card.id,
                WorkspaceRole::Member,
            )
            .await
            .expect("the citations");
        assert_eq!(read[0].title.as_deref(), title, "read by {reader}");
    }
    test.teardown().await;
}

/// The worst search of the papers at the analyzer's bound (#220, R2-F8): a query of
/// 1,024 characters of distinct short words, against pages written to match every one
/// of them many times over. Ranking the whole query took 0.65 s a page with `ts_rank`
/// and 70 s with `ts_rank_cd`; the helpers rank a bounded set of what matched by at most
/// 32 of its lexemes, so twenty such pages are answered well within the time each
/// search is given.
#[tokio::test]
async fn a_query_at_the_bound_against_pages_written_to_match_it_is_answered_in_time() {
    use std::time::{Duration, Instant};

    use fvoci_model::paper::PaperScope;
    use fvoci_store::paper::{PaperSearchInput, prepare_pages_for_storage};

    let test = common::setup().await;
    let alice = common::user(&test, "alice_bound").await;
    common::works_in(&test, &test.workspace_id, &alice).await;
    let root = test
        .ensure_personal_root(&alice)
        .await
        .expect("a personal root");
    // Words of two letters, each its own lexeme: as many distinct ones as fit.
    let letters = b"abcdefghijklmnopqrstuvwxyz";
    let words: Vec<String> = letters
        .iter()
        .flat_map(|a| {
            letters
                .iter()
                .map(move |b| format!("{}{}", char::from(*a), char::from(*b)))
        })
        .take(1_024 / 3)
        .collect();
    let query = words.join(" ");
    assert!(query.chars().count() <= 1_024, "within the bound");
    let page = std::iter::repeat_n(query.as_str(), 20)
        .collect::<Vec<_>>()
        .join("\n");
    let pages: Vec<(u32, String)> = (1..=20).map(|number| (number, page.clone())).collect();
    let file = upload_dav_file(&test, &root.id, "bound.pdf", &alice, 93).await;
    assert!(
        test.replace_library_pages(&file.id, &file.etag, &prepare_pages_for_storage(&pages))
            .await
            .expect("the pages"),
        "the pages are stored"
    );
    // The time the server gives a search (`config::search::SEARCH_TIMEOUT`): one that
    // takes longer is a 503 there.
    let given = Duration::from_secs(3);
    for limit in [1, 10, 50] {
        let started = Instant::now();
        let found = test
            .search_papers(&PaperSearchInput {
                caller_id: &alice,
                workspace_id: &test.workspace_id,
                query: &query,
                scope: PaperScope::All,
                limit,
                by: started + given,
            })
            .await
            .expect("the search")
            .expect("answered by its deadline");
        let took = started.elapsed();
        assert!(took < given, "{limit}: {took:?}");
        assert_eq!(
            found.hits.len(),
            limit.min(20),
            "{limit}: every page matches"
        );
        assert!(!found.query_cut, "the query is within the bound");
    }
    test.teardown().await;
}

/// A file deleted is in the Trash (27A), no longer gone: its pages leave the papers'
/// search, its pages and the library's file are not read while it is there, a restore
/// brings them back, and a purge takes them for good.
#[tokio::test]
async fn a_trashed_file_leaves_the_papers_until_it_is_restored() {
    let test = common::setup().await;
    let alice = common::user(&test, "alice_trashed").await;
    common::works_in(&test, &test.workspace_id, &alice).await;
    let root = test.ensure_personal_root(&alice).await.expect("a root");
    let file = upload_dav_file(&test, &root.id, "trashed.pdf", &alice, 93).await;
    let pages = prepare_pages_for_storage(&[(1, "휴지통 감마 단어".to_owned())]);
    assert!(
        test.replace_library_pages(&file.id, &file.etag, &pages)
            .await
            .expect("pages")
    );
    let ws = test.workspace_id.clone();
    let found = async || search_hits(&test, &alice, &ws, "감마").await.len();
    assert_eq!(found().await, 1, "a live file is found");

    test.delete_dav_node(&file.id, &alice, &FREE)
        .await
        .expect("delete");
    assert_eq!(found().await, 0, "a trashed file is not searched");
    let read = read_pages_1_to_5(&test, &alice, &ws, &file.id).await;
    assert!(read.is_none(), "a trashed file's pages are not read");
    let fetched = test
        .get_visible_library_dav_node(&alice, &ws, &file.id)
        .await
        .expect("fetch");
    assert!(fetched.is_none(), "a trashed file is not fetched");

    let trash = DavTrashTarget::Personal(&alice);
    let restored = test.restore_deleted_dav_node(trash, &file.id).await;
    assert!(
        matches!(restored, Ok(DavRestoreOutcome::Restored(_))),
        "{restored:?}"
    );
    assert_eq!(found().await, 1, "a restored file is found again");
    let read = read_pages_1_to_5(&test, &alice, &ws, &file.id).await;
    assert!(read.is_some(), "a restored file's pages are read");

    test.delete_dav_node(&file.id, &alice, &FREE)
        .await
        .expect("delete again");
    let purged = test.purge_deleted_dav_node(trash, &file.id).await;
    assert!(matches!(purged, Ok(Some(_))), "{purged:?}");
    assert_eq!(found().await, 0, "a purged file is gone");
    test.teardown().await;
}

/// What is asked with a NUL finds nothing, as the workspace's search does: no text holds
/// one, and PostgreSQL takes none in text.
#[tokio::test]
async fn a_query_with_a_nul_finds_nothing() {
    let test = common::setup().await;
    let alice = common::user(&test, "alice_nul").await;
    common::works_in(&test, &test.workspace_id, &alice).await;
    let ws = test.workspace_id.clone();
    assert_eq!(search_hits(&test, &alice, &ws, "감마\0베타").await, []);
    test.teardown().await;
}

/// The helpers rank a bounded number of what matched, taken in the index's order: 400
/// pages by their words, four times the limit by their letters. An answer of which more
/// matched says it was cut, since the best may be among those not ranked; a query whose
/// substring has no three letters or digits in a row (`...`) is looked for by its
/// letters nowhere, not through the organization's whole index.
#[tokio::test]
async fn an_answer_says_it_was_cut_where_more_matched_than_were_ranked() {
    use fvoci_model::paper::PaperScope;
    use fvoci_store::paper::PaperSearchInput;

    let test = common::setup().await;
    let alice = common::user(&test, "alice_many").await;
    common::works_in(&test, &test.workspace_id, &alice).await;
    let root = test.ensure_personal_root(&alice).await.expect("a root");
    let ws = test.workspace_id.clone();
    let store_pages = async |name: &str, numbers: std::ops::RangeInclusive<u32>| {
        let pages: Vec<(u32, String)> = numbers
            .map(|number| (number, format!("모델 modeling wait... {number}쪽")))
            .collect();
        let file = upload_dav_file(&test, &root.id, name, &alice, 93).await;
        assert!(
            test.replace_library_pages(&file.id, &file.etag, &prepare_pages_for_storage(&pages))
                .await
                .expect("the pages"),
            "the pages of {name} are stored"
        );
    };
    let search = async |query: &str, limit: usize| {
        test.search_papers(&PaperSearchInput {
            caller_id: &alice,
            workspace_id: &ws,
            query,
            scope: PaperScope::All,
            limit,
            by: super::in_time(),
        })
        .await
        .expect("the search")
        .expect("answered in time")
    };

    store_pages("four-hundred.pdf", 1..=400).await;
    let all = search("모델", 10).await;
    assert_eq!(all.hits.len(), 10);
    assert!(!all.query_cut, "400 match, and all 400 are ranked");
    store_pages("one-more.pdf", 1..=1).await;
    let more = search("모델", 10).await;
    assert_eq!(more.hits.len(), 10);
    assert!(more.query_cut, "401 match, and 400 are ranked");

    let letters = search("deli", 1).await;
    assert_eq!(letters.hits.len(), 1, "a part of a word, by its letters");
    assert!(
        letters.query_cut,
        "more match by their letters than are ranked"
    );

    let marks = search("...", 10).await;
    assert!(marks.hits.is_empty() && !marks.query_cut, "{marks:?}");
    let by_the_helper = async |pattern: &str, text: &str| {
        test.count_rows(&format!(
            "paper_search_pages_trgm('{alice}'::uuid, '{ws}'::uuid, 'all', '{pattern}', \
             '{text}', 10)"
        ))
        .await
        .expect("the helper answers")
    };
    assert_eq!(by_the_helper("%deli%", "deli").await, 10, "by letters");
    assert_eq!(
        by_the_helper("%...%", "...").await,
        0,
        "every page holds `...`, and the helper looks for it nowhere"
    );
    test.teardown().await;
}

/// A plan that changes while a file is read: the worker may have asked the old plan, and
/// the skip it writes after the change finds the job queued again, not its own. The
/// store's clock is the test's: the job queued again is due when the test says, not
/// when the wall clock has come to.
#[tokio::test]
async fn a_file_read_while_the_plan_changes_is_read_again() {
    let test = common::setup().await;
    let clock = Arc::new(AtomicI64::new(test.now_millis()));
    let hands = Arc::clone(&clock);
    test.clock()
        .set_source(move || hands.load(Ordering::SeqCst));
    let alice = common::user(&test, "alice_regrant").await;
    let root = test.ensure_personal_root(&alice).await.expect("a root");
    upload_dav_file(&test, &root.id, "regrant.pdf", &alice, 94).await;
    let now = test.now_millis();
    let running = test
        .claim_library_ingest_jobs(now + 10, now + 60_000, 10)
        .await
        .expect("claimed");
    assert_eq!(running.len(), 1);
    // The plan changes between the first claim and the next.
    clock.store(now + 15, Ordering::SeqCst);
    let queued = test.requeue_plan_limited_ingest_jobs().await;
    assert_eq!(queued.expect("queued again"), 1);
    let late = test
        .skip_library_ingest_job(&running[0], fvoci_model::paper::SkipReason::PlanLimit)
        .await;
    assert!(
        !late.expect("the late skip"),
        "the old plan's skip ends nothing"
    );
    let node = &running[0].dav_node_id;
    let info = test.get_library_ingest_info(node).await.expect("info");
    assert_eq!(info.status, fvoci_model::paper::IngestStatus::Pending);
    let again = test
        .claim_library_ingest_jobs(now + 20, now + 60_000, 10)
        .await
        .expect("claimed again");
    assert_eq!(again.len(), 1);
    assert!(again[0].attempts > running[0].attempts, "{again:?}");
    test.teardown().await;
}

/// Sharing an item whose file is in its owner's Trash is refused and copies nothing (a
/// file in the Trash is of no tree the share can hold, so it is not found): the item
/// keeps its file and stays the owner's, so a restore brings the file back to it, and
/// then it is shared with a copy of the file, as any item is.
#[tokio::test]
async fn an_item_whose_file_is_in_the_trash_is_not_shared() {
    let test = common::setup().await;
    let alice = common::user(&test, "alice_trash_share").await;
    common::works_in(&test, &test.workspace_id, &alice).await;
    let root = test.ensure_personal_root(&alice).await.expect("a root");
    let file = upload_dav_file(&test, &root.id, "kept.pdf", &alice, 94).await;
    let upsert = item(&alice, ZoteroLibraryId::User(1), "TRSH2345", Some(&file.id));
    test.upsert_library_item(&upsert).await.expect("the item");
    let keys = [(ZoteroLibraryId::User(1), upsert.item_key.clone())];
    let share = async || {
        let ws = PaperVisibilityKind::Workspace;
        test.batch_set_library_visibility(&alice, &test.workspace_id, &keys, ws, CAP)
            .await
    };
    let read = async || {
        test.get_library_item(&alice, ZoteroLibraryId::User(1), &upsert.item_key)
            .await
            .expect("read")
            .expect("the item")
    };
    test.delete_dav_node(&file.id, &alice, &FREE)
        .await
        .expect("delete");

    let refused = share().await;
    assert!(
        matches!(&refused, Err(StoreError::NotFound(what)) if what == "dav_node"),
        "{refused:?}"
    );
    assert_eq!(read().await.visibility, LibraryVisibility::Owner);
    let shared = test
        .list_library_items_in_workspace(&test.workspace_id)
        .await
        .expect("the shared items");
    assert!(shared.is_empty(), "nothing is shared: {shared:?}");

    let trash = DavTrashTarget::Personal(&alice);
    let restored = test.restore_deleted_dav_node(trash, &file.id).await;
    assert!(
        matches!(restored, Ok(DavRestoreOutcome::Restored(_))),
        "{restored:?}"
    );
    assert_eq!(read().await.dav_node_id.as_deref(), Some(file.id.as_str()));
    let shared = share().await.expect("a restored file is shared");
    assert_eq!(shared.updated.len(), 1, "{shared:?}");
    let item = read().await;
    let copy = item.dav_node_id.expect("the shared item's file");
    assert_ne!(copy, file.id, "the workspace has a copy of its own");
    test.teardown().await;
}

/// A paper whose file is in the Trash is still found by its metadata, with no file to
/// open, as every read of the item shows it: by its words and by its letters alike. Its
/// file restored, the hit opens it again.
#[tokio::test]
async fn a_paper_found_while_its_file_is_in_the_trash_opens_no_file() {
    let test = common::setup().await;
    let alice = common::user(&test, "alice_trash_hit").await;
    common::works_in(&test, &test.workspace_id, &alice).await;
    let root = test.ensure_personal_root(&alice).await.expect("a root");
    let file = upload_dav_file(&test, &root.id, "spectral.pdf", &alice, 95).await;
    let mut upsert = item(&alice, ZoteroLibraryId::User(1), "HITT2345", Some(&file.id));
    upsert.title = Some("Spectral clustering of citation graphs".to_owned());
    test.upsert_library_item(&upsert).await.expect("the item");
    let opened = async |query: &str| -> Vec<Option<String>> {
        let hits = search_hits(&test, &alice, &test.workspace_id, query).await;
        hits.into_iter()
            .filter(|hit| hit.item_key.as_deref() == Some("HITT2345"))
            .map(|hit| hit.dav_node_id)
            .collect()
    };
    let live = vec![Some(file.id.clone())];
    assert_eq!(opened("spectral").await, live, "by its words");
    assert_eq!(opened("pectra").await, live, "by its letters");

    test.delete_dav_node(&file.id, &alice, &FREE)
        .await
        .expect("delete");
    assert_eq!(opened("spectral").await, [None], "by its words, no file");
    assert_eq!(opened("pectra").await, [None], "by its letters, no file");

    let trash = DavTrashTarget::Personal(&alice);
    let restored = test.restore_deleted_dav_node(trash, &file.id).await;
    assert!(
        matches!(restored, Ok(DavRestoreOutcome::Restored(_))),
        "{restored:?}"
    );
    assert_eq!(opened("spectral").await, live, "restored");
    test.teardown().await;
}

/// Whether a statement of the test's database waits for a lock.
async fn something_waits_for_a_lock(test: &common::TestStore) -> bool {
    let waiting = test
        .texts_unchecked(
            "SELECT count(*)::text FROM pg_stat_activity WHERE datname = current_database() \
             AND wait_event_type = 'Lock'",
        )
        .await
        .expect("the activity");
    waiting != ["0"]
}

#[tokio::test]
async fn pages_of_a_file_overwritten_while_they_are_stored_are_refused() {
    let test = common::setup().await;
    let alice = common::user(&test, "alice_overwritten_meanwhile").await;
    common::works_in(&test, &test.workspace_id, &alice).await;
    let root = test.ensure_personal_root(&alice).await.expect("root");
    let file = upload_dav_file(&test, &root.id, "racing.pdf", &alice, 94).await;

    // An overwrite of the file is under way: it holds the file's row, its etag changed.
    let mut writer = common::connect_past_the_store(&test.database_connection()).await;
    let held = format!(
        "BEGIN; UPDATE dav_nodes SET etag = 'overwritten' WHERE id = '{}'",
        file.id
    );
    sqlx::raw_sql(sqlx::AssertSqlSafe(held))
        .execute(&mut writer)
        .await
        .expect("the file is held");
    let store: fvoci_store::Store = (*test).clone();
    let (id, etag) = (file.id.clone(), file.etag.clone());
    let pages = prepare_pages_for_storage(&[(1, "the text before the overwrite".to_owned())]);
    let storing =
        tokio::spawn(async move { store.replace_library_pages(&id, &etag, &pages).await });
    // Until the pages wait for the overwrite, or are stored without waiting.
    for _ in 0..500 {
        if storing.is_finished() || something_waits_for_a_lock(&test).await {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    sqlx::raw_sql("COMMIT")
        .execute(&mut writer)
        .await
        .expect("the overwrite is done");

    let stored = storing.await.expect("ran").expect("asked");
    assert!(
        !stored,
        "the pages of the file before its overwrite are refused"
    );
    let left = test
        .system()
        .texts_unchecked(&format!(
            "SELECT count(*)::text FROM library_pages WHERE dav_node_id = '{}'",
            file.id
        ))
        .await
        .expect("counted");
    assert_eq!(left, ["0"], "no page of the file before is left");
    test.teardown().await;
}
