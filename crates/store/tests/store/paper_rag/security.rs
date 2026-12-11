//! Blue-Team R1 store regression tests for Wave 25B:
//! - `P0-2`: Multi-workspace member-removal exfiltration & cross-workspace owner scoping
//! - `P1-1`: Fail-closed & tenant-isolated `SECURITY DEFINER` search helpers
//! - `P1-2`: Reverse-UUID batch lock ordering, duplicate keys, pre-auth guest rejection, safe cleanup
//! - `P2-3`: DAV `MOVE` into extractable `.pdf`, `COPY` before ingest, expired `running` job reaping
//! - `P2-6`: Atomic, non-destructive `.bib`/`.ris` batch import using `ParsedBibEntry.item_key`

use fvoci_model::dav::library_item::{
    LibraryAuthor, LibraryVisibility, UpsertLibraryItem, ZoteroItemKey, ZoteroLibraryId,
};
use fvoci_model::paper::{
    CitekeyOrigin, IngestStatus, PaperScope, PaperVisibilityKind, ParsedBibEntry,
};
use fvoci_model::{DiaryMaking, NewDiaryEntry, Workspace, WorkspaceRole, new_id};
use fvoci_store::StoreError;
use fvoci_store::dav::{CopyDavParams, CopyMoveOutcome, MoveDavParams};
use fvoci_store::paper::{NewPaperCitation, prepare_pages_for_storage};

use super::{
    FREE, read_pages_1_to_5, search_hits, set_vis, upload_dav_file, upload_dav_file_ct,
    upsert_simple_item,
};
use crate::common;

pub(super) async fn assert_diary_citation_rejected(test: &common::TestStore, alice: &str) {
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
            actor_role: WorkspaceRole::Member,
        })
        .await;
    assert!(
        matches!(diary_err, Err(StoreError::InvalidInput(_))),
        "expected InvalidInput for diary citation, got {diary_err:?}"
    );
}

async fn make_extra_workspace(test: &common::TestStore, name: &str) -> String {
    let ws = Workspace {
        id: new_id(),
        title: name.to_owned(),
        ..Workspace::default()
    };
    test.create_workspace(&ws).await.expect("create workspace");
    ws.id
}

#[tokio::test]
async fn removed_member_cannot_exfiltrate_previous_workspace_items_or_files_from_another_workspace()
{
    let test = common::setup().await;
    let alice = common::user(&test, "alice_exfil").await;
    let bob = common::user(&test, "bob_exfil").await;
    let w1 = test.workspace_id.clone();
    let w2 = make_extra_workspace(&test, "Second Workspace").await;
    common::works_in(&test, &w1, &alice).await;
    common::works_in(&test, &w1, &bob).await;
    common::works_in(&test, &w2, &alice).await;

    let alice_root = test.ensure_personal_root(&alice).await.expect("root");
    let personal_node = upload_dav_file(&test, &alice_root.id, "proposal.pdf", &alice, 41).await;
    let v1 = prepare_pages_for_storage(&[(1, "초기 공개 초안 문구".to_owned())]);
    assert!(
        test.replace_library_pages(&personal_node.id, &personal_node.etag, &v1)
            .await
            .expect("v1 pages")
    );
    let key = ZoteroItemKey::parse("EXFL2345").expect("key");
    upsert_simple_item(
        &test,
        &alice,
        &key,
        "W1 Shared Proposal",
        Some(personal_node.id.clone()),
    )
    .await;
    let shared = set_vis(&test, &alice, &w1, &key, PaperVisibilityKind::Workspace).await;
    let shared_node_id = shared.updated[0]
        .item
        .dav_node_id
        .clone()
        .expect("shared dav");

    // Remove Alice from W1, then Bob overwrites the shared file in W1 with confidential text.
    test.remove_workspace_member(&w1, &alice, &bob)
        .await
        .expect("remove alice from W1");
    let w1_root = test
        .ensure_workspace_root(&w1, &bob)
        .await
        .expect("w1 root");
    let shared_dir = test
        .resolve_dav_path(&w1_root.id, &["Shared Library"])
        .await
        .expect("resolve")
        .target
        .expect("shared dir");
    let w1_children = test
        .list_dav_children_page(&shared_dir.id, None, 100)
        .await
        .expect("list");
    let shared_name = w1_children
        .iter()
        .find(|n| n.id == shared_node_id)
        .expect("shared node")
        .name
        .clone();
    let updated_node = upload_dav_file(&test, &shared_dir.id, &shared_name, &bob, 42).await;
    assert_eq!(updated_node.id, shared_node_id);
    let secret_pages =
        prepare_pages_for_storage(&[(1, "기밀 급여 장부 일급비밀 데이터".to_owned())]);
    assert!(
        test.replace_library_pages(&updated_node.id, &updated_node.etag, &secret_pages)
            .await
            .expect("secret pages")
    );

    // Querying from W2, Alice MUST NOT see W1's item, search hits, pages, or file,
    // and MUST NOT be able to unshare/delete W1's shared file from W2.
    assert_eq!(search_hits(&test, &alice, &w2, "일급비밀").await.len(), 0);
    let (w2_items, w2_total) = test
        .list_visible_library_items(&alice, &w2, PaperScope::All, 50, 0)
        .await
        .expect("w2 list");
    assert_eq!((w2_items.len(), w2_total), (0, 0));
    assert!(
        test.get_visible_library_item(&alice, &w2, &alice, ZoteroLibraryId::User(1), &key)
            .await
            .expect("get item")
            .is_none()
    );
    assert!(
        test.find_visible_library_item_by_key(&alice, &w2, None, &key)
            .await
            .expect("find item")
            .is_none()
    );
    assert!(
        read_pages_1_to_5(&test, &alice, &w2, &shared_node_id)
            .await
            .is_none()
    );
    assert!(
        test.get_visible_library_dav_node(&alice, &w2, &shared_node_id)
            .await
            .expect("dav node")
            .is_none()
    );
    let cross_unshare = set_vis(&test, &alice, &w2, &key, PaperVisibilityKind::Owner).await;
    assert_eq!(cross_unshare.updated.len(), 0);
    assert_eq!(cross_unshare.not_found, vec!["EXFL2345"]);
    // Verify Bob in W1 still sees the shared file intact.
    assert_eq!(search_hits(&test, &bob, &w1, "일급비밀").await.len(), 1);
    test.teardown().await;
}

#[tokio::test]
async fn paper_search_security_definer_helpers_fail_closed_and_isolate_tenants() {
    let test = common::setup().await;
    let alice = common::user(&test, "alice_sd").await;
    common::works_in(&test, &test.workspace_id, &alice).await;
    let root_a = test.ensure_personal_root(&alice).await.expect("root a");
    let node_a = upload_dav_file(&test, &root_a.id, "org-a.pdf", &alice, 51).await;
    assert!(
        test.replace_library_pages(
            &node_a.id,
            &node_a.etag,
            &prepare_pages_for_storage(&[(1, "오직에이조직고유문서".to_owned())]),
        )
        .await
        .expect("pages a")
    );
    let key_a = ZoteroItemKey::parse("ORGA2345").expect("key");
    upsert_simple_item(
        &test,
        &alice,
        &key_a,
        "오직에이조직고유제목",
        Some(node_a.id.clone()),
    )
    .await;

    let (store_b, ws_b) = common::in_own_space(&test, &alice).await;
    let org_b = store_b.tenant().org_id().expect("org b");
    let root_b = store_b.ensure_personal_root(&alice).await.expect("root b");
    let node_b = upload_dav_file(&store_b, &root_b.id, "org-b.pdf", &alice, 52).await;
    assert!(
        store_b
            .replace_library_pages(
                &node_b.id,
                &node_b.etag,
                &prepare_pages_for_storage(&[(1, "오직비조직고유문서".to_owned())]),
            )
            .await
            .expect("pages b")
    );
    let key_b = ZoteroItemKey::parse("ORGB2345").expect("key b");
    upsert_simple_item(
        &store_b,
        &alice,
        &key_b,
        "오직비조직고유제목",
        Some(node_b.id.clone()),
    )
    .await;

    assert_helpers_fail_closed_and_isolated(
        &test.database_connection(),
        &alice,
        &test.workspace_id,
        &org_b,
        &ws_b,
    )
    .await;
    test.teardown().await;
}

async fn assert_helpers_fail_closed_and_isolated(
    db_url: &str,
    alice: &str,
    ws_a: &str,
    org_b: &str,
    ws_b: &str,
) {
    use sqlx::Connection as _;

    let mut conn = sqlx::PgConnection::connect(db_url).await.expect("connect");
    let mut tx = conn.begin().await.expect("begin");
    for sql in [
        "SELECT count(*) FROM paper_search_pages_fts($1::uuid, $2::uuid, 'all', to_tsquery('simple', '오직에이조직고유문서'), to_tsquery('simple', '오직에이조직고유문서'), '오직에이조직고유문서', 10)",
        "SELECT count(*) FROM paper_search_pages_trgm($1::uuid, $2::uuid, 'all', '%오직에이%', '오직에이', 10)",
        "SELECT count(*) FROM paper_search_items_fts($1::uuid, $2::uuid, 'all', to_tsquery('simple', '오직에이조직고유제목'), to_tsquery('simple', '오직에이조직고유제목'), '오직에이조직고유제목', 10)",
        "SELECT count(*) FROM paper_search_items_trgm($1::uuid, $2::uuid, 'all', '%오직에이%', '오직에이', 10)",
    ] {
        let cnt: i64 = sqlx::query_scalar(sql)
            .bind(alice)
            .bind(ws_a)
            .fetch_one(&mut *tx)
            .await
            .expect("unset fvoci.org query");
        assert_eq!(cnt, 0, "unset fvoci.org must fail closed: {sql}");
    }

    sqlx::query("SELECT set_config('fvoci.org', $1, true)")
        .bind(org_b)
        .execute(&mut *tx)
        .await
        .expect("set org b");
    let cross_pages: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM paper_search_pages_trgm($1::uuid, $2::uuid, 'all', '%오직에이%', '오직에이', 10)",
    )
    .bind(alice)
    .bind(ws_a)
    .fetch_one(&mut *tx)
    .await
    .expect("cross pages");
    let cross_items: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM paper_search_items_trgm($1::uuid, $2::uuid, 'all', '%오직에이%', '오직에이', 10)",
    )
    .bind(alice)
    .bind(ws_a)
    .fetch_one(&mut *tx)
    .await
    .expect("cross items");
    let own_pages: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM paper_search_pages_trgm($1::uuid, $2::uuid, 'all', '%오직비%', '오직비', 10)",
    )
    .bind(alice)
    .bind(ws_b)
    .fetch_one(&mut *tx)
    .await
    .expect("own pages");
    assert_eq!(
        (cross_pages, cross_items, own_pages),
        (0, 0, 1),
        "org B must not read org A rows via paper_search helpers"
    );
    tx.rollback().await.expect("rollback");
    conn.close().await.expect("close");
}

#[tokio::test]
async fn batch_visibility_handles_reverse_uuids_duplicate_keys_guest_rejection_and_safe_cleanup() {
    let test = common::setup().await;
    let alice = common::user(&test, "alice_batch").await;
    let carol = common::user(&test, "carol_guest_vis").await;
    common::works_in(&test, &test.workspace_id, &alice).await;
    let guest_ws = make_extra_workspace(&test, "Fresh Guest Workspace").await;
    common::works_in(&test, &guest_ws, &alice).await;
    common::works_in(&test, &guest_ws, &carol).await;
    test.change_workspace_role(
        &guest_ws,
        &carol,
        (WorkspaceRole::Member, WorkspaceRole::Guest),
        &alice,
    )
    .await
    .expect("demote carol");

    let alice_root = test.ensure_personal_root(&alice).await.expect("root");
    let n1 = upload_dav_file(&test, &alice_root.id, "batch-1.pdf", &alice, 61).await;
    let n2 = upload_dav_file(&test, &alice_root.id, "batch-2.pdf", &alice, 62).await;
    let k1 = ZoteroItemKey::parse("BAT12345").expect("k1");
    let k2 = ZoteroItemKey::parse("BAT23456").expect("k2");
    upsert_simple_item(&test, &alice, &k1, "Batch Paper 1", Some(n1.id.clone())).await;
    upsert_simple_item(&test, &alice, &k2, "Batch Paper 2", Some(n2.id.clone())).await;

    // 1. Reverse order batch [k2, k1] shares and unshares without LockRank panic.
    let shared = test
        .batch_set_library_visibility(
            &alice,
            &test.workspace_id,
            &[
                (ZoteroLibraryId::User(1), k2.clone()),
                (ZoteroLibraryId::User(1), k1.clone()),
            ],
            PaperVisibilityKind::Workspace,
            100 * 1024 * 1024,
        )
        .await
        .expect("reverse batch share");
    assert_eq!(shared.updated.len(), 2);
    let unshared = test
        .batch_set_library_visibility(
            &alice,
            &test.workspace_id,
            &[
                (ZoteroLibraryId::User(1), k2.clone()),
                (ZoteroLibraryId::User(1), k1.clone()),
            ],
            PaperVisibilityKind::Owner,
            100 * 1024 * 1024,
        )
        .await
        .expect("reverse batch unshare");
    assert_eq!(unshared.updated.len(), 2);

    // 2. Duplicate keys [k1, k1] deduplicate cleanly and NEVER unlink dav_node_id.
    let dup_share = test
        .batch_set_library_visibility(
            &alice,
            &test.workspace_id,
            &[
                (ZoteroLibraryId::User(1), k1.clone()),
                (ZoteroLibraryId::User(1), k1.clone()),
            ],
            PaperVisibilityKind::Workspace,
            100 * 1024 * 1024,
        )
        .await
        .expect("dup share");
    assert_eq!(dup_share.updated.len(), 1);
    let dup_unshare = test
        .batch_set_library_visibility(
            &alice,
            &test.workspace_id,
            &[
                (ZoteroLibraryId::User(1), k1.clone()),
                (ZoteroLibraryId::User(1), k1.clone()),
            ],
            PaperVisibilityKind::Owner,
            100 * 1024 * 1024,
        )
        .await
        .expect("dup unshare");
    assert_eq!(dup_unshare.updated.len(), 1);
    assert_eq!(
        dup_unshare.updated[0].item.dav_node_id.as_deref(),
        Some(n1.id.as_str()),
        "duplicate key unshare must preserve personal dav_node_id"
    );

    assert_guest_rejected_before_workspace_root(&test, &carol, &guest_ws).await;
    assert_safe_workspace_cleanup_on_unshare(&test, &alice, &k1).await;
    test.teardown().await;
}

async fn assert_guest_rejected_before_workspace_root(
    test: &common::TestStore,
    carol: &str,
    guest_ws: &str,
) {
    use sqlx::Connection as _;

    let carol_key = ZoteroItemKey::parse("GST12345").expect("carol key");
    upsert_simple_item(test, carol, &carol_key, "Carol Paper", None).await;
    let guest_err = test
        .batch_set_library_visibility(
            carol,
            guest_ws,
            &[(ZoteroLibraryId::User(1), carol_key)],
            PaperVisibilityKind::Workspace,
            100 * 1024 * 1024,
        )
        .await;
    assert!(
        matches!(guest_err, Err(StoreError::NotFound(_))),
        "{guest_err:?}"
    );
    let org_id = test.tenant().org_id().expect("org id");
    let mut conn = sqlx::PgConnection::connect(&test.database_connection())
        .await
        .expect("conn");
    let mut tx = conn.begin().await.expect("tx");
    sqlx::query("SELECT set_config('fvoci.org', $1, true)")
        .bind(&org_id)
        .execute(&mut *tx)
        .await
        .expect("set org");
    let root_count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM dav_nodes WHERE root_kind = 'workspace' AND workspace_id = $1::uuid",
    )
    .bind(guest_ws)
    .fetch_one(&mut *tx)
    .await
    .expect("root count");
    assert_eq!(
        root_count, 0,
        "guest rejection must not create workspace DAV root"
    );
    tx.rollback().await.expect("rollback");
    conn.close().await.expect("close");
}

async fn assert_safe_workspace_cleanup_on_unshare(
    test: &common::TestStore,
    alice: &str,
    k1: &ZoteroItemKey,
) {
    let ws_root = test
        .ensure_workspace_root(&test.workspace_id, alice)
        .await
        .expect("ws root");
    let manual_pdf = upload_dav_file(test, &ws_root.id, "manual-report.pdf", alice, 63).await;
    let k_manual = ZoteroItemKey::parse("MAN12345").expect("k_manual");
    test.upsert_library_item(&UpsertLibraryItem {
        owner_id: alice.to_owned(),
        library_id: ZoteroLibraryId::User(1),
        item_key: k_manual.clone(),
        visibility: LibraryVisibility::Workspace(test.workspace_id.clone()),
        title: Some("Manual Workspace Report".to_owned()),
        authors: None,
        year: Some(2026),
        doi: None,
        venue: None,
        citekey: None,
        dav_node_id: Some(manual_pdf.id.clone()),
    })
    .await
    .expect("manual item");
    set_vis(
        test,
        alice,
        &test.workspace_id,
        &k_manual,
        PaperVisibilityKind::Owner,
    )
    .await;
    assert!(
        test.get_dav_node(&manual_pdf.id)
            .await
            .expect("get")
            .is_some(),
        "manual workspace file outside Shared Library must survive unshare"
    );

    let shared_one = set_vis(
        test,
        alice,
        &test.workspace_id,
        k1,
        PaperVisibilityKind::Workspace,
    )
    .await;
    let shared_node_id = shared_one.updated[0]
        .item
        .dav_node_id
        .clone()
        .expect("shared node");
    let k_ref = ZoteroItemKey::parse("REF12345").expect("k_ref");
    test.upsert_library_item(&UpsertLibraryItem {
        owner_id: alice.to_owned(),
        library_id: ZoteroLibraryId::User(1),
        item_key: k_ref,
        visibility: LibraryVisibility::Workspace(test.workspace_id.clone()),
        title: Some("Second Ref To Shared Node".to_owned()),
        authors: None,
        year: Some(2026),
        doi: None,
        venue: None,
        citekey: None,
        dav_node_id: Some(shared_node_id.clone()),
    })
    .await
    .expect("ref item");
    set_vis(
        test,
        alice,
        &test.workspace_id,
        k1,
        PaperVisibilityKind::Owner,
    )
    .await;
    assert!(
        test.get_dav_node(&shared_node_id)
            .await
            .expect("get")
            .is_some(),
        "Shared Library node still referenced by another item must not be deleted"
    );
}

#[tokio::test]
async fn dav_move_into_pdf_copy_unextracted_and_expired_running_job_reaping() {
    let test = common::setup().await;
    let alice = common::user(&test, "alice_move_reap").await;
    let root = test.ensure_personal_root(&alice).await.expect("root");

    // 1. MOVE draft.tmp -> promoted.pdf enqueues a pending ingest job.
    let tmp = upload_dav_file_ct(
        &test,
        &root.id,
        "draft.tmp",
        "application/octet-stream",
        &alice,
        71,
    )
    .await;
    assert_eq!(
        test.get_library_ingest_info(&tmp.id)
            .await
            .expect("tmp info")
            .status,
        IngestStatus::None
    );
    let moved = test
        .move_dav_subtree(MoveDavParams {
            source_id: &tmp.id,
            dest_parent_id: &root.id,
            dest_name: "promoted.pdf",
            overwrite: true,
            actor_id: &alice,
            guard: FREE,
        })
        .await
        .expect("move tmp to pdf");
    assert!(matches!(moved, CopyMoveOutcome::Done { .. }));
    assert_eq!(
        test.get_library_ingest_info(&tmp.id)
            .await
            .expect("promoted info")
            .status,
        IngestStatus::Pending
    );

    // 2. COPY unextracted PDF enqueues a pending ingest job on the destination copy.
    let unextracted = upload_dav_file(&test, &root.id, "unextracted.pdf", &alice, 72).await;
    let CopyMoveOutcome::Done { node: copied, .. } = test
        .copy_dav_subtree(CopyDavParams {
            source_id: &unextracted.id,
            dest_parent_id: &root.id,
            dest_name: "copied.pdf",
            actor_id: &alice,
            depth_zero: false,
            overwrite: true,
            storage_cap: 100 * 1024 * 1024,
            guard: FREE,
        })
        .await
        .expect("copy unextracted")
    else {
        panic!("expected CopyMoveOutcome::Done");
    };
    assert_eq!(
        test.get_library_ingest_info(&copied.id)
            .await
            .expect("copied info")
            .status,
        IngestStatus::Pending
    );

    // 3. Expired running job at attempts == max_attempts (5) is reaped to dead_letter.
    let now = test.now_millis();
    for attempt in 1..=5_i64 {
        let claim_at = now + attempt * 100_000;
        let jobs = test
            .claim_library_ingest_jobs(claim_at, claim_at + 10_000, 10)
            .await
            .expect("claim");
        assert!(
            jobs.iter().any(|j| j.dav_node_id == tmp.id
                && j.attempts == i32::try_from(attempt).expect("small attempt")),
            "attempt {attempt}: {jobs:?}"
        );
    }
    let after = test
        .claim_library_ingest_jobs(now + 1_000_000, now + 1_010_000, 10)
        .await
        .expect("reap claim");
    assert!(after.iter().all(|j| j.dav_node_id != tmp.id));
    assert_eq!(
        test.get_library_ingest_info(&tmp.id)
            .await
            .expect("reaped")
            .status,
        IngestStatus::DeadLetter
    );
    test.teardown().await;
}

#[tokio::test]
async fn batch_import_bibliography_is_atomic_non_destructive_and_uses_parsed_item_key() {
    let test = common::setup().await;
    let alice = common::user(&test, "alice_bib_atomic").await;
    common::works_in(&test, &test.workspace_id, &alice).await;
    let root = test.ensure_personal_root(&alice).await.expect("root");
    let pdf = upload_dav_file(&test, &root.id, "linked.pdf", &alice, 81).await;

    let first_entry = ParsedBibEntry {
        item_key: ZoteroItemKey::parse("K2345678").expect("key"),
        title: Some("Original Title".to_owned()),
        authors: Some(vec![LibraryAuthor {
            family: Some("Kim".to_owned()),
            given: Some("Jisu".to_owned()),
            literal: None,
        }]),
        year: Some(2025),
        doi: Some("10.1000/non-destructive".to_owned()),
        venue: Some("ACL".to_owned()),
        citekey: Some("kim2025".to_owned()),
        citekey_origin: CitekeyOrigin::Source,
    };
    let r1 = test
        .batch_import_bibliography_items(
            &alice,
            &test.workspace_id,
            PaperVisibilityKind::Owner,
            &[first_entry],
        )
        .await
        .expect("first import");
    assert_eq!((r1.imported, r1.updated, r1.skipped), (1, 0, 0));
    assert_eq!(r1.items[0].item.item_key.as_str(), "K2345678");

    // Link a PDF to the imported item.
    test.upsert_library_item(&UpsertLibraryItem {
        owner_id: alice.clone(),
        library_id: ZoteroLibraryId::User(1),
        item_key: ZoteroItemKey::parse("K2345678").expect("key"),
        visibility: LibraryVisibility::Owner,
        title: Some("Original Title".to_owned()),
        authors: r1.items[0].item.authors.clone(),
        year: Some(2025),
        doi: Some("10.1000/non-destructive".to_owned()),
        venue: Some("ACL".to_owned()),
        citekey: Some("kim2025".to_owned()),
        dav_node_id: Some(pdf.id.clone()),
    })
    .await
    .expect("link pdf");

    // Re-import sparse update matching by DOI: existing authors/year/venue/citekey/dav_node_id MUST survive!
    let sparse_update = ParsedBibEntry {
        item_key: ZoteroItemKey::parse("M2345678").expect("other key"),
        title: Some("Refined Title".to_owned()),
        authors: None,
        year: None,
        doi: Some("10.1000/non-destructive".to_owned()),
        venue: None,
        citekey: None,
        citekey_origin: CitekeyOrigin::Source,
    };
    let r2 = test
        .batch_import_bibliography_items(
            &alice,
            &test.workspace_id,
            PaperVisibilityKind::Owner,
            &[sparse_update],
        )
        .await
        .expect("sparse update");
    assert_eq!((r2.imported, r2.updated, r2.skipped), (0, 1, 0));
    let merged = &r2.items[0].item;
    assert_eq!(merged.item_key.as_str(), "K2345678");
    assert_eq!(merged.title.as_deref(), Some("Refined Title"));
    assert_eq!(merged.authors.as_ref().map(Vec::len), Some(1));
    assert_eq!(merged.year, Some(2025));
    assert_eq!(merged.venue.as_deref(), Some("ACL"));
    assert_eq!(merged.citekey.as_deref(), Some("kim2025"));
    assert_eq!(merged.dav_node_id.as_deref(), Some(pdf.id.as_str()));
    test.teardown().await;
}

const BENCH_INNER_FTS_SQL: &str = "EXPLAIN (ANALYZE, BUFFERS) \
     WITH candidates AS MATERIALIZED ( \
         SELECT p.org_id, p.dav_node_id, p.page_number \
         FROM library_pages AS p \
         JOIN dav_nodes AS n ON n.org_id = p.org_id AND n.id = p.dav_node_id \
         WHERE p.org_id = $1::uuid AND p.search_vector @@ $2::tsquery \
           AND NOT n.is_metadata_hidden AND n.kind = 'resource' \
           AND ((n.root_kind = 'personal' AND n.owner_id = $4::uuid) \
                OR (n.root_kind = 'workspace' AND n.workspace_id = $5::uuid)) \
         LIMIT 400 \
     ), \
     ranked AS ( \
         SELECT c.*, ts_rank('{0.1, 0.2, 0.4, 1.0}', p.search_vector, $2::tsquery, 32)::double precision AS fts_rank \
         FROM candidates AS c \
         JOIN library_pages AS p ON p.org_id = c.org_id AND p.dav_node_id = c.dav_node_id AND p.page_number = c.page_number \
         ORDER BY fts_rank DESC, c.page_number ASC LIMIT 80 \
     ) \
     SELECT r.dav_node_id, r.page_number, \
            (1.0 + r.fts_rank + 0.05 * word_similarity($3, left(p.content_text, 4096))::double precision) AS score \
     FROM ranked AS r \
     JOIN library_pages AS p ON p.org_id = r.org_id AND p.dav_node_id = r.dav_node_id AND p.page_number = r.page_number \
     ORDER BY score DESC, r.page_number ASC LIMIT 20";

const BENCH_INNER_TRGM_SQL: &str = "EXPLAIN (ANALYZE, BUFFERS) \
     WITH candidates AS MATERIALIZED ( \
         SELECT p.org_id, p.dav_node_id, p.page_number \
         FROM library_pages AS p \
         JOIN dav_nodes AS n ON n.org_id = p.org_id AND n.id = p.dav_node_id \
         WHERE p.org_id = $1::uuid AND p.content_text ILIKE $3 \
           AND NOT n.is_metadata_hidden AND n.kind = 'resource' \
           AND ((n.root_kind = 'personal' AND n.owner_id = $4::uuid) \
                OR (n.root_kind = 'workspace' AND n.workspace_id = $5::uuid)) \
         LIMIT 80 \
     ) \
     SELECT c.dav_node_id, c.page_number, \
            (0.25 * GREATEST(word_similarity($2, left(p.content_text, 4096))::double precision, 0.01)) AS score \
     FROM candidates AS c \
     JOIN library_pages AS p ON p.org_id = c.org_id AND p.dav_node_id = c.dav_node_id AND p.page_number = c.page_number \
     ORDER BY score DESC, c.page_number ASC LIMIT 20";

pub(super) async fn read_pg_scan_stats(conn: &mut sqlx::PgConnection) -> (i64, i64, i64) {
    let _: () = sqlx::query_scalar("SELECT pg_stat_force_next_flush()")
        .fetch_one(&mut *conn)
        .await
        .expect("flush stats");
    let fts_idx: i64 = sqlx::query_scalar(
        "SELECT COALESCE(idx_scan, 0) FROM pg_stat_user_indexes \
         WHERE indexrelname = 'library_pages_search_vector_gin_idx'",
    )
    .fetch_one(&mut *conn)
    .await
    .expect("fts idx_scan");
    let trgm_idx: i64 = sqlx::query_scalar(
        "SELECT COALESCE(idx_scan, 0) FROM pg_stat_user_indexes \
         WHERE indexrelname = 'library_pages_content_trgm_gin_idx'",
    )
    .fetch_one(&mut *conn)
    .await
    .expect("trgm idx_scan");
    let seq: i64 = sqlx::query_scalar(
        "SELECT COALESCE(seq_scan, 0) FROM pg_stat_user_tables WHERE relname = 'library_pages'",
    )
    .fetch_one(&mut *conn)
    .await
    .expect("seq_scan");
    (fts_idx, trgm_idx, seq)
}

#[expect(
    clippy::print_stdout,
    reason = "explicit --ignored --nocapture EXPLAIN benchmark output"
)]
pub(super) async fn explain_via_app_role(
    db_url: &str,
    org_id: &str,
    alice: &str,
    workspace_id: &str,
    q_ko: &str,
    q_en: &str,
) {
    use sqlx::Connection as _;

    let mut conn = sqlx::PgConnection::connect(db_url)
        .await
        .expect("app role connect");
    let mut tx = conn.begin().await.expect("begin");
    sqlx::query(
        "SELECT set_config('fvoci.org', $1, true), set_config('fvoci.system', 'off', true)",
    )
    .bind(org_id)
    .execute(&mut *tx)
    .await
    .expect("set_config");
    for (label, q_ts, q_raw) in [
        ("KO FTS", q_ko, "비공개 협력사 보고서"),
        ("EN FTS", q_en, "quantum retrieval architecture"),
    ] {
        let plan: Vec<String> = sqlx::query_scalar(
            "EXPLAIN (ANALYZE, BUFFERS) SELECT * FROM \
             paper_search_pages_fts($1::uuid, $2::uuid, 'all', $3::tsquery, $3::tsquery, $4, 20)",
        )
        .bind(alice)
        .bind(workspace_id)
        .bind(q_ts)
        .bind(q_raw)
        .fetch_all(&mut *tx)
        .await
        .expect("explain fts via helper");
        let joined = plan.join("\n");
        println!("=== EXPLAIN {label} via paper_search_pages_fts (NOBYPASSRLS) ===\n{joined}");
        assert!(joined.contains("rows=3.00"), "{label}: {joined}");
        assert!(!joined.contains("Seq Scan"), "{label}: {joined}");
    }
    let trgm_plan: Vec<String> = sqlx::query_scalar(
        "EXPLAIN (ANALYZE, BUFFERS) SELECT * FROM \
         paper_search_pages_trgm($1::uuid, $2::uuid, 'all', $3, $4, 20)",
    )
    .bind(alice)
    .bind(workspace_id)
    .bind("%양자컴퓨팅%")
    .bind("양자컴퓨팅")
    .fetch_all(&mut *tx)
    .await
    .expect("explain trgm via helper");
    let trgm_joined = trgm_plan.join("\n");
    println!("=== EXPLAIN TRGM via paper_search_pages_trgm (NOBYPASSRLS) ===\n{trgm_joined}");
    assert!(trgm_joined.contains("rows=3.00"), "TRGM: {trgm_joined}");
    assert!(!trgm_joined.contains("Seq Scan"), "TRGM: {trgm_joined}");
    tx.commit().await.expect("commit");
    conn.close().await.expect("close");
}

#[expect(
    clippy::print_stdout,
    reason = "explicit --ignored --nocapture EXPLAIN benchmark output"
)]
pub(super) async fn assert_inner_gin_plans(
    owner_conn: &mut sqlx::PgConnection,
    org_id: &str,
    alice: &str,
    workspace_id: &str,
    q_ko: &str,
    q_en: &str,
) {
    for (label, sql, a, b) in [
        (
            "INNER KO FTS",
            BENCH_INNER_FTS_SQL,
            q_ko,
            "비공개 협력사 보고서",
        ),
        (
            "INNER EN FTS",
            BENCH_INNER_FTS_SQL,
            q_en,
            "quantum retrieval architecture",
        ),
        (
            "INNER TRGM",
            BENCH_INNER_TRGM_SQL,
            "양자컴퓨팅",
            "%양자컴퓨팅%",
        ),
    ] {
        let plan: Vec<String> = sqlx::query_scalar(sql)
            .bind(org_id)
            .bind(a)
            .bind(b)
            .bind(alice)
            .bind(workspace_id)
            .fetch_all(&mut *owner_conn)
            .await
            .expect("explain inner");
        let joined = plan.join("\n");
        println!("=== EXPLAIN {label} (200k pages, SECURITY DEFINER inner plan) ===\n{joined}");
        assert!(!joined.contains("Seq Scan"), "{label}: {joined}");
        assert!(joined.contains("Bitmap Index Scan"), "{label}: {joined}");
        assert!(joined.contains("rows=3.00"), "{label}: {joined}");
    }
}
