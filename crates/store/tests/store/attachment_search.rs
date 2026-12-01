//! Integration tests for attachment `search_text`, `file_refs.in_block` GC/search
//! separation, version-update `search_outbox` enqueueing, and DB `search_text` matching
//! (on both SQLite and PostgreSQL).

use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use fvoci_model::{
    Block, BlockPatch, BlockType, Body, BodyChange, Container, ContainerKind, ContainerVisibility,
    FileRecord, JsonMap, new_id,
};
use fvoci_store::{
    DbType, RestoredCopy, SearchDocument, SearchTarget, Store, Tenant, TextFound, TextSearch,
    VersionAdded, VersionRestored,
};
use serde_json::json;

use crate::common;

const EMPTY_IDS: [String; 0] = [];
const EMPTY_DOCS: [SearchDocument; 0] = [];
const EMPTY_CHANGES: [(SearchTarget, String); 0] = [];

fn file_body(text: &str, file_ids: &[&str]) -> Body {
    let mut content = vec![json!({
        "type": "paragraph",
        "content": [{"type": "text", "text": text}],
    })];
    for file_id in file_ids {
        content.push(json!({
            "type": "file",
            "attrs": {"fileId": file_id},
        }));
    }
    Body::parse(json!({"type": "doc", "content": content}))
        .expect("valid body")
        .expect("non-empty body")
}

fn plain_body(text: &str) -> Body {
    Body::parse(json!({
        "type": "doc",
        "content": [{"type": "paragraph", "content": [{"type": "text", "text": text}]}]
    }))
    .expect("valid body")
    .expect("non-empty body")
}

async fn save_doc_file(
    store: &Store,
    org_id: &str,
    container_id: &str,
    stored_name: &str,
    original_name: &str,
    extension: &str,
    search_text: &str,
) -> FileRecord {
    let secret = new_id().replace('-', "");
    let record = FileRecord {
        id: new_id(),
        container_id: container_id.to_owned(),
        stored_name: stored_name.to_owned(),
        created_at: 1_000,
        path: format!("{org_id}/{container_id}/{secret}"),
        name: original_name.to_owned(),
        extension: extension.to_owned(),
        size: 128,
        search_text: search_text.to_owned(),
        ..FileRecord::default()
    };
    store
        .save_file_record(&record)
        .await
        .expect("file record saved");
    record
}

async fn insert_card_with_files(
    store: &Store,
    board_id: &str,
    user_id: &str,
    title: &str,
    body_text: &str,
    file_ids: &[&str],
) -> Block {
    let mut card = Block {
        id: new_id(),
        container_id: board_id.to_owned(),
        block_type: BlockType::Card,
        title: title.to_owned(),
        body: Some(file_body(body_text, file_ids)),
        ..Block::default()
    };
    store
        .insert_block(&mut card, user_id)
        .await
        .expect("card inserted");
    card
}

async fn insert_sidebar_attachment(
    store: &Store,
    board_id: &str,
    card_id: &str,
    user_id: &str,
    file: &FileRecord,
) -> Block {
    let mut fields = JsonMap::new();
    fields.insert("fileId".to_owned(), json!(file.stored_name));
    fields.insert("name".to_owned(), json!(file.name));
    let mut attachment = Block {
        id: new_id(),
        container_id: board_id.to_owned(),
        parent_id: card_id.to_owned(),
        block_type: BlockType::Attachment,
        fields,
        ..Block::default()
    };
    store
        .insert_block(&mut attachment, user_id)
        .await
        .expect("attachment inserted");
    attachment
}

async fn run_text_search(store: &Store, workspace_id: &str, words: &[&str]) -> Vec<String> {
    let owned: Vec<String> = words.iter().map(|w| (*w).to_owned()).collect();
    let begun = AtomicBool::new(false);
    let found = store
        .search_text(
            &TextSearch {
                workspace_id,
                containers: None,
                kind: None,
                words: &owned,
                begun: &begun,
            },
            0,
            50,
            Instant::now() + Duration::from_secs(10),
        )
        .await
        .expect("search_text succeeds");
    match found {
        TextFound::Ids(ids) => ids,
        TextFound::OutOfTime => panic!("search_text timed out"),
    }
}

async fn settle_outbox(store: &Store) -> Vec<(SearchTarget, String)> {
    let changes = store
        .due_search_changes(i64::MAX, 1_000)
        .await
        .expect("due changes");
    let mut listed = Vec::with_capacity(changes.len());
    for change in changes {
        listed.push((change.target, change.id.clone()));
        assert!(
            store
                .settle_search_change(&change)
                .await
                .expect("settle change"),
            "change should settle: {change:?}"
        );
    }
    listed.sort_by(|a, b| a.1.cmp(&b.1));
    listed
}

async fn setup_board_and_files(
    store: &Store,
    username: &str,
) -> (
    String,
    String,
    String,
    Container,
    FileRecord,
    FileRecord,
    FileRecord,
) {
    let org_id = store.tenant().org_id().expect("org id");
    let user_id = common::user(store, username).await;
    let workspace_id = common::workspace(store).await;
    let board = common::create_test_boards(store, &workspace_id, &user_id, 1)
        .await
        .remove(0);
    let hwpx = save_doc_file(
        store,
        &org_id,
        &board.id,
        "doc1.hwpx",
        "계약서.hwpx",
        ".hwpx",
        "초판본문 계약특약조항",
    )
    .await;
    let pdf = save_doc_file(
        store,
        &org_id,
        &board.id,
        "budget.pdf",
        "연간예산안.pdf",
        ".pdf",
        "",
    )
    .await;
    let side_hwp = save_doc_file(
        store,
        &org_id,
        &board.id,
        "side.hwp",
        "별첨규정.hwp",
        ".hwp",
        "별첨초판문구",
    )
    .await;
    (org_id, user_id, workspace_id, board, hwpx, pdf, side_hwp)
}

async fn assert_finds_card(store: &Store, workspace_id: &str, words: &[&str], card_id: &str) {
    assert_eq!(
        run_text_search(store, workspace_id, words).await,
        [card_id],
        "expected {card_id} for {words:?}"
    );
}

async fn assert_outbox_block(store: &Store, block_id: &str) {
    assert_eq!(
        settle_outbox(store).await,
        [(SearchTarget::Block, block_id.to_owned())],
        "expected outbox entry for {block_id}"
    );
}

async fn promote_version(
    store: &Store,
    org_id: &str,
    target: &FileRecord,
    base: i64,
    search_text: &str,
    user_id: &str,
) {
    let upload_name = format!("v{}_{}", base + 1, target.stored_name);
    let next = save_doc_file(
        store,
        org_id,
        &target.container_id,
        &upload_name,
        &upload_name,
        &target.extension,
        search_text,
    )
    .await;
    let added = store
        .add_file_version(
            &target.container_id,
            &target.stored_name,
            base,
            &next.stored_name,
            user_id,
        )
        .await
        .expect("add_file_version");
    assert!(matches!(added, VersionAdded::Written(_)), "{added:?}");
}

#[tokio::test]
async fn attachment_search_indexes_documents_and_enqueues_outbox_on_version_changes() {
    let test = common::setup().await;
    let store = &test.store;
    store.keep_search_outbox();
    let (org_id, user_id, workspace_id, board, hwpx, pdf, side_hwp) =
        setup_board_and_files(store, "attsearch").await;

    let card = insert_card_with_files(
        store,
        &board.id,
        &user_id,
        "프로젝트 카드",
        "카드 기본 본문",
        &[&hwpx.stored_name, &pdf.stored_name],
    )
    .await;
    insert_sidebar_attachment(store, &board.id, &card.id, &user_id, &side_hwp).await;

    let docs = store
        .search_documents(&[card.id.as_str()])
        .await
        .expect("search_documents");
    assert_eq!(docs.len(), 1, "one card document");
    assert_eq!(docs[0].body_text(), "카드 기본 본문");
    assert_eq!(docs[0].attachments.len(), 3, "three active attachments");
    assert!(docs[0].text.contains("[계약서.hwpx] 초판본문 계약특약조항"));
    assert!(docs[0].text.contains("[연간예산안.pdf]"));
    assert!(docs[0].text.contains("[별첨규정.hwp] 별첨초판문구"));

    assert_finds_card(store, &workspace_id, &["계약특약조항"], &card.id).await;
    assert_finds_card(store, &workspace_id, &["연간예산안"], &card.id).await;
    assert_finds_card(store, &workspace_id, &["별첨초판문구"], &card.id).await;
    assert_finds_card(
        store,
        &workspace_id,
        &["프로젝트", "계약특약조항"],
        &card.id,
    )
    .await;
    settle_outbox(store).await;

    // New version of body `.hwpx` updates search_text and enqueues referencing card.
    promote_version(store, &org_id, &hwpx, 1, "개정판신규특약", &user_id).await;
    assert_outbox_block(store, &card.id).await;
    assert_finds_card(store, &workspace_id, &["개정판신규특약"], &card.id).await;
    assert_eq!(
        run_text_search(store, &workspace_id, &["계약특약조항"]).await,
        EMPTY_IDS
    );

    // New version of child sidebar `.hwp` also enqueues parent card.
    promote_version(store, &org_id, &side_hwp, 1, "별첨개정문구", &user_id).await;
    assert_outbox_block(store, &card.id).await;
    assert_finds_card(store, &workspace_id, &["별첨개정문구"], &card.id).await;

    // Restoring v1 updates search_text and enqueues parent card again.
    let restored_path = format!("{org_id}/{}/restoredsecret1", board.id);
    store
        .mark_writing(&restored_path, 2_000)
        .await
        .expect("mark_writing");
    let restored = store
        .restore_file_version(
            &board.id,
            &hwpx.stored_name,
            2,
            RestoredCopy {
                from: 1,
                path: &restored_path,
                by: &user_id,
                search_text: "복원된초판특약",
            },
        )
        .await
        .expect("restore_file_version");
    assert!(
        matches!(restored, VersionRestored::Written(_)),
        "{restored:?}"
    );
    assert_outbox_block(store, &card.id).await;
    assert_finds_card(store, &workspace_id, &["복원된초판특약"], &card.id).await;

    test.teardown().await;
}

#[tokio::test]
async fn attachment_in_block_separation_keeps_gc_protection_while_excluding_from_search() {
    let test = common::setup().await;
    let store = &test.store;
    store.keep_search_outbox();
    let (org_id, user_id, workspace_id, board, hwpx, _, side_hwp) =
        setup_board_and_files(store, "inblock").await;

    let card = insert_card_with_files(
        store,
        &board.id,
        &user_id,
        "본문 카드",
        "카드 본문",
        &[&hwpx.stored_name],
    )
    .await;
    let attachment =
        insert_sidebar_attachment(store, &board.id, &card.id, &user_id, &side_hwp).await;

    // Snapshot a body_version while the card shows `hwpx`, then remove `hwpx` from body.
    store
        .keep_body_version(&card.id)
        .await
        .expect("body version kept");
    store
        .patch_block(
            &card.id,
            &BlockPatch {
                body: BodyChange::Set(plain_body("첨부 제거 후 본문")),
                ..BlockPatch::default()
            },
            &user_id,
        )
        .await
        .expect("card body cleared");
    settle_outbox(store).await;

    // Removed attachment vanishes from search while `in_block = false` protects it from GC.
    assert_eq!(
        run_text_search(store, &workspace_id, &["계약특약조항"]).await,
        EMPTY_IDS
    );
    assert_eq!(
        run_text_search(store, &workspace_id, &["계약서"]).await,
        EMPTY_IDS
    );
    let collected = store
        .collect_unreferenced_files(i64::MAX)
        .await
        .expect("collect unreferenced");
    assert!(
        !collected.iter().any(|f| f.stored_name == hwpx.stored_name),
        "body_versions history ref (`in_block = false`) must still protect file from GC"
    );
    assert!(
        store
            .get_file_record(&board.id, &hwpx.stored_name)
            .await
            .is_ok()
    );

    // Updating a history-only (`in_block = false`) file must not enqueue the card.
    promote_version(store, &org_id, &hwpx, 1, "과거버전갱신", &user_id).await;
    assert_eq!(settle_outbox(store).await, EMPTY_CHANGES);

    // Trashing & restoring the child sidebar attachment notifies parent card and updates search.
    store
        .delete_block(&attachment.id, &user_id)
        .await
        .expect("attachment trashed");
    assert_outbox_block(store, &card.id).await;
    assert_eq!(
        run_text_search(store, &workspace_id, &["별첨초판문구"]).await,
        EMPTY_IDS
    );

    store
        .undelete_block(&attachment.id, &user_id)
        .await
        .expect("attachment restored");
    assert_outbox_block(store, &card.id).await;
    assert_finds_card(store, &workspace_id, &["별첨초판문구"], &card.id).await;

    test.teardown().await;
}

async fn seed_second_org_attachment_card(store: &Store) -> (Store, String, String) {
    let user_b = common::user(&store.scoped(Tenant::Unset), "iso_b").await;
    let started_b = store
        .system()
        .start_organization(&user_b, "Org B", 10)
        .await
        .expect("org b");
    let store_b = store.for_org(&started_b.org_id).expect("store b");
    let mut board_b = Container {
        id: new_id(),
        workspace_id: started_b.workspace_id.clone(),
        kind: ContainerKind::Board,
        title: "Board B".to_owned(),
        visibility: ContainerVisibility::Open,
        ..Container::default()
    };
    store_b
        .insert_container(&mut board_b, &user_b)
        .await
        .expect("board b");
    let file_b = save_doc_file(
        &store_b,
        &started_b.org_id,
        &board_b.id,
        "secret_b.hwpx",
        "타조직문서.hwpx",
        ".hwpx",
        "타조직비밀키워드",
    )
    .await;
    let card_b = insert_card_with_files(
        &store_b,
        &board_b.id,
        &user_b,
        "Org B Card",
        "B body",
        &[&file_b.stored_name],
    )
    .await;
    (store_b, started_b.workspace_id, card_b.id)
}

#[tokio::test]
async fn attachment_search_enforces_template_and_organization_isolation() {
    let test = common::setup().await;
    let store = &test.store;
    let org_a = store.tenant().org_id().expect("org a");
    let user_a = common::user(store, "iso_a").await;
    let ws_a = common::workspace(store).await;
    let board_a = common::create_test_boards(store, &ws_a, &user_a, 1)
        .await
        .remove(0);

    let tpl_file = save_doc_file(
        store,
        &org_a,
        &board_a.id,
        "tpl.hwpx",
        "템플릿문서.hwpx",
        ".hwpx",
        "템플릿전용키워드",
    )
    .await;
    let mut tpl_fields = JsonMap::new();
    tpl_fields.insert("isTemplate".to_owned(), json!(true));
    let mut tpl_card = Block {
        id: new_id(),
        container_id: board_a.id.clone(),
        block_type: BlockType::Card,
        title: "템플릿 카드".to_owned(),
        fields: tpl_fields,
        body: Some(file_body("본문", &[&tpl_file.stored_name])),
        ..Block::default()
    };
    store
        .insert_block(&mut tpl_card, &user_a)
        .await
        .expect("template card inserted");
    assert_eq!(
        run_text_search(store, &ws_a, &["템플릿전용키워드"]).await,
        EMPTY_IDS
    );
    assert_eq!(
        store
            .search_documents(&[tpl_card.id.as_str()])
            .await
            .expect("docs"),
        EMPTY_DOCS
    );

    if store.db_type() == DbType::Postgres {
        let (store_b, ws_b, card_b_id) = seed_second_org_attachment_card(store).await;
        assert_finds_card(&store_b, &ws_b, &["타조직비밀키워드"], &card_b_id).await;
        assert_eq!(
            run_text_search(store, &ws_a, &["타조직비밀키워드"]).await,
            EMPTY_IDS
        );
        assert_eq!(
            run_text_search(store, &ws_b, &["타조직비밀키워드"]).await,
            EMPTY_IDS
        );
        assert_eq!(
            store
                .search_documents(&[card_b_id.as_str()])
                .await
                .expect("cross-org search_documents"),
            EMPTY_DOCS
        );
    }

    test.teardown().await;
}
