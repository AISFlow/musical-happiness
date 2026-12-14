//! Notion and Obsidian bundles: `[[WikiLink]]` and Notion `<32hex>.md` links, the parse
//! timeout and the storage stream it leaves out, Unicode lowercase after NFC and NFD
//! lookup normalization, and `board_spreadsheet` CSV parser reuse.

use std::collections::HashMap;
use std::io::{Cursor, Write as _};
use std::path::{Path, PathBuf};
use std::time::Duration;

use fvoci_model::{Block, BlockType, Body, PageLimits, new_id};
use serde_json::{Value, json};
use unicode_normalization::UnicodeNormalization as _;
use zip::write::SimpleFileOptions;

use crate::app::import::bundle::SafeBundle;
use crate::app::import::native_stream_write::point_block_files_and_copies_for_test;
use crate::app::import::notion::convert_notion_bundle;
use crate::app::import::notion_csv::{InferredKind, parse_notion_csv};
use crate::app::import::summary::{BundleLimits, ImportWarningCode};
use crate::app::import::{file_names_of, missing_files_of};
use crate::error::ErrorKind;

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("fvoci-bundle-import-{}", new_id()));
        std::fs::create_dir_all(&path).expect("create temp dir");
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn write_zip(path: &Path, entries: &[(&str, &[u8])]) {
    let stored = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, bytes) in entries {
        writer.start_file(*name, stored).expect("start entry");
        writer.write_all(bytes).expect("write entry");
    }
    std::fs::write(path, writer.finish().expect("finish").into_inner()).expect("write zip");
}

#[tokio::test]
async fn notion_and_obsidian_wikilinks_resolve_and_degrade_cleanly() {
    let dir = TempDir::new();
    let zip_path = dir.path().join("vault.zip");
    let notion_hex = "0123456789abcdef0123456789abcdef";
    let index_md = format!(
        "# Home\n\n\
         See [[Lab Protocol]] and [[Lab Protocol|Custom Alias]] and [[Guide/Setup#Step 1|Setup]].\n\n\
         Also Notion [Direct](other/{notion_hex}.md) and [[Missing Page|Fallback Label]].\n\n\
         ![[diagram.png]]\n"
    );
    write_zip(
        &zip_path,
        &[
            ("Vault/Home.md", index_md.as_bytes()),
            (
                &format!("Vault/Lab Protocol {notion_hex}.md"),
                b"# Lab Protocol\n\nContents here.",
            ),
            ("Vault/Guide/Setup.md", b"# Setup\n\nRun step 1."),
            ("Vault/assets/diagram.png", b"\x89PNG\r\n\x1a\nfake"),
        ],
    );

    let limits = BundleLimits::default();
    let bundle = SafeBundle::open(&zip_path, dir.path(), limits)
        .await
        .expect("open vault zip");
    let staged = convert_notion_bundle(&bundle, &limits, PageLimits::default())
        .await
        .expect("convert vault bundle");

    assert_eq!(staged.containers.len(), 1, "one wiki created");
    let wiki = &staged.containers[0];
    let protocol_id = wiki
        .blocks
        .iter()
        .find(|b| b.title == "Lab Protocol")
        .expect("protocol page")
        .id
        .clone();
    let setup_id = wiki
        .blocks
        .iter()
        .find(|b| b.title == "Setup")
        .expect("setup page")
        .id
        .clone();
    let home = wiki
        .blocks
        .iter()
        .find(|b| b.title == "Home")
        .expect("home page");
    let home_json = serde_json::to_string(home.body.as_ref().expect("home body").document())
        .expect("serialize home body");

    // 3 references to Lab Protocol (`[[Lab Protocol]]`, `[[Lab Protocol|Custom Alias]]`, Notion hex link)
    assert_eq!(
        home_json.matches(&protocol_id).count(),
        3,
        "Obsidian wikilink, aliased wikilink, and Notion 32-hex link all resolve: {home_json}"
    );
    assert!(
        home_json.contains(&setup_id),
        "folder+heading wikilink [[Guide/Setup#Step 1|Setup]] resolves: {home_json}"
    );
    assert!(
        home_json.contains("Fallback Label") && !home_json.contains("Missing Page"),
        "unresolved aliased wikilink renders display alias text cleanly: {home_json}"
    );
    assert!(
        staged
            .summary
            .warnings
            .iter()
            .any(|w| w.code == ImportWarningCode::UnresolvedReference),
        "unresolved wikilink emits bounded UnresolvedReference warning"
    );
    assert_eq!(
        wiki.files.len(),
        1,
        "Obsidian shortest-path embed ![[diagram.png]] attaches local image"
    );
    assert!(
        home_json.contains("\"type\":\"image\""),
        "embedded wikilink image emitted as image block"
    );
}

#[tokio::test]
async fn bundle_parse_timeout_enforced_deterministically() {
    let dir = TempDir::new();
    let zip_path = dir.path().join("ok.zip");
    write_zip(&zip_path, &[("note.md", b"# Hello")]);

    let zero_timeout = BundleLimits {
        parse_timeout: Duration::ZERO,
        ..BundleLimits::default()
    };
    let err = SafeBundle::open(&zip_path, dir.path(), zero_timeout)
        .await
        .expect_err("zero parse timeout must fail");
    assert_eq!(err.kind(), ErrorKind::BadRequest, "timeout is 400");
    assert!(
        err.to_string().contains("timeout"),
        "timeout error mentions timeout: {err}"
    );
}

/// Streaming a staged file into storage has no parse deadline: a consumer slower than
/// the parse timeout, as uploading to storage can be, still gets the whole entry.
#[tokio::test]
async fn a_storage_stream_slower_than_the_parse_timeout_gets_the_whole_entry() {
    let dir = TempDir::new();
    let zip_path = dir.path().join("slow.zip");
    let bytes = vec![7_u8; 1 << 20];
    write_zip(&zip_path, &[("big.bin", &bytes)]);
    let limits = BundleLimits {
        parse_timeout: Duration::from_millis(300),
        ..BundleLimits::default()
    };
    let bundle = SafeBundle::open(&zip_path, dir.path(), limits)
        .await
        .expect("scanned within the parse timeout");
    let entry = &bundle.entries()[0];
    let mut stream = bundle.stream_entry(entry, 1 << 21);
    let mut read = stream.next().await.expect("a first chunk").len();
    // Past the parse timeout while the decompressor waits on the full channel.
    tokio::time::sleep(Duration::from_millis(600)).await;
    while let Some(chunk) = stream.next().await {
        read += chunk.len();
    }
    let whole = stream
        .finish()
        .await
        .expect("no parse timeout on the stream");
    assert_eq!((read, whole), (1 << 20, 1 << 20), "every byte of the entry");
}

/// A decompressor stopped before the end of its entry closes the channel as the end
/// does; finishing the stream tells them apart, so a cut-short entry never becomes a
/// blob.
#[tokio::test]
async fn a_stream_cut_short_finishes_with_its_error() {
    let dir = TempDir::new();
    let zip_path = dir.path().join("cut.zip");
    let bytes = vec![7_u8; 1 << 20];
    write_zip(&zip_path, &[("big.bin", &bytes)]);
    let bundle = SafeBundle::open(&zip_path, dir.path(), BundleLimits::default())
        .await
        .expect("scanned");
    let mut stream = bundle.stream_entry(&bundle.entries()[0], 1 << 19);
    let mut read = 0;
    while let Some(chunk) = stream.next().await {
        read += chunk.len();
    }
    let error = stream.finish().await.expect_err("past the stream's limit");
    assert_eq!(error.kind(), ErrorKind::PayloadTooLarge, "{error}");
    assert!(read < 1 << 20, "only part of the entry was read: {read}");
}

#[tokio::test]
async fn carry_over_225_unicode_lowercase_after_nfc_matches_notion_rows() {
    let dir = TempDir::new();
    let zip_path = dir.path().join("unicode-case.zip");
    let nfd_upper = "E\u{301}tude";
    let nfd_lower_page = "Tasks/e\u{301}tude 0123456789abcdef0123456789abcdef.md";
    let csv = format!("Name,Status\n{nfd_upper},Active\n");
    write_zip(
        &zip_path,
        &[
            ("Tasks.csv", csv.as_bytes()),
            (nfd_lower_page, b"Detailed study notes."),
        ],
    );

    let limits = BundleLimits::default();
    let bundle = SafeBundle::open(&zip_path, dir.path(), limits)
        .await
        .expect("open unicode zip");
    let staged = convert_notion_bundle(&bundle, &limits, PageLimits::default())
        .await
        .expect("convert unicode bundle");

    assert_eq!(
        staged.containers.len(),
        1,
        "matched row markdown must attach to board card, not spawn stray wiki"
    );
    let card = staged.containers[0]
        .blocks
        .iter()
        .find(|b| b.block_type == BlockType::Card)
        .expect("card created");
    let body = serde_json::to_string(
        card.body
            .as_ref()
            .expect("companion markdown attached to card")
            .document(),
    )
    .expect("serialize");
    assert!(
        body.contains("Detailed study notes."),
        "E\\u0301tude matched e\\u0301tude via Unicode lowercase after NFC"
    );
}

#[test]
fn carry_over_225_nfd_file_references_match_nfc_entries() {
    let decomposed = "cafe\u{301}.png";
    let composed: String = decomposed.nfc().collect();
    let board_json = json!({
        "fileNames": { (decomposed): "보고서.png" },
        "missingFiles": [decomposed]
    });
    let names = file_names_of(&board_json);
    assert!(
        names.contains_key(&composed),
        "fileNames keys normalized to NFC for entry lookup"
    );
    let missing = missing_files_of(&board_json);
    assert!(
        missing.contains(&composed),
        "missingFiles normalized to NFC for entry lookup"
    );

    let container_id = new_id();
    let mut file_map: HashMap<String, HashMap<String, String>> = HashMap::new();
    file_map
        .entry(container_id.clone())
        .or_default()
        .insert(composed, "stored123.png".to_owned());

    let mut attachment = Block {
        id: new_id(),
        container_id: container_id.clone(),
        block_type: BlockType::Attachment,
        fields: serde_json::from_value(json!({
            "fileId": decomposed,
            "attachmentId": decomposed
        }))
        .expect("fields"),
        ..Block::default()
    };
    point_block_files_and_copies_for_test(&mut attachment, &file_map, &HashMap::new());
    assert_eq!(
        attachment.fields.get("fileId").and_then(Value::as_str),
        Some("stored123.png"),
        "NFD attachment fileId resolved against NFC file_map"
    );
    assert_eq!(
        attachment
            .fields
            .get("attachmentId")
            .and_then(Value::as_str),
        Some(decomposed),
        "retired attachmentId is not rewritten as a file field"
    );

    let mut card = Block {
        id: new_id(),
        container_id,
        block_type: BlockType::Card,
        body: Some(Body::from_stored(json!({
            "type": "doc",
            "content": [{"type": "image", "attrs": {"fileId": decomposed}}]
        }))),
        ..Block::default()
    };
    point_block_files_and_copies_for_test(&mut card, &file_map, &HashMap::new());
    let body_text =
        serde_json::to_string(card.body.expect("body kept").document()).expect("serialize");
    assert!(
        body_text.contains("stored123.png"),
        "NFD body image fileId resolved against NFC file_map"
    );
}

#[test]
fn notion_csv_reuses_spreadsheet_korean_dates_checkboxes_and_email() {
    let csv = "Name,완료,날짜,연락처,점수\n\
               세미나 1,예,2026년 5월 1일,pi@univ.ac.kr,1\n\
               세미나 2,아니오,2026. 5. 8.,student@univ.ac.kr,0\n";
    let parsed = parse_notion_csv(csv, &BundleLimits::default()).expect("parse Korean CSV");
    let types: Vec<&str> = parsed
        .card_properties
        .iter()
        .map(|p| p.property_type.as_str())
        .collect();
    assert_eq!(
        types,
        vec![
            InferredKind::Checkbox.property_type().as_str(),
            InferredKind::Date.property_type().as_str(),
            InferredKind::Email.property_type().as_str(),
            InferredKind::Number.property_type().as_str(),
        ],
        "Korean checkbox, Korean date, email, and 0/1 numeric column inferred accurately"
    );
    let date_id = &parsed.card_properties[1].id;
    assert_eq!(parsed.rows[0].properties[date_id]["from"], "2026-05-01");
    assert_eq!(parsed.rows[1].properties[date_id]["from"], "2026-05-08");
}

#[test]
fn a_csv_author_comes_from_a_column_after_the_title_and_is_keyed_by_email() {
    let limits = BundleLimits::default();
    let owner_first = parse_notion_csv("Owner,Status\nAlice,Open\n", &limits).expect("parses");
    assert!(
        owner_first.rows[0].authors.is_empty(),
        "the title column is no author: {:?}",
        owner_first.rows[0].authors
    );
    let raw = "Name,Created by\nPlan,Alex <alex@a.test>\nShip,Alex <Alex@B.test>\nDocs,Alex\n";
    let keys: Vec<String> = parse_notion_csv(raw, &limits)
        .expect("parses")
        .rows
        .into_iter()
        .map(|row| row.authors[0].external_key.clone())
        .collect();
    assert_eq!(
        keys,
        ["author:alex@a.test", "author:alex@b.test", "author:alex"],
        "two people of one name stay apart"
    );
}

#[test]
fn notion_csv_caps_overlong_and_colliding_column_headers_to_property_name_limit() {
    use fvoci_model::{PROPERTY_NAME_MAX_CHARS, validate_card_property_shapes};

    let h1 = "속".repeat(220);
    let prefix = "열".repeat(205);
    let h2 = format!("{prefix}-first");
    let h3 = format!("{prefix}-second");
    let csv = format!("Name,{h1},{h2},{h3}\nRow 1,a,b,c\n");
    let parsed = parse_notion_csv(&csv, &BundleLimits::default()).expect("overlong CSV parses");
    assert_eq!(parsed.card_properties.len(), 3);
    assert_eq!(parsed.truncated_headers.len(), 3);
    assert_eq!(
        validate_card_property_shapes(&parsed.card_properties),
        Ok(())
    );
    let names: Vec<&str> = parsed
        .card_properties
        .iter()
        .map(|p| p.name.as_str())
        .collect();
    for name in &names {
        assert!(
            name.chars().count() <= PROPERTY_NAME_MAX_CHARS,
            "capped to 200 chars: {name}"
        );
    }
    assert_ne!(
        names[1], names[2],
        "colliding long headers are disambiguated"
    );
    assert!(
        names[2].ends_with(" (2)"),
        "suffix keeps uniqueness: {}",
        names[2]
    );
}

#[test]
fn importers_cap_300_char_container_titles_and_emit_truncation_warning() {
    use fvoci_model::{CONTAINER_DESCRIPTION_MAX_CHARS, CONTAINER_TITLE_MAX_CHARS};

    use crate::app::import::personal::ics::convert_ics_bytes;
    use crate::app::import::summary::{ImportFormat, ImportSummary, ImportWarningCode};
    use crate::app::import::trello::convert_trello_bytes;

    let long_title = "보".repeat(300);
    let long_desc = "설".repeat(2_500);

    let mut summary = ImportSummary::new(ImportFormat::Notion);
    let notion_title =
        crate::app::import::notion::truncate_container_title(&long_title, &mut summary);
    assert_eq!(notion_title.chars().count(), CONTAINER_TITLE_MAX_CHARS);
    assert!(
        summary
            .warnings
            .iter()
            .any(|w| w.code == ImportWarningCode::ContentTruncated),
        "{:?}",
        summary.warnings
    );

    let trello_json = serde_json::json!({
        "id": "tr-long",
        "name": long_title,
        "desc": long_desc,
        "lists": [{"id": "l1", "name": "Todo", "closed": false, "pos": 1.0}],
        "cards": [{"id": "c1", "name": "Card", "idList": "l1", "closed": false, "pos": 1.0}],
    })
    .to_string();
    let trello =
        convert_trello_bytes(trello_json.as_bytes(), &BundleLimits::default()).expect("trello");
    let board = &trello.containers[0].container;
    assert_eq!(board.title.chars().count(), CONTAINER_TITLE_MAX_CHARS);
    assert_eq!(
        board.description.chars().count(),
        CONTAINER_DESCRIPTION_MAX_CHARS
    );
    assert_eq!(board.check_storable(), Ok(()));
    assert_eq!(
        trello
            .summary
            .warnings
            .iter()
            .filter(|w| w.code == ImportWarningCode::ContentTruncated)
            .count(),
        2
    );

    let ics = format!(
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nX-WR-CALNAME:{long_title}\r\n\
         BEGIN:VEVENT\r\nUID:e1\r\nDTSTART:20260501T090000Z\r\nSUMMARY:Meet\r\nEND:VEVENT\r\n\
         END:VCALENDAR\r\n"
    );
    let draft =
        convert_ics_bytes(ics.as_bytes(), "cal.ics", &BundleLimits::default()).expect("ics");
    assert_eq!(draft.board_title.chars().count(), CONTAINER_TITLE_MAX_CHARS);
    assert!(
        draft
            .summary
            .warnings
            .iter()
            .any(|w| w.code == ImportWarningCode::ContentTruncated),
        "{:?}",
        draft.summary.warnings
    );
}

#[test]
fn notion_csv_whitespace_header_falls_back_to_column_number() {
    // Column 0 is the card title (`Name`), so property columns are 1-based (`Column 1`).
    let parsed = crate::app::import::notion_csv::parse_notion_csv(
        "Name,   ,Status\nItem 1,alpha,Open\n",
        &BundleLimits::default(),
    )
    .expect("parsed csv");
    assert_eq!(parsed.card_properties.len(), 2);
    assert_eq!(parsed.card_properties[0].name, "Column 1");
    assert_eq!(parsed.card_properties[1].name, "Status");
}
