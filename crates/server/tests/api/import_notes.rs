//! Imports of long-kept notes and outliners (Evernote `.enex`, Google Keep, Bear, Apple
//! Notes, Logseq, Roam) into one wiki each: their pages, files, links, tags and dates,
//! and the `.enex` that declares entities refused with nothing stored; an import longer
//! than the time its files are listed for keeps them listed.

use std::fmt::Write as _;
use std::io::{Cursor, Write as _};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use fvoci_model::{Container, ListedFile, PageNode, new_id};
use fvoci_server::app::{ImportFormat, ImportSummary, NoteGrouping, NoteImport};
use fvoci_server::error::ErrorKind;
use md5::{Digest as _, Md5};
use serde_json::{Value, json};
use zip::write::SimpleFileOptions;

use crate::common::{Client, Setup, TEST_WORKSPACE_ID, TEST_WS, TestServer};
use crate::loose_objects::remove_doomed;

/// The bytes of a PNG and a PDF the imports carry.
const PNG: &[u8] =
    b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x01\0\0\0\x01\x08\x06\0\0\0\x1f\x15\xc4\x89";
const PDF: &[u8] =
    b"%PDF-1.4\n1 0 obj << /Type /Catalog >> endobj\ntrailer << /Root 1 0 R >>\n%%EOF\n";

struct TestDir(PathBuf);

impl TestDir {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("fvoci-import-notes-{}", new_id()));
        std::fs::create_dir_all(&path).expect("create test dir");
        Self(path)
    }

    fn write(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let path = self.0.join(name);
        std::fs::write(&path, bytes).expect("write test file");
        path
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn zip_of(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, bytes) in entries {
        writer
            .start_file(*name, SimpleFileOptions::default())
            .expect("start entry");
        writer.write_all(bytes).expect("write entry");
    }
    writer.finish().expect("finish zip").into_inner()
}

async fn import(
    ts: &TestServer,
    path: &Path,
    format: ImportFormat,
    notes: &NoteImport,
) -> Result<ImportSummary, fvoci_server::error::AppError> {
    let importer = ts.client.me().await.id;
    ts.app
        .import_notes(path, format, TEST_WORKSPACE_ID, &importer, notes)
        .await
}

/// The one wiki of the workspace and its pages.
async fn the_wiki(ts: &TestServer) -> (Container, Vec<PageNode>) {
    let wikis: Vec<Container> = ts.client.get(&format!("{TEST_WS}/wikis")).await.ok_json();
    assert_eq!(wikis.len(), 1, "one wiki: {wikis:?}");
    let wiki = wikis.into_iter().next().expect("wiki");
    let pages: Vec<PageNode> = ts
        .client
        .get(&format!("{TEST_WS}/wikis/{}/pages", wiki.id))
        .await
        .ok_json();
    (wiki, pages)
}

fn page<'a>(pages: &'a [PageNode], title: &str) -> &'a PageNode {
    pages
        .iter()
        .find(|page| page.title == title)
        .unwrap_or_else(|| panic!("page {title:?} in {:?}", titles(pages)))
}

fn titles(pages: &[PageNode]) -> Vec<&str> {
    pages.iter().map(|page| page.title.as_str()).collect()
}

async fn body(ts: &TestServer, wiki: &Container, page_id: &str) -> Value {
    let read = ts
        .client
        .get(&format!("{TEST_WS}/wikis/{}/pages/{page_id}", wiki.id))
        .await;
    read.check_ok();
    read.value()["body"].clone()
}

fn nodes<'a>(value: &'a Value, kind: &str) -> Vec<&'a Value> {
    let mut found = Vec::new();
    let mut stack = vec![value];
    while let Some(at) = stack.pop() {
        if at["type"] == kind {
            found.push(at);
        }
        if let Some(children) = at["content"].as_array() {
            stack.extend(children);
        }
    }
    found
}

fn text_of(value: &Value) -> String {
    nodes(value, "text")
        .iter()
        .rev()
        .filter_map(|node| node["text"].as_str())
        .collect()
}

async fn file_bytes(ts: &TestServer, wiki: &Container, node: &Value) -> Vec<u8> {
    let file_id = node["attrs"]["fileId"].as_str().expect("fileId");
    let read = ts
        .client
        .get(&format!("{TEST_WS}/containers/{}/files/{file_id}", wiki.id))
        .await;
    read.check_ok();
    read.body
}

fn base64_lines(bytes: &[u8]) -> String {
    let encoded = STANDARD.encode(bytes);
    let lines: Vec<&str> = encoded
        .as_bytes()
        .chunks(76)
        .map(|line| std::str::from_utf8(line).expect("ascii"))
        .collect();
    lines.join("\n")
}

fn md5_hex(bytes: &[u8]) -> String {
    Md5::digest(bytes)
        .iter()
        .fold(String::new(), |mut out, byte| {
            write!(out, "{byte:02x}").expect("write to a string");
            out
        })
}

pub(crate) fn enex(notes: &str, doctype: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n{doctype}\n<en-export export-date=\"20240101T000000Z\" application=\"Evernote\" version=\"10.0\">\n{notes}</en-export>\n"
    )
}

pub(crate) const ENEX_DOCTYPE: &str =
    "<!DOCTYPE en-export SYSTEM \"http://xml.evernote.com/pub/evernote-export4.dtd\">";

pub(crate) fn enex_note_with_files() -> String {
    let content = format!(
        "<![CDATA[<?xml version=\"1.0\" encoding=\"UTF-8\"?><!DOCTYPE en-note SYSTEM \"http://xml.evernote.com/pub/enml2.dtd\"><en-note><h1>Groceries</h1><div><en-todo checked=\"true\"/>milk &amp; eggs</div><div><en-todo/>bread</div><table><tr><td>a</td><td>b</td></tr></table><div><en-media hash=\"{}\" type=\"image/png\"/></div><en-crypt hint=\"pw\">c2VjcmV0</en-crypt></en-note>]]>",
        md5_hex(PNG)
    );
    format!(
        "<note><title>Shopping &amp; more</title><content>{content}</content><created>20230102T030405Z</created><updated>20230203T040506Z</updated><tag>home</tag><tag>errands</tag><note-attributes><source-url>https://example.com/list</source-url></note-attributes>\
<resource><data encoding=\"base64\">\n{}\n</data><mime>image/png</mime><resource-attributes><file-name>photo.png</file-name></resource-attributes></resource>\
<resource><data encoding=\"base64\">{}</data><mime>application/pdf</mime><resource-attributes><file-name>receipt.pdf</file-name></resource-attributes><alternate-data encoding=\"base64\">AAAA</alternate-data></resource></note>\n\
<note><title>Second</title><content><![CDATA[<en-note><p>plain <b>text</b></p></en-note>]]></content><created>20220101T000000Z</created></note>\n",
        base64_lines(PNG),
        base64_lines(PDF),
    )
}

#[tokio::test]
async fn evernote_enex_streams_attachments_and_keeps_tags_and_dates() {
    let ts = Setup::native().start().await.init_basic().await;
    let dir = TestDir::new();
    let path = dir.write(
        "Recipes.enex",
        enex(&enex_note_with_files(), ENEX_DOCTYPE).as_bytes(),
    );
    let notes = NoteImport {
        grouping: NoteGrouping::None,
        file_name: Some("Recipes.enex".to_owned()),
        ..NoteImport::default()
    };
    let summary = import(&ts, &path, ImportFormat::Evernote, &notes)
        .await
        .expect("enex imported");
    assert_eq!(summary.imported.wikis, 1, "{summary:?}");
    assert_eq!(summary.imported.files, 2, "{summary:?}");
    let (wiki, pages) = the_wiki(&ts).await;
    assert_eq!(wiki.title, "Recipes");
    assert_eq!(titles(&pages).len(), 2, "{:?}", titles(&pages));
    let shopping = page(&pages, "Shopping & more");
    assert_eq!(shopping.created_at, 1_672_628_645_000, "created date kept");
    assert!(page(&pages, "Second").created_at < shopping.created_at);
    let body = body(&ts, &wiki, &shopping.id).await;
    let text = text_of(&body);
    assert!(text.contains("home · errands"), "tags shown: {text}");
    assert!(
        text.contains("milk & eggs") && text.contains("Encrypted"),
        "{text}"
    );
    assert!(!text.contains("c2VjcmV0"), "cipher text left out");
    let tasks = nodes(&body, "taskItem");
    assert_eq!(tasks.len(), 2, "{body}");
    assert_eq!(nodes(&body, "table").len(), 1);
    let images = nodes(&body, "image");
    assert_eq!(images.len(), 1, "{body}");
    assert_eq!(
        file_bytes(&ts, &wiki, images[0]).await,
        PNG,
        "PNG round-trips"
    );
    let files = nodes(&body, "file");
    assert_eq!(files.len(), 1, "PDF listed at the end: {body}");
    assert_eq!(
        file_bytes(&ts, &wiki, files[0]).await,
        PDF,
        "PDF round-trips"
    );
    ts.teardown().await;
}

/// A byte order mark before the export moves none of its attachments, and an attachment
/// whose name fvoci keeps no file under (a hidden character, too long) is kept under a
/// name of its kind.
#[tokio::test]
async fn evernote_enex_with_a_byte_order_mark_and_unfit_names_keeps_its_files() {
    let ts = Setup::native().start().await.init_basic().await;
    let dir = TestDir::new();
    let long_name = format!("{}.pdf", "a".repeat(5000));
    let note = format!(
        "<note><title>Marked</title><content><![CDATA[<en-note><en-media hash=\"{}\" type=\"image/png\"/></en-note>]]></content>\
<resource><data encoding=\"base64\">{}</data><mime>image/png</mime><resource-attributes><file-name>photo\u{202e}gnp.exe</file-name></resource-attributes></resource>\
<resource><data encoding=\"base64\">{}</data><mime>application/pdf</mime><resource-attributes><file-name>{long_name}</file-name></resource-attributes></resource></note>\n",
        md5_hex(PNG),
        base64_lines(PNG),
        base64_lines(PDF),
    );
    let mut bytes = b"\xEF\xBB\xBF".to_vec();
    bytes.extend_from_slice(enex(&note, ENEX_DOCTYPE).as_bytes());
    let path = dir.write("Marked.enex", &bytes);
    let summary = import(&ts, &path, ImportFormat::Evernote, &NoteImport::default())
        .await
        .expect("an .enex with a byte order mark is imported");
    assert_eq!(summary.imported.files, 2, "{summary:?}");
    let (wiki, pages) = the_wiki(&ts).await;
    let body = body(&ts, &wiki, &page(&pages, "Marked").id).await;
    let images = nodes(&body, "image");
    assert_eq!(images.len(), 1, "{body}");
    assert_eq!(images[0]["attrs"]["alt"], "image.png", "{body}");
    assert_eq!(file_bytes(&ts, &wiki, images[0]).await, PNG);
    let files = nodes(&body, "file");
    assert_eq!(files.len(), 1, "{body}");
    assert_eq!(file_bytes(&ts, &wiki, files[0]).await, PDF);
    ts.teardown().await;
}

/// The same bytes attached to two notes under two names are two files, each under the
/// name its own note gave it.
#[tokio::test]
async fn evernote_enex_keeps_each_notes_name_for_the_same_bytes() {
    let ts = Setup::native().start().await.init_basic().await;
    let dir = TestDir::new();
    let note = |title: &str, name: &str| {
        format!(
            "<note><title>{title}</title><content><![CDATA[<en-note><en-media hash=\"{}\" type=\"application/pdf\"/></en-note>]]></content>\
<resource><data encoding=\"base64\">{}</data><mime>application/pdf</mime><resource-attributes><file-name>{name}</file-name></resource-attributes></resource></note>\n",
            md5_hex(PDF),
            base64_lines(PDF),
        )
    };
    let notes = [note("Report", "Q3-report.pdf"), note("Copy", "copy.pdf")].concat();
    let path = dir.write("Twice.enex", enex(&notes, ENEX_DOCTYPE).as_bytes());
    import(&ts, &path, ImportFormat::Evernote, &NoteImport::default())
        .await
        .expect("enex imported");
    let (wiki, pages) = the_wiki(&ts).await;
    let files: Vec<ListedFile> = ts
        .client
        .get(&format!("{TEST_WS}/containers/{}/files", wiki.id))
        .await
        .ok_json();
    for (title, name) in [("Report", "Q3-report.pdf"), ("Copy", "copy.pdf")] {
        let body = body(&ts, &wiki, &page(&pages, title).id).await;
        let shown = nodes(&body, "file");
        assert_eq!(shown.len(), 1, "{body}");
        let file_id = shown[0]["attrs"]["fileId"].as_str().expect("fileId");
        let file = files.iter().find(|file| file.file_id == file_id);
        assert_eq!(file.map(|file| file.name.as_str()), Some(name), "{files:?}");
        assert_eq!(file_bytes(&ts, &wiki, shown[0]).await, PDF);
    }
    ts.teardown().await;
}

/// The note of Evernote made at 23:30 UTC on 29 February 2024, 08:30 on 1 March in Seoul.
const MADE_ON_THE_FIRST_IN_SEOUL: &str = "<note><title>Leap</title><content><![CDATA[<en-note>x</en-note>]]></content><created>20240229T233000Z</created></note>\n";

/// Asserts that the one note of the workspace's wiki sits under `2024 › 2024-03`.
async fn assert_made_in_march(ts: &TestServer) {
    let (_, pages) = the_wiki(ts).await;
    let month = page(&pages, "2024-03");
    assert_eq!(
        page(&pages, "Leap").parent_id,
        month.id,
        "{:?}",
        titles(&pages)
    );
    assert_eq!(
        month.parent_id,
        page(&pages, "2024").id,
        "the month is under its year: {:?}",
        titles(&pages)
    );
    assert!(!titles(&pages).contains(&"2024-02"), "{:?}", titles(&pages));
}

/// Grouped by month, a note is under the month its importer's settings count it in.
#[tokio::test]
async fn notes_are_grouped_by_the_month_of_the_importers_time_zone() {
    let ts = Setup::native().start().await.init_basic().await;
    ts.client
        .patch("/users/me/settings", &json!({"timeZone": "Asia/Seoul"}))
        .await
        .check_ok();
    let dir = TestDir::new();
    let path = dir.write(
        "Leap.enex",
        enex(MADE_ON_THE_FIRST_IN_SEOUL, ENEX_DOCTYPE).as_bytes(),
    );
    let notes = NoteImport {
        grouping: NoteGrouping::Month,
        ..NoteImport::default()
    };
    import(&ts, &path, ImportFormat::Evernote, &notes)
        .await
        .expect("enex imported");
    assert_made_in_march(&ts).await;
    ts.teardown().await;
}

/// Where the importer's settings leave the time zone to the device, the import route
/// counts the months in the one its `X-Fvoci-Time-Zone` names.
#[tokio::test]
async fn the_import_route_groups_months_in_the_devices_time_zone() {
    let ts = Setup::native().start().await.init_basic().await;
    let bytes = enex(MADE_ON_THE_FIRST_IN_SEOUL, ENEX_DOCTYPE);
    let upload_id = crate::uploads::tus_upload_import(
        &ts.client,
        TEST_WORKSPACE_ID,
        "Leap.enex",
        bytes.as_bytes(),
    )
    .await
    .unwrap_or_else(|answer| panic!("uploaded: {}", answer.text()));
    let request = ts
        .client
        .request(reqwest::Method::POST, &format!("{TEST_WS}/archive/import"))
        .header("X-Fvoci-Time-Zone", "Asia/Seoul")
        .json(&json!({"uploadId": upload_id, "format": "evernote", "grouping": "month"}));
    Client::send(request).await.check_ok();
    assert_made_in_march(&ts).await;
    ts.teardown().await;
}

#[tokio::test]
async fn evernote_enex_with_entities_is_refused_with_nothing_stored() {
    let ts = Setup::native().start().await.init_basic().await;
    let dir = TestDir::new();
    let xxe = "<!DOCTYPE en-export [<!ENTITY xxe SYSTEM \"file:///etc/passwd\">]>";
    let note = "<note><title>&xxe;</title><content><![CDATA[<en-note/>]]></content></note>";
    let laughs = "<!DOCTYPE en-export [<!ENTITY lol \"lol\"><!ENTITY lol2 \"&lol;&lol;\">]>";
    let undeclared = "<note><title>&nbsp;x</title><content><![CDATA[<en-note/>]]></content></note>";
    let enml_entity = "<note><title>x</title><content><![CDATA[<!DOCTYPE en-note [<!ENTITY e \"x\">]><en-note>&e;</en-note>]]></content></note>";
    let cases = [
        ("xxe", enex(note, xxe)),
        ("billion laughs", enex(note, laughs)),
        ("undeclared entity", enex(undeclared, ENEX_DOCTYPE)),
        ("entity in ENML", enex(enml_entity, ENEX_DOCTYPE)),
        (
            "not xml",
            "<en-export><note><title>x</title></en-export>".to_owned(),
        ),
    ];
    for (name, text) in cases {
        let path = dir.write(&format!("{}.enex", name.replace(' ', "-")), text.as_bytes());
        let error = import(&ts, &path, ImportFormat::Evernote, &NoteImport::default())
            .await
            .expect_err(name);
        assert_eq!(error.kind(), ErrorKind::BadRequest, "{name}: {error:?}");
    }
    let wikis: Vec<Container> = ts.client.get(&format!("{TEST_WS}/wikis")).await.ok_json();
    assert!(wikis.is_empty(), "nothing stored: {wikis:?}");
    ts.teardown().await;
}

#[tokio::test]
async fn google_keep_takeout_keeps_checklists_labels_files_and_groups_by_month() {
    let ts = Setup::native().start().await.init_basic().await;
    let dir = TestDir::new();
    let groceries = json!({
        "title": "Groceries", "isPinned": true, "isArchived": false, "isTrashed": false,
        "listContent": [{"text": "apples", "isChecked": true}, {"text": "pears", "isChecked": false}],
        "labels": [{"name": "Home"}],
        "attachments": [{"filePath": "photo.jpeg", "mimetype": "image/jpeg"}],
        "annotations": [{"source": "WEBLINK", "title": "Shop", "url": "https://example.com/shop"}],
        "createdTimestampUsec": 1_684_000_000_000_000_i64,
        "userEditedTimestampUsec": 1_684_100_000_000_000_i64
    });
    let idea = json!({
        "title": "", "textContent": "An idea\nwith two lines", "isArchived": true,
        "createdTimestampUsec": 1_690_000_000_000_000_i64, "userEditedTimestampUsec": 1_690_000_000_000_000_i64
    });
    let trashed = json!({"title": "Gone", "textContent": "x", "isTrashed": true,
        "userEditedTimestampUsec": 1_690_000_000_000_000_i64});
    let bytes = zip_of(&[
        (
            "Takeout/Keep/Groceries.json",
            groceries.to_string().as_bytes(),
        ),
        ("Takeout/Keep/An idea.json", idea.to_string().as_bytes()),
        ("Takeout/Keep/Gone.json", trashed.to_string().as_bytes()),
        ("Takeout/Keep/photo.jpg", PNG),
        ("Takeout/archive_browser.html", b"<html></html>"),
    ]);
    let path = dir.write("takeout.zip", &bytes);
    let notes = NoteImport {
        grouping: NoteGrouping::Month,
        ..NoteImport::default()
    };
    let summary = import(&ts, &path, ImportFormat::Keep, &notes)
        .await
        .expect("keep");
    assert_eq!(
        summary.skipped.len(),
        1,
        "trashed note skipped: {summary:?}"
    );
    let (wiki, pages) = the_wiki(&ts).await;
    assert_eq!(wiki.title, "Google Keep");
    let groceries = page(&pages, "Groceries");
    assert_eq!(groceries.icon, "📌");
    assert_eq!(groceries.created_at, 1_684_000_000_000);
    let month = page(&pages, "2023-05");
    assert_eq!(groceries.parent_id, month.id, "grouped by month");
    assert_eq!(month.parent_id, page(&pages, "2023").id);
    let idea = page(&pages, "An idea");
    let archived = page(&pages, "보관됨 / Archived");
    let idea_month = pages
        .iter()
        .find(|p| p.id == idea.parent_id)
        .expect("month");
    assert_eq!(idea_month.title, "2023-07");
    let idea_year = pages
        .iter()
        .find(|p| p.id == idea_month.parent_id)
        .expect("year");
    assert_eq!(
        idea_year.parent_id, archived.id,
        "archived above its months"
    );
    let body = body(&ts, &wiki, &groceries.id).await;
    assert_eq!(nodes(&body, "taskItem").len(), 2, "{body}");
    assert!(text_of(&body).contains("Home"), "{body}");
    let images = nodes(&body, "image");
    assert_eq!(images.len(), 1, "{body}");
    assert_eq!(file_bytes(&ts, &wiki, images[0]).await, PNG);
    ts.teardown().await;
}

#[tokio::test]
async fn bear_textbundles_keep_tags_assets_links_and_dates() {
    let ts = Setup::native().start().await.init_basic().await;
    let dir = TestDir::new();
    let info = json!({"net.shinyfrog.bear": {
        "creationDate": "2021-03-04T05:06:07Z", "modificationDate": "2021-04-05T06:07:08Z",
        "pinned": 1, "trashed": 0, "archived": 0
    }});
    let trashed = json!({"net.shinyfrog.bear": {"trashed": 1}});
    let bytes = zip_of(&[
        (
            "Bear/Plan.textbundle/text.md",
            b"# Plan\nWork on it #work/projects and #multi word tag#.\n\n![](assets/pic.png)\n\nSee [[Notes]] and [the pdf](assets/spec%20v1.pdf).",
        ),
        ("Bear/Plan.textbundle/info.json", info.to_string().as_bytes()),
        ("Bear/Plan.textbundle/assets/pic.png", PNG),
        ("Bear/Plan.textbundle/assets/spec v1.pdf", PDF),
        ("Bear/Notes.textbundle/text.md", b"# Notes\n- one\n- two"),
        ("Bear/Notes.textbundle/info.json", b"[\"not\", \"Bear's\"]"),
        ("Bear/Old.textbundle/text.md", b"# Old\nbye"),
        ("Bear/Old.textbundle/info.json", trashed.to_string().as_bytes()),
    ]);
    let path = dir.write("backup.bear2bk", &bytes);
    let summary = import(&ts, &path, ImportFormat::Bear, &NoteImport::default())
        .await
        .expect("bear");
    assert!(
        summary
            .warnings
            .iter()
            .any(|warning| warning.item.ends_with("Notes.textbundle/info.json")),
        "an info.json Bear does not write is told: {summary:?}"
    );
    let (wiki, pages) = the_wiki(&ts).await;
    assert_eq!(titles(&pages).len(), 2, "{:?}", titles(&pages));
    let plan = page(&pages, "Plan");
    assert_eq!(plan.created_at, 1_614_834_367_000);
    assert_eq!(plan.icon, "📌");
    let body = body(&ts, &wiki, &plan.id).await;
    let text = text_of(&body);
    assert!(text.contains("work/projects · multi word tag"), "{text}");
    assert!(
        text.contains("#work/projects"),
        "tag kept in the text: {text}"
    );
    let references = nodes(&body, "reference");
    assert_eq!(references.len(), 1, "{body}");
    assert_eq!(references[0]["attrs"]["id"], page(&pages, "Notes").id);
    assert_eq!(file_bytes(&ts, &wiki, nodes(&body, "image")[0]).await, PNG);
    assert_eq!(file_bytes(&ts, &wiki, nodes(&body, "file")[0]).await, PDF);
    ts.teardown().await;
}

#[tokio::test]
async fn apple_notes_html_keeps_folders_and_attachments() {
    let ts = Setup::native().start().await.init_basic().await;
    let dir = TestDir::new();
    let bytes = zip_of(&[
        (
            "Notes/Work/Meeting.html",
            b"<html><head><title>Meeting</title></head><body><h1>Meeting</h1><ul><li>agenda</li></ul><img src=\"attachments/board%20photo.png\"><script>alert(1)</script></body></html>",
        ),
        ("Notes/Work/attachments/board photo.png", PNG),
        ("Notes/Home/List.md", b"# List\n- [ ] milk"),
    ]);
    let path = dir.write("apple.zip", &bytes);
    import(&ts, &path, ImportFormat::AppleNotes, &NoteImport::default())
        .await
        .expect("apple notes");
    let (wiki, pages) = the_wiki(&ts).await;
    let meeting = page(&pages, "Meeting");
    assert_eq!(meeting.parent_id, page(&pages, "Work").id);
    assert_eq!(page(&pages, "List").parent_id, page(&pages, "Home").id);
    let body = body(&ts, &wiki, &meeting.id).await;
    assert!(!text_of(&body).contains("alert"), "{body}");
    assert_eq!(file_bytes(&ts, &wiki, nodes(&body, "image")[0]).await, PNG);
    ts.teardown().await;
}

/// A file that can be no note (not UTF-8, holding U+0000) is passed over and said so;
/// the import goes on with the rest. A Takeout's other products are not read as notes.
#[tokio::test]
async fn a_file_that_can_be_no_note_is_passed_over_not_the_import_failed() {
    let ts = Setup::native().start().await.init_basic().await;
    let dir = TestDir::new();
    let kept = json!({"title": "Kept", "textContent": "x", "userEditedTimestampUsec": 1_690_000_000_000_000_i64});
    let bytes = zip_of(&[
        ("Takeout/Keep/Kept.json", kept.to_string().as_bytes()),
        ("Takeout/Keep/Broken.json", b"{\"title\": \"\xff\xfe\"}"),
        ("Takeout/Keep/Nul.json", b"{\"title\": \"a\x00b\"}"),
        ("Takeout/Chrome/History.json", b"\xff not even JSON"),
    ]);
    let path = dir.write("takeout.zip", &bytes);
    let summary = import(&ts, &path, ImportFormat::Keep, &NoteImport::default())
        .await
        .expect("keep imported without the two files");
    let skipped: Vec<&str> = summary
        .skipped
        .iter()
        .map(|one| one.item.as_str())
        .collect();
    assert_eq!(
        skipped,
        ["Takeout/Keep/Broken.json", "Takeout/Keep/Nul.json"],
        "{summary:?}"
    );
    let (_, pages) = the_wiki(&ts).await;
    assert_eq!(titles(&pages), ["Kept"]);

    // An Apple Notes export with a text file in EUC-KR beside its notes.
    let bytes = zip_of(&[
        ("Notes/Home/List.md", b"# List\n- [ ] milk".as_slice()),
        ("Notes/Home/memo-euc-kr.txt", b"\xb8\xde\xb8\xf0"),
    ]);
    let path = dir.write("apple.zip", &bytes);
    let summary = import(&ts, &path, ImportFormat::AppleNotes, &NoteImport::default())
        .await
        .expect("apple notes imported without the file");
    assert_eq!(summary.skipped.len(), 1, "{summary:?}");
    ts.teardown().await;
}

#[tokio::test]
async fn logseq_graph_resolves_links_block_refs_namespaces_and_journals() {
    let ts = Setup::native().start().await.init_basic().await;
    let dir = TestDir::new();
    let bytes = zip_of(&[
        ("my-graph/pages/Project.md", b"- The project\n- Child pages below".as_slice()),
        (
            "my-graph/pages/Project___Alpha.md",
            b"alias:: Alpha Plan\n\n- ## Goals\n\t- TODO ship it\n\t  id:: 650000aa-0000-4000-8000-000000000001\n\t\t- DONE design\n- ![shot](../assets/shot.png)",
        ),
        (
            "my-graph/journals/2024_01_31.md",
            b"- Worked on [[Project/Alpha]] and [[Alpha Plan]]\n\t- see ((650000aa-0000-4000-8000-000000000001))",
        ),
        ("my-graph/assets/shot.png", PNG),
        ("my-graph/logseq/config.edn", b"{:meta/version 1}"),
    ]);
    let path = dir.write("graph.zip", &bytes);
    import(&ts, &path, ImportFormat::Logseq, &NoteImport::default())
        .await
        .expect("logseq");
    let (wiki, pages) = the_wiki(&ts).await;
    assert_eq!(wiki.title, "my-graph");
    let alpha = page(&pages, "Alpha");
    assert_eq!(
        alpha.parent_id,
        page(&pages, "Project").id,
        "namespace nests"
    );
    let day = page(&pages, "2024-01-31");
    let month = page(&pages, "2024-01");
    assert_eq!(day.parent_id, month.id);
    let year = page(&pages, "2024");
    assert_eq!(month.parent_id, year.id);
    assert_eq!(year.parent_id, page(&pages, "일간 노트 / Journals").id);
    let journal = body(&ts, &wiki, &day.id).await;
    let references = nodes(&journal, "reference");
    assert_eq!(references.len(), 3, "two links and a block ref: {journal}");
    assert!(
        references
            .iter()
            .all(|r| r["attrs"]["id"] == alpha.id.as_str())
    );
    assert!(text_of(&journal).contains("ship it"), "{journal}");
    let alpha_body = body(&ts, &wiki, &alpha.id).await;
    assert_eq!(nodes(&alpha_body, "heading").len(), 1, "{alpha_body}");
    assert_eq!(nodes(&alpha_body, "taskItem").len(), 2, "{alpha_body}");
    assert_eq!(
        file_bytes(&ts, &wiki, nodes(&alpha_body, "image")[0]).await,
        PNG
    );
    ts.teardown().await;
}

#[tokio::test]
async fn roam_json_imports_pages_block_refs_and_daily_notes() {
    let ts = Setup::native().start().await.init_basic().await;
    let dir = TestDir::new();
    let export = json!([
        {"title": "Topic", "create-time": 1_600_000_000_000_i64, "edit-time": 1_600_000_100_000_i64,
         "children": [
            {"string": "Overview", "uid": "aaaaaaaaa", "heading": 2, "children": [
                {"string": "{{[[TODO]]}} read __this__", "uid": "bbbbbbbbb"}
            ]}
         ]},
        {"title": "January 31st, 2024", "uid": "01-31-2024", "children": [
            {"string": "Met about [[Topic]] and ((bbbbbbbbb))", "uid": "ccccccccc"}
        ]}
    ]);
    let path = dir.write("roam.json", export.to_string().as_bytes());
    import(&ts, &path, ImportFormat::Roam, &NoteImport::default())
        .await
        .expect("roam");
    let (wiki, pages) = the_wiki(&ts).await;
    assert_eq!(wiki.title, "Roam Research");
    let topic = page(&pages, "Topic");
    assert_eq!(topic.created_at, 1_600_000_000_000);
    let day = page(&pages, "2024-01-31");
    assert_eq!(day.parent_id, page(&pages, "2024-01").id);
    let journal = body(&ts, &wiki, &day.id).await;
    let references = nodes(&journal, "reference");
    assert_eq!(references.len(), 2, "{journal}");
    assert!(text_of(&journal).contains("read this"), "{journal}");
    let topic_body = body(&ts, &wiki, &topic.id).await;
    assert_eq!(nodes(&topic_body, "heading").len(), 1, "{topic_body}");
    assert_eq!(nodes(&topic_body, "taskItem").len(), 1, "{topic_body}");
    ts.teardown().await;
}

const HOUR: i64 = 60 * 60 * 1000;

/// Holds each statement of the import's that a gate names, until the test takes the gate
/// away: the reservation of its second file's room, before the file streams (one is
/// listed already), and the first insert of its transaction.
async fn gate_the_import(ts: &TestServer) {
    for statement in [
        "CREATE TABLE import_gates (gate text PRIMARY KEY)",
        "INSERT INTO import_gates VALUES ('second file'), ('transaction')",
        "CREATE FUNCTION import_gate() RETURNS trigger LANGUAGE plpgsql SECURITY DEFINER AS $$ \
         BEGIN \
           IF TG_ARGV[0] = 'transaction' OR EXISTS (SELECT 1 FROM staged_blob_refs) THEN \
             WHILE EXISTS (SELECT 1 FROM import_gates WHERE gate = TG_ARGV[0]) LOOP \
               PERFORM pg_sleep(0.01); \
             END LOOP; \
           END IF; \
           RETURN NEW; \
         END $$",
        "CREATE TRIGGER second_file_gate BEFORE INSERT ON storage_reservations \
         FOR EACH ROW EXECUTE FUNCTION import_gate('second file')",
        "CREATE TRIGGER transaction_gate BEFORE INSERT ON containers \
         FOR EACH ROW EXECUTE FUNCTION import_gate('transaction')",
    ] {
        ts.execute_as_administrator(statement).await;
    }
}

/// Waits until the import stands at the gate before its statement `insert`, and lets it
/// through once `then` is done.
async fn at_the_gate(ts: &TestServer, gate: &str, insert: &str, then: impl Future<Output = ()>) {
    let waiting = format!(
        "SELECT count(*)::text FROM pg_stat_activity WHERE datname = current_database() \
         AND wait_event = 'PgSleep' AND query LIKE '{insert}%'"
    );
    tokio::time::timeout(std::time::Duration::from_secs(20), async {
        while ts
            .app
            .store()
            .system()
            .texts_unchecked(&waiting)
            .await
            .expect("read")
            != ["1"]
        {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("the import comes to the gate {gate}"));
    then.await;
    ts.execute_as_administrator(&format!("DELETE FROM import_gates WHERE gate = '{gate}'"))
        .await;
}

async fn listings(ts: &TestServer) -> Vec<String> {
    ts.app
        .store()
        .system()
        .texts_unchecked("SELECT count(*)::text FROM staged_blob_refs")
        .await
        .expect("the listings are counted")
}

/// An import that goes on past the time its first file was listed for keeps its files
/// listed: three hours pass before its second file, two more before its transaction,
/// and the housekeeping then, past the first file's time, gives none of them back. The
/// import records both.
#[tokio::test]
async fn an_import_longer_than_a_listings_time_keeps_its_files_listed() {
    let ts = Setup::native().start().await.init_basic().await;
    let start = ts.app.store().now_millis();
    let now = Arc::new(AtomicI64::new(start));
    let read = Arc::clone(&now);
    ts.app
        .store()
        .clock()
        .set_source(move || read.load(Ordering::SeqCst));
    let dir = TestDir::new();
    let path = dir.write(
        "Recipes.enex",
        enex(&enex_note_with_files(), ENEX_DOCTYPE).as_bytes(),
    );
    let notes = NoteImport {
        grouping: NoteGrouping::None,
        file_name: Some("Recipes.enex".to_owned()),
        ..NoteImport::default()
    };
    gate_the_import(&ts).await;

    let later = async {
        at_the_gate(
            &ts,
            "second file",
            "INSERT INTO storage_reservations",
            async {
                now.store(start + 3 * HOUR, Ordering::SeqCst);
            },
        )
        .await;
        at_the_gate(&ts, "transaction", "INSERT INTO containers", async {
            now.store(start + 5 * HOUR, Ordering::SeqCst);
            remove_doomed(&ts, start + 5 * HOUR).await;
            assert_eq!(listings(&ts).await, ["2"], "both files are listed still");
        })
        .await;
    };
    let (summary, ()) = tokio::join!(import(&ts, &path, ImportFormat::Evernote, &notes), later);
    let summary = summary.expect("the import records its files");
    assert_eq!(summary.imported.files, 2, "{summary:?}");
    assert_eq!(listings(&ts).await, ["0"]);
    ts.teardown().await;
}
