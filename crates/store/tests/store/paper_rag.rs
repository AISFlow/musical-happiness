//! Integration tests for Wave 25B Paper RAG storage: `pg_trgm` Hangul trigrams,
//! `library_pages` atomic overwrite/MOVE/DELETE purge, `library_ingest_jobs` queue
//! semantics, visibility share/unshare & cross-member isolation, card/wiki citations,
//! permission-filtered backlinks, Korean search/snippet fidelity, and 10k-paper EXPLAIN.

use fvoci_model::dav::DavWriteGuard;
use fvoci_model::dav::library_item::{
    LibraryAuthor, LibraryVisibility, UpsertLibraryItem, ZoteroItemKey, ZoteroLibraryId,
};
use fvoci_model::paper::{IngestStatus, PageRange, PaperScope, PaperVisibilityKind, SkipReason};
use fvoci_model::{BlobKey, Block, BlockType, DiaryMaking, NewDiaryEntry, Sha256Digest, new_id};
use fvoci_store::dav::{CommitDavUploaded, CopyDavParams, CopyMoveOutcome, MoveDavParams};
use fvoci_store::paper::{
    IngestJobKind, NewPaperCitation, PaperSearchInput, prepare_pages_for_storage,
};
use fvoci_store::{Store, StoreError};

use crate::common;

const FREE: DavWriteGuard<'static> = DavWriteGuard {
    user_id: "",
    tokens: &[],
    targets: &[],
    now: 0,
};

async fn upload_dav_file(
    store: &Store,
    parent_id: &str,
    name: &str,
    user_id: &str,
    tag: u8,
) -> fvoci_model::dav::DavNode {
    let blob_id = new_id();
    let path = BlobKey::for_id(&blob_id);
    store.mark_writing(&path, i64::MAX).await.expect("mark");
    let res = store
        .reserve_storage(128, 100 * 1024 * 1024, i64::MAX)
        .await
        .expect("reserve");
    let mut sha = [0_u8; 32];
    sha[0] = tag;
    for (i, b) in blob_id.as_bytes().iter().take(31).enumerate() {
        sha[i + 1] = *b;
    }
    let out = store
        .commit_dav_uploaded_blob(CommitDavUploaded {
            parent_id,
            name,
            content_type: "application/pdf",
            actor_id: user_id,
            mtime: None,
            new_blob_id: &blob_id,
            sha256: Sha256Digest::from(sha),
            size: 128,
            reservation_id: &res.id,
            cap: 100 * 1024 * 1024,
            complete_upload: None,
            guard: FREE,
        })
        .await
        .expect("commit dav upload");
    out.node
}

/// Seeds `library_pages`, `library_item_search`, `library_ingest_jobs`, and `paper_citations`
/// for RLS cross-organization tenancy tests (`tenancy_tables.rs`).
pub(crate) async fn seed_for_tenancy(
    store: &Store,
    workspace_id: &str,
    user_id: &str,
    username: &str,
) {
    let boards = common::create_test_boards(store, workspace_id, user_id, 1).await;
    let board_id = boards[0].id.as_str();
    let root = store
        .ensure_personal_root(user_id)
        .await
        .expect("personal root");
    let node = upload_dav_file(store, &root.id, &format!("rag-{username}.pdf"), user_id, 7).await;
    let key = ZoteroItemKey::parse("PQRS2345").expect("item key");
    store
        .upsert_library_item(&UpsertLibraryItem {
            owner_id: user_id.to_owned(),
            library_id: ZoteroLibraryId::User(1),
            item_key: key.clone(),
            visibility: LibraryVisibility::Owner,
            title: Some(format!("보고서 {username}")),
            authors: Some(vec![LibraryAuthor {
                family: Some("Park".to_owned()),
                given: Some("Mina".to_owned()),
                literal: None,
            }]),
            year: Some(2026),
            doi: Some(format!("10.1000/{username}")),
            venue: Some("NeurIPS".to_owned()),
            citekey: Some(format!("park2026{username}")),
            dav_node_id: Some(node.id.clone()),
        })
        .await
        .expect("library item");
    let pages = prepare_pages_for_storage(&[(1, format!("비공개 연구 보고서 {username}"))]);
    assert!(
        store
            .replace_library_pages(&node.id, &node.etag, &pages)
            .await
            .expect("replace pages"),
        "seeded tenancy pages should be stored"
    );
    let mut card = Block {
        id: new_id(),
        container_id: board_id.to_owned(),
        block_type: BlockType::Card,
        title: format!("Citing card {username}"),
        ..Block::default()
    };
    common::insert_blocks(store, std::slice::from_mut(&mut card), user_id).await;
    store
        .create_paper_citation(&NewPaperCitation {
            container_id: board_id,
            block_id: &card.id,
            item_ref: Some((user_id, ZoteroLibraryId::User(1), &key)),
            dav_node_id: None,
            page_number: Some(1),
            quote: Some("핵심 인용 문장"),
            actor_id: user_id,
            workspace_id,
        })
        .await
        .expect("paper citation");
}

#[tokio::test]
async fn pg_trgm_show_trgm_produces_hangul_trigrams() {
    let test = common::setup().await;
    let trigrams = test.pg_trgm_trigrams("보고서").await.expect("show_trgm");
    assert!(
        !trigrams.is_empty(),
        "show_trgm('보고서') must be non-empty under UTF-8 collation, got {trigrams:?}"
    );
    test.teardown().await;
}

async fn search_hits(
    store: &Store,
    caller_id: &str,
    workspace_id: &str,
    query: &str,
) -> Vec<fvoci_model::paper::PaperSearchHit> {
    store
        .search_papers(&PaperSearchInput {
            caller_id,
            workspace_id,
            query,
            scope: PaperScope::All,
            limit: 10,
        })
        .await
        .expect("search papers")
        .hits
}

async fn upsert_simple_item(
    store: &Store,
    owner_id: &str,
    key: &ZoteroItemKey,
    title: &str,
    dav_node_id: Option<String>,
) {
    store
        .upsert_library_item(&UpsertLibraryItem {
            owner_id: owner_id.to_owned(),
            library_id: ZoteroLibraryId::User(1),
            item_key: key.clone(),
            visibility: LibraryVisibility::Owner,
            title: Some(title.to_owned()),
            authors: None,
            year: Some(2026),
            doi: Some(format!("10.1000/{}", key.as_str().to_ascii_lowercase())),
            venue: Some("ICLR".to_owned()),
            citekey: Some(format!("cite2026{}", key.as_str().to_ascii_lowercase())),
            dav_node_id,
        })
        .await
        .expect("upsert library item");
}

async fn read_pages_1_to_5(
    store: &Store,
    caller_id: &str,
    workspace_id: &str,
    dav_node_id: &str,
) -> Option<fvoci_store::paper::ReadPagesResult> {
    store
        .read_library_pages(
            caller_id,
            workspace_id,
            dav_node_id,
            PageRange::new(1, 5).expect("range"),
        )
        .await
        .expect("read pages")
}

async fn set_vis(
    store: &Store,
    caller_id: &str,
    key: &ZoteroItemKey,
    vis: PaperVisibilityKind,
    ws: Option<&str>,
) -> fvoci_store::paper::BatchVisibilityResult {
    store
        .batch_set_library_visibility(
            caller_id,
            &[(ZoteroLibraryId::User(1), key.clone())],
            vis,
            ws,
            100 * 1024 * 1024,
        )
        .await
        .expect("set visibility")
}

#[tokio::test]
async fn dav_overwrite_move_copy_and_delete_purge_stale_pages_atomically() {
    let test = common::setup().await;
    let alice = common::user(&test, "alice_purge").await;
    common::works_in(&test, &test.workspace_id, &alice).await;
    let root = test.ensure_personal_root(&alice).await.expect("root");

    let node = upload_dav_file(&test, &root.id, "draft.pdf", &alice, 1).await;
    let v1 = prepare_pages_for_storage(&[(1, "초판 비밀 단어 알파".to_owned())]);
    assert!(
        test.replace_library_pages(&node.id, &node.etag, &v1)
            .await
            .expect("v1 pages")
    );
    assert_eq!(
        search_hits(&test, &alice, &test.workspace_id, "알파")
            .await
            .len(),
        1
    );

    // 1. Overwrite (PUT) atomically purges stale v1 pages.
    let node_v2 = upload_dav_file(&test, &root.id, "draft.pdf", &alice, 2).await;
    assert_eq!(node_v2.id, node.id);
    assert_ne!(node_v2.etag, node.etag);
    assert!(
        !test
            .replace_library_pages(&node.id, &node.etag, &v1)
            .await
            .expect("stale etag")
    );
    assert_eq!(
        search_hits(&test, &alice, &test.workspace_id, "알파")
            .await
            .len(),
        0,
        "stale v1 pages must be purged atomically on PUT overwrite"
    );

    // 2. Write v2 pages, COPY to copy.pdf, verify copy has pages immediately.
    let v2 = prepare_pages_for_storage(&[(1, "개정판 키워드 베타".to_owned())]);
    assert!(
        test.replace_library_pages(&node_v2.id, &node_v2.etag, &v2)
            .await
            .expect("v2 pages")
    );
    let CopyMoveOutcome::Done {
        node: copy_node, ..
    } = test
        .copy_dav_subtree(CopyDavParams {
            source_id: &node_v2.id,
            dest_parent_id: &root.id,
            dest_name: "copy.pdf",
            actor_id: &alice,
            depth_zero: false,
            overwrite: true,
            storage_cap: 100 * 1024 * 1024,
            guard: FREE,
        })
        .await
        .expect("copy")
    else {
        panic!("expected copy done");
    };
    assert_eq!(
        read_pages_1_to_5(&test, &alice, &test.workspace_id, &copy_node.id)
            .await
            .expect("visible")
            .pages
            .len(),
        1
    );

    // 3. MOVE onto OS junk / non-extractable purges pages atomically.
    let moved = test
        .move_dav_subtree(MoveDavParams {
            source_id: &node_v2.id,
            dest_parent_id: &root.id,
            dest_name: "._draft.pdf",
            overwrite: true,
            guard: FREE,
        })
        .await
        .expect("move to junk");
    assert!(matches!(moved, CopyMoveOutcome::Done { .. }));
    assert!(
        read_pages_1_to_5(&test, &alice, &test.workspace_id, &node_v2.id)
            .await
            .is_none()
    );

    // 4. DELETE cascades library_pages atomically.
    test.delete_dav_node(&copy_node.id, &FREE)
        .await
        .expect("delete copy");
    assert_eq!(
        search_hits(&test, &alice, &test.workspace_id, "베타")
            .await
            .len(),
        0
    );
    test.teardown().await;
}

#[tokio::test]
async fn ingest_job_queue_claims_retries_skips_dead_letters_and_reindexes() {
    let test = common::setup().await;
    let alice = common::user(&test, "alice_jobs").await;
    let root = test.ensure_personal_root(&alice).await.expect("root");

    let n1 = upload_dav_file(&test, &root.id, "a.pdf", &alice, 10).await;
    let n2 = upload_dav_file(&test, &root.id, "b.pdf", &alice, 11).await;
    // OS junk must not enqueue a job.
    let junk = upload_dav_file(&test, &root.id, "._ignore.pdf", &alice, 12).await;
    assert_eq!(
        test.get_library_ingest_info(&junk.id)
            .await
            .expect("junk info")
            .status,
        IngestStatus::None
    );

    let now = test.now_millis();
    let claimed = test
        .claim_library_ingest_jobs(now + 10, now + 60_000, 10)
        .await
        .expect("claim");
    assert_eq!(claimed.len(), 2);
    // Second claim while leased returns 0 (SKIP LOCKED / lease active).
    assert_eq!(
        test.claim_library_ingest_jobs(now + 20, now + 60_000, 10)
            .await
            .expect("empty while leased")
            .len(),
        0
    );

    let j1 = claimed.iter().find(|j| j.dav_node_id == n1.id).unwrap();
    let j2 = claimed.iter().find(|j| j.dav_node_id == n2.id).unwrap();
    // Skip j1 as encrypted.
    assert!(
        test.skip_library_ingest_job(&j1.id, &j1.node_etag, SkipReason::Encrypted)
            .await
            .expect("skip")
    );
    let info1 = test.get_library_ingest_info(&n1.id).await.expect("info1");
    assert_eq!(info1.status, IngestStatus::Skipped);
    assert_eq!(info1.skip_reason, Some(SkipReason::Encrypted));

    // Retry j2 transiently, then permanently dead-letter it.
    assert!(
        test.fail_library_ingest_job(
            &j2.id,
            &j2.node_etag,
            fvoci_store::paper::IngestFailure::RetryAt(now + 100),
            "transient",
        )
        .await
        .expect("retry")
    );
    let re = test
        .claim_library_ingest_jobs(now + 200, now + 60_000, 10)
        .await
        .expect("reclaim");
    assert_eq!(re.len(), 1);
    assert_eq!(re[0].attempts, 2);
    assert!(
        test.fail_library_ingest_job(
            &j2.id,
            &j2.node_etag,
            fvoci_store::paper::IngestFailure::DeadLetter(now + 300),
            "zip bomb",
        )
        .await
        .expect("dead letter")
    );
    assert_eq!(
        test.get_library_ingest_info(&n2.id)
            .await
            .expect("info2")
            .status,
        IngestStatus::DeadLetter
    );

    // Reindex path: detect pages with analyzer_version < current_version.
    let pages = prepare_pages_for_storage(&[(1, "재색인 대상 문서".to_owned())]);
    assert!(
        test.replace_library_pages(&n1.id, &n1.etag, &pages)
            .await
            .expect("pages")
    );
    let stale = test
        .find_stale_analyzer_nodes(fvoci_analyzer::ANALYZER_VERSION + 1, 10)
        .await
        .expect("stale");
    assert_eq!(stale.len(), 1);
    assert_eq!(stale[0].dav_node_id, n1.id);
    test.enqueue_library_ingest_job(&n1.id, &n1.etag, IngestJobKind::Reindex)
        .await
        .expect("enqueue reindex");
    let re_jobs = test
        .claim_library_ingest_jobs(test.now_millis() + 10, test.now_millis() + 60_000, 10)
        .await
        .expect("claim reindex");
    assert_eq!(re_jobs.len(), 1);
    assert_eq!(re_jobs[0].job_kind, IngestJobKind::Reindex);
    test.teardown().await;
}

#[tokio::test]
async fn visibility_share_unshare_and_cross_member_isolation() {
    let test = common::setup().await;
    let alice = common::user(&test, "alice_vis").await;
    let bob = common::user(&test, "bob_vis").await;
    common::works_in(&test, &test.workspace_id, &alice).await;
    common::works_in(&test, &test.workspace_id, &bob).await;

    let alice_root = test.ensure_personal_root(&alice).await.expect("root");
    let node = upload_dav_file(&test, &alice_root.id, "secret_paper.pdf", &alice, 20).await;
    let pages = prepare_pages_for_storage(&[(1, "비공개 양자컴퓨팅 연구결과".to_owned())]);
    assert!(
        test.replace_library_pages(&node.id, &node.etag, &pages)
            .await
            .expect("pages")
    );
    let key = ZoteroItemKey::parse("VISB2345").expect("key");
    upsert_simple_item(
        &test,
        &alice,
        &key,
        "양자컴퓨팅 비밀 논문",
        Some(node.id.clone()),
    )
    .await;

    // Private by default: Bob sees 0 items, 0 search hits, 0 pages.
    let (bob_list, _) = test
        .list_visible_library_items(&bob, &test.workspace_id, PaperScope::All, 50, 0)
        .await
        .expect("bob list");
    assert_eq!(bob_list.len(), 0);
    assert_eq!(
        search_hits(&test, &bob, &test.workspace_id, "양자컴퓨팅")
            .await
            .len(),
        0
    );
    assert!(
        read_pages_1_to_5(&test, &bob, &test.workspace_id, &node.id)
            .await
            .is_none()
    );

    // Bob cannot share Alice's item.
    let bob_share = set_vis(
        &test,
        &bob,
        &key,
        PaperVisibilityKind::Workspace,
        Some(&test.workspace_id),
    )
    .await;
    assert_eq!(bob_share.updated.len(), 0);
    assert_eq!(bob_share.not_found, vec!["VISB2345"]);

    // Alice shares to workspace -> Bob now sees item, search hit, and pages; Alice gets no dupes.
    let shared = set_vis(
        &test,
        &alice,
        &key,
        PaperVisibilityKind::Workspace,
        Some(&test.workspace_id),
    )
    .await;
    assert_eq!(shared.updated.len(), 1);
    let shared_dav_id = shared.updated[0]
        .item
        .dav_node_id
        .clone()
        .expect("shared dav");
    assert_ne!(shared_dav_id, node.id, "personal node preserved untouched");
    assert_ne!(
        search_hits(&test, &bob, &test.workspace_id, "양자컴퓨팅")
            .await
            .len(),
        0
    );
    assert_eq!(
        search_hits(&test, &alice, &test.workspace_id, "연구결과")
            .await
            .len(),
        1,
        "no duplicate personal+workspace hit"
    );

    // Alice unshares -> Bob immediately sees 0 hits & pages; Alice keeps her private item.
    set_vis(&test, &alice, &key, PaperVisibilityKind::Owner, None).await;
    assert_eq!(
        search_hits(&test, &bob, &test.workspace_id, "양자컴퓨팅")
            .await
            .len(),
        0
    );
    assert!(
        read_pages_1_to_5(&test, &bob, &test.workspace_id, &shared_dav_id)
            .await
            .is_none()
    );
    test.teardown().await;
}

async fn assert_diary_citation_rejected(test: &common::TestStore, alice: &str) {
    let (own, own_ws) = common::in_own_space(test, alice).await;
    let made = own
        .create_diary(
            crate::diaries::new_diary(&own_ws),
            alice,
            DiaryMaking::Another,
        )
        .await
        .expect("diary");
    let diary_entry = own
        .create_diary_entry(
            &made.diary.id,
            "2026-12-08".parse().expect("date"),
            NewDiaryEntry {
                date: "2026-12-08".to_owned(),
                mood: None,
                weather: String::new(),
                place: String::new(),
            },
            fvoci_model::ENTRIES_PER_DIARY,
            alice,
        )
        .await
        .expect("diary entry");
    let own_key = ZoteroItemKey::parse("DIAR2345").expect("key");
    upsert_simple_item(&own, alice, &own_key, "Own Space Paper", None).await;
    let diary_err = own
        .create_paper_citation(&NewPaperCitation {
            container_id: &made.diary.id,
            block_id: &diary_entry.entry.id,
            item_ref: Some((alice, ZoteroLibraryId::User(1), &own_key)),
            dav_node_id: None,
            page_number: Some(2),
            quote: Some("never"),
            actor_id: alice,
            workspace_id: &own_ws,
        })
        .await;
    assert!(
        matches!(diary_err, Err(StoreError::InvalidInput(_))),
        "expected InvalidInput for diary citation, got {diary_err:?}"
    );
}

#[tokio::test]
async fn citations_reject_diaries_redact_private_links_and_filter_backlinks() {
    let test = common::setup().await;
    let alice = common::user(&test, "alice_cite").await;
    let bob = common::user(&test, "bob_cite").await;
    common::works_in(&test, &test.workspace_id, &alice).await;
    common::works_in(&test, &test.workspace_id, &bob).await;

    let boards = common::create_test_boards(&test, &test.workspace_id, &alice, 2).await;
    let (board_a, board_b) = (&boards[0], &boards[1]);
    let mut card_a = Block {
        id: new_id(),
        container_id: board_a.id.clone(),
        block_type: BlockType::Card,
        title: "Public Experiment Card".to_owned(),
        ..Block::default()
    };
    let mut card_b = Block {
        id: new_id(),
        container_id: board_b.id.clone(),
        block_type: BlockType::Card,
        title: "Secret Private Board Card".to_owned(),
        ..Block::default()
    };
    common::insert_blocks(&test, std::slice::from_mut(&mut card_a), &alice).await;
    common::insert_blocks(&test, std::slice::from_mut(&mut card_b), &alice).await;

    assert_diary_citation_rejected(&test, &alice).await;

    let key = ZoteroItemKey::parse("CITE2345").expect("key");
    upsert_simple_item(&test, &alice, &key, "Transformer Scaling Laws", None).await;

    for (cid, bid, q) in [
        (&board_a.id, &card_a.id, "visible quote"),
        (&board_b.id, &card_b.id, "secret quote"),
    ] {
        test.create_paper_citation(&NewPaperCitation {
            container_id: cid,
            block_id: bid,
            item_ref: Some((&alice, ZoteroLibraryId::User(1), &key)),
            dav_node_id: None,
            page_number: Some(3),
            quote: Some(q),
            actor_id: &alice,
            workspace_id: &test.workspace_id,
        })
        .await
        .expect("cite");
    }

    let bob_cites = test
        .list_citations_for_block(&bob, &test.workspace_id, &board_a.id, &card_a.id)
        .await
        .expect("bob cites");
    assert_eq!(bob_cites.len(), 1);
    assert_eq!(
        bob_cites[0].title.as_deref(),
        Some("Transformer Scaling Laws")
    );
    assert!(!bob_cites[0].can_open_file);
    assert!(bob_cites[0].item_key.is_none());

    let filtered = test
        .list_paper_backlinks(
            Some((&alice, ZoteroLibraryId::User(1), &key)),
            None,
            std::slice::from_ref(&board_a.id),
        )
        .await
        .expect("backlinks");
    assert_eq!(filtered.len(), 1);
    assert_eq!(filtered[0].container_id, board_a.id);
    assert_eq!(filtered[0].quote.as_deref(), Some("visible quote"));
    test.teardown().await;
}

#[tokio::test]
async fn korean_negation_compounds_and_nfc_snippets_work_end_to_end() {
    let test = common::setup().await;
    let alice = common::user(&test, "alice_ko").await;
    common::works_in(&test, &test.workspace_id, &alice).await;
    let root = test.ensure_personal_root(&alice).await.expect("root");

    let n_pub = upload_dav_file(&test, &root.id, "public.pdf", &alice, 30).await;
    let n_priv = upload_dav_file(&test, &root.id, "private.pdf", &alice, 31).await;
    assert!(
        test.replace_library_pages(
            &n_pub.id,
            &n_pub.etag,
            &prepare_pages_for_storage(&[(1, "공개 문서를 배포했습니다.".to_owned())]),
        )
        .await
        .expect("pub pages")
    );
    assert!(
        test.replace_library_pages(
            &n_priv.id,
            &n_priv.etag,
            &prepare_pages_for_storage(&[(
                1,
                "비공개 협력사는 연간 보고서를 작성했습니다.".to_owned()
            )]),
        )
        .await
        .expect("priv pages")
    );

    let neg = test
        .search_papers(&PaperSearchInput {
            caller_id: &alice,
            workspace_id: &test.workspace_id,
            query: "비공개",
            scope: PaperScope::All,
            limit: 10,
        })
        .await
        .expect("neg search");
    assert_eq!(neg.hits.len(), 1);
    assert_eq!(neg.hits[0].dav_node_id.as_deref(), Some(n_priv.id.as_str()));
    assert!(neg.hits[0].snippet.contains("비공개 협력사는"));
    assert_ne!(neg.hits[0].highlights.len(), 0);

    let particle = test
        .search_papers(&PaperSearchInput {
            caller_id: &alice,
            workspace_id: &test.workspace_id,
            query: "협력사",
            scope: PaperScope::All,
            limit: 10,
        })
        .await
        .expect("particle search");
    assert_eq!(particle.hits.len(), 1);
    assert_eq!(
        particle.hits[0].dav_node_id.as_deref(),
        Some(n_priv.id.as_str())
    );
    test.teardown().await;
}

async fn seed_ten_thousand_papers(
    conn_str: &str,
    org_id: &str,
    workspace_id: &str,
    ws_root_id: &str,
    alice: &str,
    blob_id: &str,
) {
    use sqlx::Connection as _;

    let mut admin = common::connect_past_the_store(conn_str).await;
    let target_analysis = fvoci_analyzer::analyze(
        "비공개 협력사는 양자컴퓨팅 보고서를 작성했습니다 quantum retrieval architecture",
    );
    let filler_analysis =
        fvoci_analyzer::analyze("일반 연구 논문 실험 결과 및 방법론 요약 baseline method");

    sqlx::query(
        "INSERT INTO dav_nodes \
         (id, org_id, root_kind, owner_id, workspace_id, parent_id, name, kind, blob_id, \
          size, etag, content_type, is_metadata_hidden, created_by, created_at, updated_at) \
         SELECT gen_random_uuid(), $1::uuid, 'workspace', NULL, $2::uuid, $3::uuid, \
                'paper-' || g || '.pdf', 'resource', $5::uuid, 1024, 'e-' || g, \
                'application/pdf', false, $4::uuid, now(), now() \
         FROM generate_series(1, 10000) AS g",
    )
    .bind(org_id)
    .bind(workspace_id)
    .bind(ws_root_id)
    .bind(alice)
    .bind(blob_id)
    .execute(&mut admin)
    .await
    .expect("bulk dav_nodes");

    sqlx::query(
        "INSERT INTO library_pages \
         (org_id, dav_node_id, page_number, content_text, search_vector, analyzer_version, \
          source_etag, updated_at) \
         SELECT n.org_id, n.id, p, \
                CASE WHEN n.name IN ('paper-42.pdf', 'paper-777.pdf', 'paper-9999.pdf') AND p = 7 \
                     THEN '비공개 협력사는 양자컴퓨팅 보고서를 작성했습니다 (' || n.name || ' p.' || p || ')' \
                     ELSE '일반 연구 논문 실험 결과 및 방법론 요약 (' || n.name || ' p.' || p || ')' END, \
                CASE WHEN n.name IN ('paper-42.pdf', 'paper-777.pdf', 'paper-9999.pdf') AND p = 7 \
                     THEN setweight(to_tsvector('simple', $2), 'B') || setweight(to_tsvector('simple', $3), 'D') \
                     ELSE setweight(to_tsvector('simple', $4), 'B') || setweight(to_tsvector('simple', $5), 'D') END, \
                1, n.etag, now() \
         FROM dav_nodes AS n \
         CROSS JOIN generate_series(1, 20) AS p \
         WHERE n.org_id = $1::uuid AND n.parent_id = $6::uuid",
    )
    .bind(org_id)
    .bind(target_analysis.best.as_str())
    .bind(target_analysis.added.as_str())
    .bind(filler_analysis.best.as_str())
    .bind(filler_analysis.added.as_str())
    .bind(ws_root_id)
    .execute(&mut admin)
    .await
    .expect("bulk library_pages");

    sqlx::query("ANALYZE dav_nodes")
        .execute(&mut admin)
        .await
        .expect("analyze dav_nodes");
    sqlx::query("ANALYZE library_pages")
        .execute(&mut admin)
        .await
        .expect("analyze library_pages");
    admin.close().await.expect("close admin");
}

const BENCH_FTS_SQL: &str = "EXPLAIN (ANALYZE, BUFFERS) \
     WITH matched AS MATERIALIZED (\
         SELECT org_id, dav_node_id, page_number, content_text, search_vector \
         FROM library_pages WHERE search_vector @@ $1::tsquery\
     ) \
     SELECT p.dav_node_id, p.page_number, \
            (1.0 + ts_rank_cd('{0.1, 0.2, 0.4, 1.0}', p.search_vector, $1::tsquery, 32)::double precision \
             + 0.05 * word_similarity($2, left(p.content_text, 4096))::double precision) AS score \
     FROM matched AS p \
     JOIN dav_nodes AS n ON n.org_id = p.org_id AND n.id = p.dav_node_id \
     LEFT JOIN library_items AS li ON li.org_id = n.org_id AND li.dav_node_id = n.id \
     WHERE NOT n.is_metadata_hidden AND n.kind = 'resource' \
       AND ((n.root_kind = 'personal' AND n.owner_id = $3::uuid) \
            OR (n.root_kind = 'workspace' AND n.workspace_id = $4::uuid)) \
     ORDER BY score DESC, p.page_number ASC LIMIT 20";

const BENCH_TRGM_SQL: &str = "EXPLAIN (ANALYZE, BUFFERS) \
     WITH matched AS MATERIALIZED (\
         SELECT org_id, dav_node_id, page_number, content_text \
         FROM library_pages WHERE content_text ILIKE $2\
     ) \
     SELECT p.dav_node_id, p.page_number, \
            (0.25 * GREATEST(word_similarity($1, left(p.content_text, 4096))::double precision, 0.01)) AS score \
     FROM matched AS p \
     JOIN dav_nodes AS n ON n.org_id = p.org_id AND n.id = p.dav_node_id \
     WHERE NOT n.is_metadata_hidden AND n.kind = 'resource' \
       AND ((n.root_kind = 'personal' AND n.owner_id = $3::uuid) \
            OR (n.root_kind = 'workspace' AND n.workspace_id = $4::uuid)) \
     ORDER BY score DESC, p.page_number ASC LIMIT 20";

/// 10,000-paper × 20-page (200,000 rows) EXPLAIN (ANALYZE, BUFFERS) benchmark running as
/// the non-superuser `fvoci` role (`NOBYPASSRLS`) with `org_wall` RLS active.
#[tokio::test]
#[ignore = "10k-paper x 20-page EXPLAIN benchmark; run explicitly with --ignored --nocapture"]
async fn benchmark_ten_thousand_papers_explain_analyze() {
    use sqlx::Connection as _;

    let test = common::setup().await;
    let alice = common::user(&test, "bench_alice").await;
    common::works_in(&test, &test.workspace_id, &alice).await;
    let ws_root = test
        .ensure_workspace_root(&test.workspace_id, &alice)
        .await
        .expect("ws root");
    let org_id = test.tenant().org_id().expect("org id");
    let seed_node = upload_dav_file(&test, &ws_root.id, "seed-blob.pdf", &alice, 99).await;
    let seed_blob = seed_node.blob_id.expect("blob id");
    seed_ten_thousand_papers(
        &test.database_connection(),
        &org_id,
        &test.workspace_id,
        &ws_root.id,
        &alice,
        &seed_blob,
    )
    .await;

    let mut conn = sqlx::PgConnection::connect(&test.database_connection())
        .await
        .expect("app role connect");
    let mut tx = conn.begin().await.expect("begin");
    sqlx::query(
        "SELECT set_config('fvoci.org', $1, true), set_config('fvoci.system', 'off', true)",
    )
    .bind(&org_id)
    .execute(&mut *tx)
    .await
    .expect("set_config");

    let q_ko = fvoci_analyzer::analyze_query("비공개 협력사 보고서")
        .expect("ko query")
        .tsquery();
    let q_en = fvoci_analyzer::analyze_query("quantum retrieval architecture")
        .expect("en query")
        .tsquery();
    for (label, q_ts, q_raw) in [
        ("KO FTS", &q_ko, "비공개 협력사 보고서"),
        ("EN FTS", &q_en, "quantum retrieval architecture"),
    ] {
        let plan: Vec<String> = sqlx::query_scalar(BENCH_FTS_SQL)
            .bind(q_ts)
            .bind(q_raw)
            .bind(&alice)
            .bind(&test.workspace_id)
            .fetch_all(&mut *tx)
            .await
            .expect("explain fts");
        println!("=== EXPLAIN {label} (200k pages, NOBYPASSRLS) ===");
        for line in &plan {
            println!("{line}");
        }
        assert!(
            plan.first().is_some_and(|l| l.contains("rows=3.00")),
            "{label} must return 3 matching pages: {plan:?}"
        );
    }

    let explain_trgm: Vec<String> = sqlx::query_scalar(BENCH_TRGM_SQL)
        .bind("양자컴퓨팅")
        .bind("%양자컴퓨팅%")
        .bind(&alice)
        .bind(&test.workspace_id)
        .fetch_all(&mut *tx)
        .await
        .expect("explain trgm");
    println!("=== EXPLAIN TRGM (200k pages, NOBYPASSRLS) ===");
    for line in &explain_trgm {
        println!("{line}");
    }
    assert!(
        explain_trgm
            .first()
            .is_some_and(|l| l.contains("rows=3.00")),
        "trgm fallback must return 3 matching pages: {explain_trgm:?}"
    );
    tx.rollback().await.expect("rollback");
    conn.close().await.expect("close");
    test.teardown().await;
}
