//! Attachment `search_text`, `file_refs.in_block` GC/search, and the files' analysis by
//! the index job once a version changes their text.
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use fvoci_model::{
    Block, BlockPatch, BlockType, Body, BodyChange, Container, ContainerKind, ContainerVisibility,
    DuplicateAs, FileRecord, JsonMap, NewPage, PageLimits, new_id,
};
use fvoci_store::{
    CopyChanges, CopyTitles, FileVersionPair, MAX_VERSION_SEARCH_TEXT_BYTES, RestoredCopy,
    SearchDocument, Store, Tenant, TextFound, TextSearch, VersionAdded, VersionRestored,
    VersionSearchText,
};
use serde_json::json;

use crate::calls::{not_found, read};
use crate::common::{self, TestStore};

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

pub(crate) fn plain_body(text: &str) -> Body {
    Body::parse(json!({
        "type": "doc",
        "content": [{"type": "paragraph", "content": [{"type": "text", "text": text}]}]
    }))
    .expect("valid body")
    .expect("non-empty body")
}

pub(crate) async fn save_doc_file(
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
    let saved = store.save_file_record(&record).await;
    saved.expect("file record saved");
    record
}

pub(crate) async fn insert_card_with_files(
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
    let inserted = store.insert_block(&mut card, user_id).await;
    inserted.expect("card inserted");
    card
}

/// The blocks of the workspace, or of these containers of it, that hold the words, asked
/// once the index job ran.
async fn search_in(
    store: &Store,
    workspace_id: &str,
    containers: Option<&[String]>,
    typed: &str,
) -> Vec<String> {
    index(store).await;
    let (query, begun) = (fvoci_analyzer::analyze_query(typed), AtomicBool::new(false));
    let search = TextSearch {
        workspace_id,
        containers,
        kind: None,
        own: true,
        query: query.as_ref(),
        typed,
        begun: &begun,
    };
    let deadline = Instant::now() + Duration::from_secs(10);
    match store.search_text(&search, 50, deadline).await {
        Ok(TextFound::Found(hits)) => hits.into_iter().map(|hit| hit.id).collect(),
        other => panic!("search_text succeeds in time: {other:?}"),
    }
}

/// Runs the index job until nothing is stale: the files whose text a version changed,
/// and the rows a transaction left to it.
pub(crate) async fn index(store: &Store) {
    let system = store.system();
    loop {
        let mut analyzed = 0;
        for group in system.stale_search_groups().await.expect("the stale rows") {
            let batch = system.index_stale(&group, &[]).await.expect("a batch");
            assert!(batch.failed.is_empty(), "{:?}", batch.failed);
            analyzed += batch.analyzed;
        }
        if analyzed == 0 {
            break;
        }
    }
}

/// A store with a user, a workspace and a board, whose cards show files.
struct Shelf {
    test: TestStore,
    org: String,
    user: String,
    workspace: String,
    board: String,
}

impl std::ops::Deref for Shelf {
    type Target = TestStore;

    fn deref(&self) -> &TestStore {
        &self.test
    }
}

impl Shelf {
    async fn new() -> Self {
        let test = common::setup().await;
        let user = common::user(&test, "shelf").await;
        let workspace = common::workspace(&test).await;
        let mut boards = common::create_test_boards(&test, &workspace, &user, 1).await;
        Self {
            org: test.org_id.clone(),
            board: boards.remove(0).id,
            test,
            user,
            workspace,
        }
    }

    /// Stores a file of the board under `stored`, of whose text the server read `text`.
    async fn file(&self, stored: &str, name: &str, text: &str) -> FileRecord {
        let dot = stored.rfind('.').expect("an extension");
        let extension = &stored[dot..];
        save_doc_file(self, &self.org, &self.board, stored, name, extension, text).await
    }

    /// A card of the board that shows the files in its body.
    async fn card(&self, title: &str, body: &str, files: &[&str]) -> String {
        let card = insert_card_with_files(self, &self.board, &self.user, title, body, files);
        card.await.id
    }

    /// Attaches the file to the card beside its body.
    async fn attach(&self, card_id: &str, file: &FileRecord) -> String {
        let mut fields = JsonMap::new();
        fields.insert("fileId".to_owned(), json!(file.stored_name));
        fields.insert("name".to_owned(), json!(file.name));
        let mut attachment = Block {
            id: new_id(),
            container_id: self.board.clone(),
            parent_id: card_id.to_owned(),
            block_type: BlockType::Attachment,
            fields,
            ..Block::default()
        };
        let inserted = self.insert_block(&mut attachment, &self.user).await;
        inserted.expect("attachment inserted");
        attachment.id
    }

    async fn find(&self, typed: &str) -> Vec<String> {
        search_in(self, &self.workspace, None, typed).await
    }

    /// Asserts that the words are found in this card alone, or nowhere.
    async fn finds(&self, typed: &str, card_id: Option<&str>) {
        let found = self.find(typed).await;
        let expected: Vec<&str> = card_id.into_iter().collect();
        assert_eq!(found, expected, "{typed}");
    }

    /// The document that search reads of the card, if there is one.
    async fn document(&self, card_id: &str) -> Option<SearchDocument> {
        let docs = self.search_documents(&[card_id]).await;
        let mut docs = docs.expect("search_documents");
        assert!(docs.len() <= 1, "one document of one card");
        docs.pop()
    }

    /// Uploads `text` as the version after `base` of the file, and returns its path.
    async fn add_version(&self, file: &FileRecord, base: i64, text: &str) -> String {
        let upload = format!("v{}_{}", base + 1, file.stored_name);
        let next = self.file(&upload, &upload, text).await.stored_name;
        let added = self.add_file_version(&self.board, &file.stored_name, base, &next, &self.user);
        match added.await.expect("add_file_version") {
            VersionAdded::Written(version) => {
                assert_eq!(version.version, base + 1, "version should increment");
                version.path
            }
            other => panic!("expected version written, got {other:?}"),
        }
    }

    /// Restores the first version of the file as the one after `base`.
    async fn restore(&self, file: &FileRecord, base: i64, search_text: VersionSearchText<'_>) {
        let path = format!("{}/{}/restored", self.org, self.board);
        let marked = self.mark_writing(&path, i64::MAX).await;
        marked.expect("mark_writing");
        let copy = RestoredCopy {
            from: 1,
            path: &path,
            by: &self.user,
            search_text: Some(search_text),
            blob_id: None,
        };
        let restored = self.restore_file_version(&self.board, &file.stored_name, base, copy, None);
        let restored = restored.await.expect("restore_file_version");
        assert!(
            matches!(&restored, VersionRestored::Written(v) if v.version == base + 1),
            "{restored:?}"
        );
    }
}

const fn whole(text: &str) -> VersionSearchText<'_> {
    VersionSearchText {
        text,
        truncated: false,
    }
}

#[tokio::test]
async fn attachment_search_finds_the_files_a_card_shows_and_their_new_versions() {
    let shelf = Shelf::new().await;
    let text = "초판본문 계약특약조항";
    let hwpx = shelf.file("doc1.hwpx", "계약서.hwpx", text).await;
    shelf.file("budget.pdf", "연간예산안.pdf", "").await;
    let shown = ["doc1.hwpx", "budget.pdf"];
    let card = shelf.card("프로젝트 카드", "카드 기본 본문", &shown).await;
    let side = shelf.file("side.hwp", "별첨규정.hwp", "별첨초판문구").await;
    shelf.attach(&card, &side).await;

    let doc = shelf.document(&card).await.expect("one card document");
    assert_eq!(doc.body_text(), "카드 기본 본문");
    assert_eq!(doc.attachments.len(), 3, "three active attachments");
    for held in [
        "[계약서.hwpx] 초판본문 계약특약조항",
        "[연간예산안.pdf]",
        "[별첨규정.hwp] 별첨초판문구",
    ] {
        assert!(doc.text.contains(held), "{held}");
    }
    let card = Some(card.as_str());
    for word in ["계약특약조항", "연간예산안", "별첨초판문구"] {
        shelf.finds(word, card).await;
    }
    // Every word in the card's own text, or every word in one file it shows: words
    // split between the two are not found together.
    shelf.finds("프로젝트 계약특약조항", None).await;

    // A new version of a file of the body, or of one beside it, updates search_text and
    // enqueues the card; so does restoring the first.
    shelf.add_version(&hwpx, 1, "개정판신규특약").await;
    shelf.finds("개정판신규특약", card).await;
    shelf.finds("계약특약조항", None).await;
    shelf.add_version(&side, 1, "별첨개정문구").await;
    shelf.finds("별첨개정문구", card).await;
    shelf.restore(&hwpx, 2, whole("복원된초판특약")).await;
    shelf.finds("복원된초판특약", card).await;
}

#[tokio::test]
async fn attachment_in_block_separation_keeps_gc_protection_while_excluding_from_search() {
    let shelf = Shelf::new().await;
    let hwpx = shelf.file("doc1.hwpx", "계약서.hwpx", "계약특약조항").await;
    let card = shelf.card("본문 카드", "카드 본문", &["doc1.hwpx"]).await;
    let side = shelf.file("side.hwp", "별첨규정.hwp", "별첨초판문구").await;
    let attachment = shelf.attach(&card, &side).await;

    // Snapshot a body_version while the card shows `hwpx`, then remove `hwpx` from body.
    let kept = shelf.keep_body_version(&card).await;
    kept.expect("body version kept");
    let without = BlockPatch {
        body: BodyChange::Set(plain_body("첨부 제거 후 본문")),
        ..BlockPatch::default()
    };
    let patched = shelf.patch_block(&card, &without, &shelf.user).await;
    patched.expect("the file is out of the body");

    // Removed attachment vanishes from both DB search and SearchDocument while
    // `in_block = false` protects it from GC.
    shelf.finds("계약특약조항", None).await;
    shelf.finds("계약서", None).await;
    let doc = shelf.document(&card).await.expect("the card's document");
    assert!(!doc.text.contains("계약특약조항"), "{:?}", doc.text);
    assert!(!doc.text.contains("계약서.hwpx"), "{:?}", doc.text);
    let left = doc.attachments.len();
    assert_eq!(left, 1, "only live sidebar attachment remains");
    let collected = shelf.collect_unreferenced_files(i64::MAX).await;
    for file in collected.expect("collect unreferenced") {
        let shown = &file.stored_name;
        assert_ne!(shown, &hwpx.stored_name, "a history ref must protect it");
    }
    let still = shelf.get_file_record(&shelf.board, &hwpx.stored_name).await;
    assert!(still.is_ok(), "the file is there");

    // Updating a history-only (`in_block = false`) file does not bring the card back.
    shelf.add_version(&hwpx, 1, "과거버전갱신").await;
    shelf.finds("과거버전갱신", None).await;

    // Trashing & restoring the child sidebar attachment notifies parent card and updates search.
    let trashed = shelf.delete_block(&attachment, &shelf.user).await;
    trashed.expect("attachment trashed");
    shelf.finds("별첨초판문구", None).await;
    let restored = shelf.undelete_block(&attachment, &shelf.user).await;
    restored.expect("attachment restored");
    shelf.finds("별첨초판문구", Some(&card)).await;
}

/// Neither the words of a template nor those of another organization are found, or read
/// into a document, where they are not to be.
#[tokio::test]
async fn attachment_search_enforces_template_and_organization_isolation() {
    let shelf = Shelf::new().await;
    let text = "템플릿전용키워드";
    shelf.file("tpl.hwpx", "템플릿문서.hwpx", text).await;
    let mut template = Block {
        id: new_id(),
        container_id: shelf.board.clone(),
        block_type: BlockType::Card,
        title: "템플릿 카드".to_owned(),
        body: Some(file_body("본문", &["tpl.hwpx"])),
        ..Block::default()
    };
    let is_template = ("isTemplate".to_owned(), json!(true));
    template.fields.extend([is_template]);
    let inserted = shelf.insert_block(&mut template, &shelf.user).await;
    inserted.expect("template card inserted");
    shelf.finds(text, None).await;
    assert!(shelf.document(&template.id).await.is_none(), "a template's");

    let bob = common::user(&shelf.scoped(Tenant::Unset), "iso_b").await;
    let system = shelf.system();
    let started = system.start_organization(&bob, "Org B", 10).await;
    let started = started.expect("org b");
    let other = shelf.for_org(&started.org_id).expect("store b");
    let mut board = Container {
        id: new_id(),
        workspace_id: started.workspace_id.clone(),
        kind: ContainerKind::Board,
        title: "Board B".to_owned(),
        visibility: ContainerVisibility::Open,
        ..Container::default()
    };
    let inserted = other.insert_container(&mut board, &bob).await;
    inserted.expect("board b");
    let (org, text) = (&started.org_id, "타조직비밀키워드");
    let (stored, name) = ("secret_b.hwpx", "타조직문서.hwpx");
    save_doc_file(&other, org, &board.id, stored, name, ".hwpx", text).await;
    let shown = [stored];
    let theirs = insert_card_with_files(&other, &board.id, &bob, "Org B Card", "B body", &shown);
    let theirs = theirs.await.id;
    let their_workspace = &started.workspace_id;
    let found = search_in(&other, their_workspace, None, text).await;
    assert_eq!(found, [&*theirs]);
    shelf.finds(text, None).await;
    let across = search_in(&shelf, their_workspace, None, text).await;
    assert_eq!(across, [""; 0], "by the identifier of its workspace");
    assert!(shelf.document(&theirs).await.is_none(), "across the wall");
}

/// Two containers inside the same organization sharing the same `files.name` (`stored_name`)
/// must never bleed attachment `search_text` across containers in `search_text` or
/// `search_documents` (closing mutation gap `M2a`).
#[tokio::test]
async fn cross_container_same_stored_name_is_isolated_in_search_and_documents() {
    let mut shelf = Shelf::new().await;
    let boards = common::create_test_boards(&shelf, &shelf.workspace, &shelf.user, 2).await;
    let mut cards = Vec::new();
    for (board, body, side) in [
        (&boards[0], "보드1본문독점키워드", "보드1별첨독점키워드"),
        (&boards[1], "보드2본문타보드비밀", "보드2별첨타보드비밀"),
    ] {
        shelf.board.clone_from(&board.id);
        shelf.file("shared_body.hwpx", "본문.hwpx", body).await;
        let side = shelf.file("shared_side.hwp", "별첨.hwp", side).await;
        let card = shelf.card("카드", "개요", &["shared_body.hwpx"]).await;
        shelf.attach(&card, &side).await;
        cards.push(card);
    }
    let first = std::slice::from_ref(&boards[0].id);
    let doc = shelf.document(&cards[0]).await.expect("the first card's");
    for (word, is_theirs) in [
        ("보드1본문독점키워드", true),
        ("보드1별첨독점키워드", true),
        // The direct reference and the child attachment both scope files by container.
        ("보드2본문타보드비밀", false),
        ("보드2별첨타보드비밀", false),
    ] {
        let found = search_in(&shelf, &shelf.workspace, Some(first), word).await;
        assert_eq!(found, cards[..usize::from(is_theirs)], "{word}");
        assert_eq!(doc.text.contains(word), is_theirs, "{word}");
    }
}

/// Container trash/restore (`delete_container` / `undelete_container`) and container
/// duplication preserve `files.search_text` and keep attachments searchable.
#[tokio::test]
async fn container_trash_restore_and_copy_preserve_attachment_search_text() {
    const TITLES: CopyTitles = CopyTitles {
        copy_of: |title| format!("Copy of {title}"),
        new_template: "New template",
    };
    let shelf = Shelf::new().await;
    let (board, user) = (&shelf.board, &shelf.user);
    common::works_in(&shelf, &shelf.workspace, user).await;
    let text = "초판본문 계약특약조항";
    shelf.file("doc1.hwpx", "계약서.hwpx", text).await;
    let card = shelf
        .card("라이프사이클 카드", "개요", &["doc1.hwpx"])
        .await;

    let deleted = shelf.delete_container(board, user).await;
    deleted.expect("delete_container");
    shelf.finds("계약특약조항", None).await;
    let restored = shelf.undelete_container(board, user).await;
    restored.expect("undelete_container");
    let file = shelf.get_file_record(board, "doc1.hwpx").await;
    let file = file.expect("restored file record");
    assert_eq!(file.search_text, text);
    shelf.finds("계약특약조항", Some(&card)).await;

    let changes = CopyChanges::default();
    let copied = shelf.duplicate_container(board, user, None, DuplicateAs::Copy, &TITLES, changes);
    let (copied, _) = copied.await.expect("duplicate_container");
    let copied_board = &copied.containers[0].id;
    let mut blocks = copied.blocks.iter();
    let copied_card = blocks.find(|block| block.block_type == BlockType::Card);
    let copied_file = FileRecord {
        id: new_id(),
        container_id: copied_board.clone(),
        path: format!("{}/{copied_board}/copiedsecret1", shelf.org),
        ..file
    };
    let saved = shelf.save_file_record(&copied_file).await;
    saved.expect("copied file record saved");
    let doc = shelf.document(&copied_card.expect("copied card").id).await;
    let doc = doc.expect("the copied card's document");
    assert!(doc.text.contains("계약특약조항"), "{:?}", doc.text);
}

/// `search_documents` streams and caps attachment `search_text` per parent at 1 MiB
/// (`MAX_DOC_ATTACHMENT_TEXT_BYTES`) while always preserving every `[filename]` entry
/// and cutting boundary multi-byte UTF-8 text cleanly on a character boundary.
#[tokio::test]
async fn search_documents_bounds_attachment_text_per_parent_and_keeps_all_filenames() {
    const ONE_MIB: usize = 1024 * 1024;
    let shelf = Shelf::new().await;
    // Files are read oldest first.
    let made_at = std::cell::Cell::new(10_000);
    let timed = async |stored: &str, name: &str, text: String| {
        let record = FileRecord {
            id: new_id(),
            container_id: shelf.board.clone(),
            stored_name: stored.to_owned(),
            created_at: made_at.replace(made_at.get() + 1),
            path: format!("{}/{}/{stored}", shelf.org, shelf.board),
            name: name.to_owned(),
            extension: ".hwpx".to_owned(),
            size: 1024,
            search_text: text,
            ..FileRecord::default()
        };
        let saved = shelf.save_file_record(&record).await;
        saved.expect("timed file saved");
    };

    // Card 1: 12 distinct 128 KiB attachments (1.5 MiB raw > 1 MiB budget).
    let mut stored = Vec::with_capacity(12);
    for idx in 0..12 {
        let mark = format!("MARK{idx:02}_");
        let text = format!("{mark}{}", "x".repeat(128 * 1024 - mark.len()));
        stored.push(format!("b1_f{idx:02}.hwpx"));
        timed(&stored[idx], &format!("문서_{idx:02}.hwpx"), text).await;
    }
    let shown: Vec<&str> = stored.iter().map(String::as_str).collect();
    let card_1 = shelf.card("대용량카드", "개요", &shown).await;
    // Card 2: boundary multi-byte UTF-8 truncation (1_048_500 ASCII + 100 Hangul chars + tail).
    timed("b2_head.hwpx", "머리.hwpx", "a".repeat(ONE_MIB - 76)).await;
    timed("b2_mid.hwpx", "경계.hwpx", "한".repeat(100)).await;
    timed("b2_tail.hwpx", "꼬리.hwpx", "초과꼬리텍스트".to_owned()).await;
    let shown = ["b2_head.hwpx", "b2_mid.hwpx", "b2_tail.hwpx"];
    let card_2 = shelf.card("경계카드", "개요", &shown).await;

    let docs = shelf.search_documents(&[&card_1, &card_2]).await;
    let docs = docs.expect("search_documents bounded");
    let of = |card: &str| {
        let doc = docs.iter().find(|doc| doc.id == card).expect("a document");
        let attachments = doc.attachments.iter();
        let lengths = attachments.map(|one| one.end - one.content_start);
        (&doc.text, lengths.collect::<Vec<usize>>())
    };
    let (text, lengths) = of(&card_1);
    assert_eq!(lengths.len(), 12, "all 12 filenames preserved");
    let read: usize = lengths.iter().sum();
    assert_eq!(read, ONE_MIB, "exact 1 MiB text budget");
    for (idx, length) in lengths.into_iter().enumerate() {
        let is_read = text.contains(&format!("MARK{idx:02}_"));
        assert_eq!((is_read, length > 0), (idx < 8, idx < 8), "{idx}");
        assert!(text.contains(&format!("[문서_{idx:02}.hwpx]")), "{idx}");
    }
    let (text, lengths) = of(&card_2);
    let cut = (76 / 3) * 3;
    assert_eq!(lengths, [ONE_MIB - 76, cut, 0], "cut at a char boundary");
    assert!(text.contains("[꼬리.hwpx]"), "all 3 filenames preserved");
    assert!(!text.contains("초과꼬리텍스트"), "past the budget");
}

impl Shelf {
    /// Two versions of the file, to compare.
    async fn pair(&self, file: &FileRecord, from: i64, to: i64) -> FileVersionPair {
        let pair = self.file_version_pair(&self.board, &file.stored_name, from, to);
        pair.await.expect("both versions")
    }

    /// Notes the text of a version that was read late.
    async fn backfill(&self, file: &FileRecord, version: i64, path: &str, text: &str) {
        let text = whole(text);
        let (board, name) = (&self.board, &file.stored_name);
        let noted = self.backfill_file_version_search_text(board, name, version, path, text);
        noted.await.expect("backfilled, or left as it is");
    }
}

/// `file_versions.search_text` preserves each version's plain text across v1, v2, and restore.
#[tokio::test]
async fn file_versions_preserve_search_text_across_add_and_restore() {
    let shelf = Shelf::new().await;
    let (first, second) = ("제1조 목적\n초판 조항", "제1조 목적\n개정 조항\n특약 추가");
    let file = shelf.file("contract.hwpx", "계약서.hwpx", first).await;
    let only = shelf.pair(&file, 1, 1).await;
    assert_eq!(only.extension, ".hwpx");
    for version in [&only.from, &only.to] {
        assert_eq!(version.search_text.as_deref(), Some(first));
        assert!(!version.search_text_truncated, "whole");
    }
    // A version that is missing, and one that cannot be.
    for (from, to) in [(1, 2), (0, 1)] {
        let pair = shelf.file_version_pair(&shelf.board, "contract.hwpx", from, to);
        not_found(pair.await);
    }

    shelf.add_version(&file, 1, second).await;
    let pair = shelf.pair(&file, 1, 2).await;
    assert_eq!(pair.from.search_text.as_deref(), Some(first));
    assert_eq!(pair.to.search_text.as_deref(), Some(second));
    let current = (pair.from.version.is_current, pair.to.version.is_current);
    assert_eq!(current, (false, true));

    let cut = VersionSearchText {
        text: first,
        truncated: true,
    };
    shelf.restore(&file, 2, cut).await;
    let restored = shelf.pair(&file, 2, 3).await.to;
    assert_eq!(restored.search_text.as_deref(), Some(first));
    assert!(restored.search_text_truncated, "as it was read");
}

/// `backfill_file_version_search_text` fills unextracted (`NULL`) rows safely at UTF-8 character
/// boundaries without overwriting existing text, and file collection leaves no `file_versions` rows.
#[tokio::test]
async fn file_versions_backfill_utf8_safely_and_purge_without_residue() {
    let shelf = Shelf::new().await;
    let file = shelf.file("purge.hwpx", "파기.hwpx", "원본 조항").await;
    let second = shelf.add_version(&file, 1, "").await;
    let before = shelf.pair(&file, 1, 2).await;
    assert_eq!(before.to.search_text, None, "unextracted v2 is NULL");
    let huge = "가".repeat(MAX_VERSION_SEARCH_TEXT_BYTES / 2);
    shelf.backfill(&file, 2, &second, &huge).await;
    let first = &before.from.version.path;
    shelf.backfill(&file, 1, first, "덮어쓰기시도").await;

    let after = shelf.pair(&file, 1, 2).await;
    assert_eq!(after.from.search_text.as_deref(), Some("원본 조항"));
    let backfilled = after.to.search_text.expect("v2 backfilled");
    let cut = "가".repeat(MAX_VERSION_SEARCH_TEXT_BYTES / 3);
    assert!(backfilled == cut, "cut at a character boundary");
    assert!(after.to.search_text_truncated, "and said to be");

    let collected = shelf.collect_unreferenced_files(i64::MAX).await;
    let mut collected = collected.expect("collect unreferenced").into_iter();
    assert!(collected.any(|one| one.stored_name == file.stored_name));
    let gone = shelf.file_version_pair(&shelf.board, "purge.hwpx", 1, 2);
    not_found(gone.await);
    let residue = read(&shelf, "SELECT version::text FROM file_versions").await;
    assert_eq!(residue, [""; 0], "no search_text residue after collection");
}

/// Backfilling a confirmed-empty extraction transitions `NULL` to `Some("")` and blocks overwrites.
#[tokio::test]
async fn file_versions_backfill_empty_extraction_sets_sentinel_and_blocks_overwrite() {
    let shelf = Shelf::new().await;
    let file = shelf.file("empty.hwpx", "빈문서.hwpx", "원본 조항").await;
    let second = shelf.add_version(&file, 1, "").await;
    let before = shelf.pair(&file, 1, 2).await.to;
    assert_eq!(before.search_text, None, "unextracted starts as NULL");
    for text in ["", "덮어쓰기시도"] {
        shelf.backfill(&file, 2, &second, text).await;
        let after = shelf.pair(&file, 1, 2).await.to;
        assert_eq!(after.search_text.as_deref(), Some(""));
        assert!(!after.search_text_truncated, "nothing was cut");
    }
}

/// A word asked for in NFC or in NFD finds the cards and pages that hold it in NFC (as
/// the server writes text now) and those that hold it in NFD (as text pasted on macOS
/// was written before), in a title or in a body.
#[tokio::test]
async fn text_search_finds_nfc_and_nfd_stored_titles_and_bodies_by_either_form() {
    use unicode_normalization::UnicodeNormalization as _;

    let shelf = Shelf::new().await;
    let (workspace, user) = (&shelf.workspace, &shelf.user);
    common::works_in(&shelf, workspace, user).await;
    let wiki = crate::pages::stored(&shelf, workspace, user, ContainerKind::Wiki).await;
    let nfd = |word: &str| -> String { word.nfd().collect() };

    let mut rows = Vec::new();
    for (case, word, stored) in [
        ("card title, NFC", "회의록", "회의록".to_owned()),
        ("card title, NFD", "결재안", nfd("결재안")),
        ("card body, NFC", "예산서", "예산서".to_owned()),
        ("card body, NFD", "계약서", nfd("계약서")),
        ("page title, NFC", "기획안", "기획안".to_owned()),
        ("page title, NFD", "보고서", nfd("보고서")),
    ] {
        let id = if case.starts_with("page") {
            let new = NewPage {
                title: stored.clone(),
                ..NewPage::default()
            };
            let made = shelf.create_page(&wiki.id, &new, PageLimits::default(), user);
            made.await.expect("the page is made").first.id
        } else if case.contains("title") {
            shelf.card(&stored, "본문", &[]).await
        } else {
            shelf.card("card", &stored, &[]).await
        };
        let block = shelf.get_block(&id).await.expect("the block reads back");
        let body = block.body.as_ref().map_or_default(Body::text);
        let held = format!("{} {body}", block.title);
        assert!(held.contains(&stored), "{case}: stored as given: {held:?}");
        assert_eq!(stored == nfd(word), case.ends_with("NFD"), "{case}");
        rows.push((case, id, word));
    }
    for (case, id, word) in rows {
        for (form, asked) in [("NFC", word.to_owned()), ("NFD", nfd(word))] {
            let found = shelf.find(&asked).await;
            assert_eq!(found, [&*id], "{case} asked for in {form}");
        }
    }
}
