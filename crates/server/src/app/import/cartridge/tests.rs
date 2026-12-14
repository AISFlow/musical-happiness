//! A cartridge as Canvas exports one, converted: the outline two deep, the pages written
//! without their scripts, the files staged once, a quiz's answers in a toggle, and what
//! is not imported counted.

use std::fmt::Write as _;
use std::io::{Cursor, Write as _};
use std::path::{Path, PathBuf};

use fvoci_model::{BlockType, ContainerKind, new_id};
use zip::write::SimpleFileOptions;

use super::convert_cartridge;
use crate::app::import::bundle::SafeBundle;
use crate::app::import::summary::{BundleLimits, ImportWarningCode};

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("fvoci-cartridge-{}", new_id()));
        std::fs::create_dir_all(&path).expect("create temp dir");
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        if let Err(error) = std::fs::remove_dir_all(&self.0) {
            eprintln!("the temp dir {} stays: {error}", self.0.display());
        }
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

const MANIFEST: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<manifest identifier="m" xmlns="http://www.imsglobal.org/xsd/imsccv1p1/imscp_v1p1" xmlns:lomimscc="http://ltsc.ieee.org/xsd/imsccv1p1/LOM/manifest">
  <metadata><lomimscc:lom><lomimscc:general><lomimscc:title><lomimscc:string>데이터베이스 개론</lomimscc:string></lomimscc:title></lomimscc:general></lomimscc:lom></metadata>
  <organizations><organization identifier="o" structure="rooted-hierarchy"><item identifier="LearningModules">
    <item identifier="m1"><title>1주차</title>
      <item identifier="i1" identifierref="r1"><title>강의 노트</title></item>
      <item identifier="h1"><title>읽을거리</title>
        <item identifier="i2" identifierref="r2"><title>퀴즈 1</title></item>
      </item>
      <item identifier="i5" identifierref="r5"><title>외부 도구</title></item>
    </item>
    <item identifier="m2" identifierref="r3"><title>참고 링크</title></item>
  </item></organization></organizations>
  <resources>
    <resource identifier="r1" type="webcontent" href="wiki_content/notes.html"><file href="wiki_content/notes.html"/><dependency identifierref="r4"/></resource>
    <resource identifier="r2" type="imsqti_xmlv1p2/imscc_xmlv1p1/assessment"><file href="r2/assessment_qti.xml"/></resource>
    <resource identifier="r3" type="imswl_xmlv1p1"><file href="r3.xml"/></resource>
    <resource identifier="r4" type="webcontent" href="web_resources/ER Diagram.png"><file href="web_resources/ER Diagram.png"/><file href="web_resources/schema.sql"/><dependency identifierref="r1"/></resource>
    <resource identifier="r5" type="imsbasiclti_xmlv1p0"><file href="r5.xml"/></resource>
    <resource identifier="r6" type="webcontent" href="web_resources/syllabus.pdf"><file href="web_resources/syllabus.pdf"/></resource>
    <resource identifier="r7" type="webcontent" href="web_resources/huge.bin"><file href="web_resources/huge.bin"/></resource>
  </resources>
</manifest>"#;

const NOTES: &str = r#"<html><head><title>x</title><script>alert('x')</script></head><body><h2>관계 모델</h2><p>A <b>relation</b> is a set of tuples.</p><p><img src="$IMS-CC-FILEBASE$/ER%20Diagram.png" alt="ER"></p><p><a href="https://www.postgresql.org/">PostgreSQL</a> <a href="javascript:alert(1)">bad</a></p></body></html>"#;

const QUIZ: &str = r#"<questestinterop><assessment ident="a" title="퀴즈 1"><section ident="s"><item ident="q1"><presentation><material><mattext texttype="text/plain">2NF?</mattext></material><response_lid ident="r"><render_choice><response_label ident="c1"><material><mattext>yes</mattext></material></response_label><response_label ident="c2"><material><mattext>no</mattext></material></response_label></render_choice></response_lid></presentation><resprocessing><respcondition><conditionvar><varequal respident="r">c1</varequal></conditionvar><setvar action="Set">100</setvar></respcondition></resprocessing></item></section></assessment></questestinterop>"#;

const LINK: &str = r#"<webLink><title>PostgreSQL docs</title><url href="https://www.postgresql.org/docs/"/></webLink>"#;

async fn converted(max_file_bytes: u64) -> crate::app::import::staged::StagedArchive {
    let dir = TempDir::new();
    let path = dir.0.join("course.imscc");
    let huge = vec![b'x'; 4096];
    write_zip(
        &path,
        &[
            ("imsmanifest.xml", MANIFEST.as_bytes()),
            ("wiki_content/notes.html", NOTES.as_bytes()),
            ("web_resources/ER Diagram.png", b"\x89PNG\r\n\x1a\nfake"),
            ("web_resources/schema.sql", b"CREATE TABLE t (id int);"),
            ("web_resources/syllabus.pdf", b"%PDF-1.4 fake"),
            ("web_resources/huge.bin", &huge),
            ("r2/assessment_qti.xml", QUIZ.as_bytes()),
            ("r3.xml", LINK.as_bytes()),
            ("r5.xml", b"<cartridge_basiclti_link/>"),
        ],
    );
    let bundle = SafeBundle::open(&path, &dir.0, BundleLimits::default())
        .await
        .expect("a valid bundle");
    let limits = BundleLimits {
        max_file_bytes,
        ..BundleLimits::default()
    };
    convert_cartridge(&bundle, &limits, "course.imscc")
        .await
        .expect("a cartridge")
}

fn body_text(block: &fvoci_model::Block) -> String {
    block.body.as_ref().map_or_else(String::new, |body| {
        serde_json::to_string(body).expect("a body serializes")
    })
}

#[tokio::test]
async fn modules_become_chapters_and_items_units_two_deep_in_order() {
    let staged = converted(1024).await;
    let course = &staged.containers[0];
    assert_eq!(course.container.kind, ContainerKind::Course);
    assert_eq!(course.container.title, "데이터베이스 개론");
    let outline: Vec<(BlockType, &str, bool)> = course
        .blocks
        .iter()
        .map(|b| (b.block_type, b.title.as_str(), b.parent_id.is_empty()))
        .collect();
    assert_eq!(
        outline,
        [
            (BlockType::Chapter, "1주차", true),
            (BlockType::Unit, "강의 노트", false),
            (BlockType::Unit, "퀴즈 1", false),
            (BlockType::Unit, "참고 링크", true),
            (BlockType::Unit, "강의 자료", true),
        ],
        "a quiz nested three deep comes up into its module's chapter"
    );
    let chapter = &course.blocks[0].id;
    assert!(
        course.blocks[1..3]
            .iter()
            .all(|unit| &unit.parent_id == chapter)
    );
}

#[tokio::test]
async fn a_page_is_written_without_its_script_and_its_files_are_staged_once() {
    let staged = converted(1024).await;
    let course = &staged.containers[0];
    let notes = body_text(&course.blocks[1]);
    assert!(notes.contains("관계 모델") && notes.contains("relation"));
    assert!(!notes.contains("alert"), "a script is not written: {notes}");
    assert!(notes.contains("https://www.postgresql.org/"));
    assert!(!notes.contains("javascript:"));
    assert!(
        notes.contains("\"image\""),
        "the page's image is an image: {notes}"
    );
    assert!(
        notes.contains("\"file\""),
        "a dependency's file is attached: {notes}"
    );
    let names: Vec<&str> = course
        .files
        .iter()
        .map(|f| f.original_name.as_str())
        .collect();
    assert_eq!(names.iter().filter(|n| **n == "ER Diagram.png").count(), 1);
    assert!(names.contains(&"schema.sql"), "{names:?}");
    assert!(
        names.contains(&"syllabus.pdf"),
        "the course's own files are listed: {names:?}"
    );
}

#[tokio::test]
async fn a_quiz_keeps_its_answers_in_a_toggle_and_a_link_its_address() {
    let staged = converted(1024).await;
    let course = &staged.containers[0];
    let quiz = body_text(&course.blocks[2]);
    assert!(
        quiz.contains("\"details\""),
        "the answers are hidden: {quiz}"
    );
    assert!(quiz.contains("정답 보기") && quiz.contains("A. yes"));
    let link = body_text(&course.blocks[3]);
    assert!(link.contains("https://www.postgresql.org/docs/"));
}

#[tokio::test]
async fn a_tool_and_a_file_past_the_largest_are_left_out_and_counted() {
    let staged = converted(1024).await;
    let skipped = &staged.summary.skipped;
    assert!(
        skipped
            .iter()
            .any(|w| w.code == ImportWarningCode::UnsupportedEntrySkipped && w.item == "외부 도구"),
        "{skipped:?}"
    );
    assert!(
        skipped.iter().any(|w| w.item == "web_resources/huge.bin"),
        "{skipped:?}"
    );
    let names: Vec<&str> = staged.containers[0]
        .files
        .iter()
        .map(|f| f.original_name.as_str())
        .collect();
    assert!(!names.contains(&"huge.bin"));
}

#[tokio::test]
async fn a_page_not_utf8_or_holding_nul_is_left_out_and_counted_not_fatal() {
    const PAGES: &str = r#"<manifest><organizations><organization><item identifier="root">
      <item identifier="a" identifierref="ra"><title>읽히는 쪽</title></item>
      <item identifier="b" identifierref="rb"><title>널 문자</title></item>
      <item identifier="c" identifierref="rc"><title>깨진 글자</title></item>
      <item identifier="m"><title>빈 장</title>
        <item identifier="d" identifierref="rb"><title>다시 널 문자</title></item>
      </item>
    </item></organization></organizations><resources>
      <resource identifier="ra" type="webcontent" href="a.html"><file href="a.html"/></resource>
      <resource identifier="rb" type="webcontent" href="b.html"><file href="b.html"/></resource>
      <resource identifier="rc" type="webcontent" href="c.html"><file href="c.html"/></resource>
    </resources></manifest>"#;
    let dir = TempDir::new();
    let path = dir.0.join("pages.imscc");
    write_zip(
        &path,
        &[
            ("imsmanifest.xml", PAGES.as_bytes()),
            ("a.html", b"<p>kept</p>"),
            ("b.html", b"<p>a\0b</p>"),
            ("c.html", b"<p>\xff\xfe</p>"),
        ],
    );
    let bundle = SafeBundle::open(&path, &dir.0, BundleLimits::default())
        .await
        .expect("a valid bundle");
    let staged = convert_cartridge(&bundle, &BundleLimits::default(), "pages.imscc")
        .await
        .expect("a course, with the page that reads");
    assert!(body_text(&staged.containers[0].blocks[0]).contains("kept"));
    let titles: Vec<&str> = staged.containers[0]
        .blocks
        .iter()
        .map(|b| b.title.as_str())
        .collect();
    assert_eq!(titles, ["읽히는 쪽"], "no empty unit, no empty chapter");
    let skipped = &staged.summary.skipped;
    for page in ["b.html", "c.html"] {
        let times = skipped.iter().filter(|w| w.item == page).count();
        assert_eq!(times, 1, "{page}, read and counted once: {skipped:?}");
    }
}

#[tokio::test]
async fn the_course_files_are_listed_past_any_number_of_pages() {
    let mut pages = String::new();
    let mut entries: Vec<(String, Vec<u8>)> = Vec::new();
    for page in 0..600 {
        write!(pages, "<file href=\"p/{page:03}.html\"/>").expect("a file of the resource");
        entries.push((format!("p/{page:03}.html"), b"<p>x</p>".to_vec()));
    }
    let manifest = format!(
        r#"<manifest><organizations><organization><item identifier="root">
      <item identifier="a" identifierref="ra"><title>첫 쪽</title></item>
    </item></organization></organizations><resources>
      <resource identifier="ra" type="webcontent" href="a.html"><file href="a.html"/></resource>
      <resource identifier="rb" type="webcontent">{pages}</resource>
      <resource identifier="rc" type="webcontent" href="handout.pdf"><file href="handout.pdf"/></resource>
    </resources></manifest>"#
    );
    entries.push(("imsmanifest.xml".to_owned(), manifest.into_bytes()));
    entries.push(("a.html".to_owned(), b"<p>first</p>".to_vec()));
    entries.push(("handout.pdf".to_owned(), b"%PDF-1.4".to_vec()));
    let dir = TempDir::new();
    let path = dir.0.join("files.imscc");
    let borrowed: Vec<(&str, &[u8])> = entries
        .iter()
        .map(|(name, bytes)| (name.as_str(), bytes.as_slice()))
        .collect();
    write_zip(&path, &borrowed);
    let bundle = SafeBundle::open(&path, &dir.0, BundleLimits::default())
        .await
        .expect("a valid bundle");
    let staged = convert_cartridge(&bundle, &BundleLimits::default(), "files.imscc")
        .await
        .expect("a course");
    let names: Vec<&str> = staged.containers[0]
        .files
        .iter()
        .map(|f| f.original_name.as_str())
        .collect();
    assert_eq!(names, ["handout.pdf"]);
}

#[tokio::test]
async fn files_named_with_a_hash_or_a_percent_and_an_escaped_file_base_are_kept() {
    let manifest = r#"<manifest><organizations><organization><item identifier="root">
      <item identifier="i1" identifierref="r1"><title>Lab</title></item>
    </item></organization></organizations><resources>
      <resource identifier="r1" type="webcontent" href="wiki_content/lab.html"><file href="wiki_content/lab.html"/><dependency identifierref="r2"/></resource>
      <resource identifier="r2" type="webcontent"><file href="web_resources/Lab%20%231.pdf"/><file href="web_resources/50%25.pdf"/></resource>
      <resource identifier="r3" type="webcontent" href="web_resources/pic.png"><file href="web_resources/pic.png"/></resource>
    </resources></manifest>"#;
    let page = r#"<p>Read it.</p><p><img src="%24IMS-CC-FILEBASE%24/pic.png" alt="pic"></p>"#;
    let dir = TempDir::new();
    let path = dir.0.join("lab.imscc");
    write_zip(
        &path,
        &[
            ("imsmanifest.xml", manifest.as_bytes()),
            ("wiki_content/lab.html", page.as_bytes()),
            ("web_resources/Lab #1.pdf", b"%PDF-1.4 a"),
            ("web_resources/50%.pdf", b"%PDF-1.4 b"),
            ("web_resources/pic.png", b"\x89PNG\r\n\x1a\nfake"),
        ],
    );
    let bundle = SafeBundle::open(&path, &dir.0, BundleLimits::default())
        .await
        .expect("a valid bundle");
    let staged = convert_cartridge(&bundle, &BundleLimits::default(), "lab.imscc")
        .await
        .expect("a course");
    let course = &staged.containers[0];
    let names: Vec<&str> = course
        .files
        .iter()
        .map(|f| f.original_name.as_str())
        .collect();
    for name in ["Lab #1.pdf", "50%.pdf", "pic.png"] {
        assert!(names.contains(&name), "{name} is kept: {names:?}");
    }
    let lab = course
        .blocks
        .iter()
        .find(|block| block.title == "Lab")
        .expect("the lab's unit");
    let text = body_text(lab);
    assert!(
        text.contains("\"image\""),
        "the escaped file base names the image: {text}"
    );
    assert!(
        text.contains("\"file\""),
        "the lab's files are attached: {text}"
    );
}

/// The first organization keeps at most 4,000 items: the one past them is left out and
/// counted, and so are the items it holds.
#[test]
fn items_past_the_most_a_manifest_keeps_are_left_out_and_counted() {
    use std::fmt::Write as _;
    let mut manifest = String::from("<manifest><organizations><organization>");
    for index in 0..4_001 {
        write!(
            manifest,
            "<item identifier=\"i{index}\"><title>t{index}</title></item>"
        )
        .expect("an item");
    }
    manifest.push_str("</organization></organizations><resources/></manifest>");
    let read = super::manifest::read_manifest(manifest.as_bytes()).expect("a manifest");
    assert_eq!(read.items.len(), 4_000);
    let last = read.items.last().map(|item| item.title.as_str());
    assert_eq!(last, Some("t3999"));
    assert_eq!(read.left_out, 1);
}

/// A manifest whose walk is long: `bulk` elements the reader passes over, and an
/// outline of 2,000 units.
fn long_manifest(bulk: usize) -> String {
    let mut text = String::from("<manifest><metadata>");
    for i in 0..bulk {
        write!(text, "<x n=\"{i}\"/>").expect("a string");
    }
    text.push_str(r#"</metadata><organizations><organization><item identifier="root">"#);
    let mut resources = String::new();
    for i in 0..2_000 {
        write!(
            text,
            r#"<item identifier="i{i}" identifierref="r{i}"><title>Unit {i}</title></item>"#
        )
        .expect("a string");
        write!(
            resources,
            r#"<resource identifier="r{i}" type="webcontent" href="p/{i}.html"><file href="p/{i}.html"/></resource>"#
        )
        .expect("a string");
    }
    write!(
        text,
        "</item></organization></organizations><resources>{resources}</resources></manifest>"
    )
    .expect("a string");
    text
}

/// How long reading `manifest` and planning its outline take on this thread.
fn time_alone(manifest: &str) -> std::time::Duration {
    let started = std::time::Instant::now();
    let read = super::manifest::read_manifest(manifest.as_bytes()).expect("a manifest");
    let mut summary = crate::app::import::summary::ImportSummary::default();
    let entries = super::sources::Entries::new(&[]);
    let _plan = super::outline::plan_outline(&read, &entries, &mut summary);
    started.elapsed()
}

#[test]
fn the_manifest_is_read_and_planned_off_the_runtime() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};

    // A walk long enough to tell a held thread from a free one, within the manifest cap.
    let most = usize::try_from(super::manifest::MAX_MANIFEST_BYTES).expect("a size");
    let mut bulk = 50_000;
    let (manifest, alone) = loop {
        let manifest = long_manifest(bulk);
        let alone = time_alone(&manifest);
        if alone >= Duration::from_millis(100) || manifest.len() * 2 > most {
            break (manifest, alone);
        }
        bulk *= 2;
    };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .expect("a runtime");
    let held = runtime.block_on(async {
        let done = Arc::new(AtomicBool::new(false));
        let ticker = tokio::spawn({
            let done = Arc::clone(&done);
            async move {
                let (mut longest, mut last) = (Duration::ZERO, Instant::now());
                while !done.load(Ordering::Relaxed) {
                    tokio::time::sleep(Duration::from_millis(1)).await;
                    let now = Instant::now();
                    longest = longest.max(now - last);
                    last = now;
                }
                longest
            }
        });
        tokio::task::yield_now().await;
        super::read_and_plan(manifest, super::sources::Entries::new(&[]))
            .await
            .expect("the manifest is read and planned");
        done.store(true, Ordering::Relaxed);
        ticker.await.expect("the ticker ends")
    });
    assert!(
        held < alone / 2,
        "the runtime's one thread went {held:?} without a turn, while the walk takes {alone:?}"
    );
}

#[tokio::test]
async fn a_pages_own_files_are_attached_and_one_its_body_shows_is_not_attached_again() {
    let manifest = r#"<manifest><organizations><organization><item identifier="root">
      <item identifier="i1" identifierref="r1"><title>Week 1</title></item>
    </item></organization></organizations><resources>
      <resource identifier="r1" type="webcontent" href="week1/page.html"><file href="week1/page.html"/><file href="week1/handout.pdf"/><file href="week1/shown.pdf"/><file href="week1/more.xml"/></resource>
    </resources></manifest>"#;
    let page = r#"<p>Read <a href="shown.pdf">the shown one</a> first.</p>"#;
    let dir = TempDir::new();
    let path = dir.0.join("week.imscc");
    write_zip(
        &path,
        &[
            ("imsmanifest.xml", manifest.as_bytes()),
            ("week1/page.html", page.as_bytes()),
            ("week1/handout.pdf", b"%PDF-1.4 handout"),
            ("week1/shown.pdf", b"%PDF-1.4 shown"),
            ("week1/more.xml", b"<more/>"),
        ],
    );
    let bundle = SafeBundle::open(&path, &dir.0, BundleLimits::default())
        .await
        .expect("a valid bundle");
    let staged = convert_cartridge(&bundle, &BundleLimits::default(), "week.imscc")
        .await
        .expect("a course");
    let course = &staged.containers[0];
    let mut names: Vec<&str> = course
        .files
        .iter()
        .map(|f| f.original_name.as_str())
        .collect();
    names.sort_unstable();
    assert_eq!(
        names,
        ["handout.pdf", "shown.pdf"],
        "the page's own files, each once; no page or XML"
    );
    let week = course
        .blocks
        .iter()
        .find(|block| block.title == "Week 1")
        .expect("the week's unit");
    let text = body_text(week);
    let placeholder = |name: &str| {
        let file = course.files.iter().find(|f| f.original_name == name);
        format!("\"fileId\":\"{}\"", file.expect("staged").placeholder)
    };
    assert_eq!(
        (
            text.matches(&placeholder("handout.pdf")).count(),
            text.matches(&placeholder("shown.pdf")).count(),
        ),
        (1, 1),
        "the handout attached, the file the body shows not attached again: {text}"
    );
}

#[tokio::test]
async fn convert_cartridge_truncates_overlong_manifest_title_with_warning() {
    let long_title = "C".repeat(300);
    let manifest = format!(
        r#"<manifest>
          <metadata><lom><general><title><string>{long_title}</string></title></general></lom></metadata>
          <organizations><organization><item identifier="root">
            <item identifier="i1" identifierref="r1"><title>Lesson 1</title></item>
          </item></organization></organizations>
          <resources>
            <resource identifier="r1" type="webcontent" href="lesson.html"><file href="lesson.html"/></resource>
          </resources>
        </manifest>"#
    );
    let dir = TempDir::new();
    let path = dir.0.join("long.imscc");
    write_zip(
        &path,
        &[
            ("imsmanifest.xml", manifest.as_bytes()),
            ("lesson.html", b"<p>Hello world</p>"),
        ],
    );
    let bundle = SafeBundle::open(&path, &dir.0, BundleLimits::default())
        .await
        .expect("a valid bundle");
    let staged = convert_cartridge(&bundle, &BundleLimits::default(), "long.imscc")
        .await
        .expect("staged course");
    assert_eq!(
        staged.containers[0].container.title.chars().count(),
        fvoci_model::CONTAINER_TITLE_MAX_CHARS,
        "manifest title truncated to CONTAINER_TITLE_MAX_CHARS"
    );
    assert!(
        staged
            .summary
            .warnings
            .iter()
            .any(|w| w.code == crate::app::import::summary::ImportWarningCode::ContentTruncated),
        "expected ContentTruncated warning: {:?}",
        staged.summary.warnings
    );
}
