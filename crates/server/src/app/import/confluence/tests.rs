//! The Confluence importer: storage format and the HTML export written as Markdown
//! (callouts, code, toggles, tables, tasks, links, images), `entities.xml` read with
//! no document type, an XML and an HTML export staged as a wiki with its tree, files
//! and comments, and the tree held to a wiki's depth.

use std::io::{Cursor, Write as _};
use std::path::{Path, PathBuf};
use std::time::Duration;

use fvoci_model::{BlockType, PageLimits, new_id};
use zip::write::SimpleFileOptions;

use super::convert_confluence_bundle;
use super::emit::{Targets, page_markdown};
use super::entities::read_entities;
use super::plan::{Node, place_pages};
use super::storage::prepare_storage;
use crate::app::import::bundle::SafeBundle;
use crate::app::import::staged::{FileSource, StagedArchive};
use crate::app::import::summary::{BundleLimits, ImportFormat, ImportSummary, ImportWarningCode};
use crate::app::reader::read_within;
use crate::error::ErrorKind;

mod bounds;

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("fvoci-confluence-{}", new_id()));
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

async fn convert(entries: &[(&str, &[u8])]) -> Result<StagedArchive, crate::error::AppError> {
    let dir = TempDir::new();
    let zip_path = dir.path().join("space.zip");
    write_zip(&zip_path, entries);
    let limits = BundleLimits::default();
    let bundle = SafeBundle::open(&zip_path, dir.path(), limits).await?;
    convert_confluence_bundle(&bundle, &limits, PageLimits::default()).await
}

/// Targets of a page with one other page ("Other") and one attachment ("a.png").
struct FakeTargets;

impl Targets for FakeTargets {
    fn page_by_title(&self, title: &str) -> Option<String> {
        (title == "Other").then(|| "PAGE-ID".to_owned())
    }

    fn page_by_href(&self, href: &str) -> Option<String> {
        (href == "Other_2.html").then(|| "PAGE-ID".to_owned())
    }

    fn attachment_by_name(&mut self, name: &str) -> Option<String> {
        (name == "a.png").then(|| "asset00001.png".to_owned())
    }

    fn attachment_by_href(&mut self, href: &str) -> Option<String> {
        (href == "attachments/1/9.png").then(|| "asset00002.png".to_owned())
    }
}

fn storage_markdown(storage: &str) -> String {
    let page = read_within(&prepare_storage(storage), Duration::from_secs(2)).page;
    page_markdown(&page, 0, &mut FakeTargets).0
}

#[test]
fn storage_macros_become_callouts_code_toggles_and_links() {
    let storage = r#"<h2>Plan</h2>
<ac:structured-macro ac:name="info" ac:schema-version="1"><ac:parameter ac:name="title">Heads up</ac:parameter><ac:rich-text-body><p>Read <strong>this</strong>.</p></ac:rich-text-body></ac:structured-macro>
<ac:structured-macro ac:name="warning"><ac:rich-text-body><p>Danger</p></ac:rich-text-body></ac:structured-macro>
<ac:structured-macro ac:name="code"><ac:parameter ac:name="language">rust</ac:parameter><ac:plain-text-body><![CDATA[fn main() { let x = a < b && c > d; } // ```]]></ac:plain-text-body></ac:structured-macro>
<ac:structured-macro ac:name="expand"><ac:parameter ac:name="title">More</ac:parameter><ac:rich-text-body><p>Hidden</p></ac:rich-text-body></ac:structured-macro>
<p>See <ac:link><ri:page ri:content-title="Other" /><ac:plain-text-link-body><![CDATA[the other page]]></ac:plain-text-link-body></ac:link> and <ac:link><ri:page ri:content-title="Gone" /></ac:link> on <time datetime="2024-05-01" /> today.</p>
<p><ac:image ac:alt="chart"><ri:attachment ri:filename="a.png" /></ac:image><ac:image><ri:url ri:value="https://example.com/x.png" /></ac:image></p>
<ac:task-list><ac:task><ac:task-status>complete</ac:task-status><ac:task-body>Done it</ac:task-body></ac:task><ac:task><ac:task-status>incomplete</ac:task-status><ac:task-body>To do</ac:task-body></ac:task></ac:task-list>
<table><tbody><tr><th>Key</th><th>Value</th></tr><tr><td>a|b</td><td><ac:structured-macro ac:name="status"><ac:parameter ac:name="title">DONE</ac:parameter></ac:structured-macro></td></tr></tbody></table>"#;
    let markdown = storage_markdown(storage);
    assert!(markdown.contains("## Plan"), "{markdown}");
    assert!(
        markdown.contains("> [!NOTE]\n> **Heads up**\n>\n> Read **this**\\."),
        "{markdown}"
    );
    assert!(markdown.contains("> [!CAUTION]\n> Danger"), "{markdown}");
    assert!(
        markdown.contains("````rust\nfn main() { let x = a < b && c > d; } // ```\n````"),
        "{markdown}"
    );
    assert!(
        markdown.contains("<details>\n<summary>More</summary>\n\nHidden\n\n</details>"),
        "{markdown}"
    );
    assert!(
        markdown.contains("See [[PAGE-ID]] and Gone on 2024\\-05\\-01 today\\."),
        "{markdown}"
    );
    assert!(
        markdown.contains("![chart](asset00001.png)![](<https://example.com/x.png>)"),
        "{markdown}"
    );
    assert!(
        markdown.contains("- [x] Done it\n- [ ] To do"),
        "{markdown}"
    );
    assert!(
        markdown.contains("| Key | Value |\n| --- | --- |\n| a\\|b | DONE |"),
        "{markdown}"
    );
}

#[test]
fn what_a_page_says_is_text_never_markup() {
    let storage = r#"<p>[[not a link]] <script>alert(1)</script> <a href="javascript:alert(1)">bad</a> <a href="https://example.com/a b">space</a> &lt;img src=x&gt; `tick`</p>"#;
    let markdown = storage_markdown(storage);
    assert_eq!(
        markdown, "\\[\\[not a link\\]\\] bad space \\<img src\\=x\\> \\`tick\\`",
        "{markdown}"
    );
}

#[test]
fn html_export_macros_become_callouts_code_and_toggles() {
    let html = r#"<!DOCTYPE html><html><head><title>S : P</title></head><body><div id="main-content">
<div class="confluence-information-macro confluence-information-macro-note"><span class="aui-icon confluence-information-macro-icon"></span><div class="confluence-information-macro-body"><p>Careful</p></div></div>
<div class="code panel pdl"><div class="codeContent panelContent pdl"><pre class="syntaxhighlighter-pre" data-syntaxhighlighter-params="brush: java; gutter: false">int x = 1;</pre></div></div>
<div class="expand-container"><div class="expand-control"><span class="expand-control-text">Open me</span></div><div class="expand-content"><p>Inside</p></div></div>
<ul class="inline-task-list"><li class="checked">Shipped</li><li>Next</li></ul>
<p><a href="Other_2.html">other</a> <img class="confluence-embedded-image" src="attachments/1/9.png" alt=""></p>
</div></body></html>"#;
    let page = read_within(html, Duration::from_secs(2)).page;
    let root = (0..page.len())
        .find(|&at| page.attr(at, "id") == Some("main-content"))
        .expect("main content");
    let markdown = page_markdown(&page, root, &mut FakeTargets).0;
    assert!(markdown.contains("> [!WARNING]\n> Careful"), "{markdown}");
    assert!(markdown.contains("```java\nint x = 1;\n```"), "{markdown}");
    assert!(
        markdown.contains("<summary>Open me</summary>"),
        "{markdown}"
    );
    assert!(markdown.contains("- [x] Shipped\n- [ ] Next"), "{markdown}");
    assert!(
        markdown.contains("[[PAGE-ID]] ![](asset00002.png)"),
        "{markdown}"
    );
}

#[test]
fn entities_xml_refuses_a_document_type_and_undeclared_entities() {
    let xxe = r#"<?xml version="1.0"?><!DOCTYPE hibernate-generic [<!ENTITY xxe SYSTEM "file:///etc/passwd">]><hibernate-generic><object class="Page"><id name="id">1</id><property name="title">&xxe;</property></object></hibernate-generic>"#;
    let error = read_entities(xxe).expect_err("a document type is refused");
    assert_eq!(error.kind(), ErrorKind::BadRequest, "{error}");
    assert!(error.to_string().contains("DOCTYPE"), "{error}");
    let undeclared = r#"<hibernate-generic><object class="Page"><id name="id">1</id><property name="title">&xxe;</property></object></hibernate-generic>"#;
    let error = read_entities(undeclared).expect_err("an undeclared entity is refused");
    assert_eq!(error.kind(), ErrorKind::BadRequest, "{error}");
}

const ENTITIES: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<hibernate-generic datetime="2024-06-01 10:00:00">
<object class="Space" package="com.atlassian.confluence.spaces"><id name="id">7</id><property name="name"><![CDATA[Engineering]]></property></object>
<object class="ConfluenceUserImpl" package="com.atlassian.confluence.user"><id name="key">u1</id><property name="name"><![CDATA[alice]]></property></object>
<object class="Page" package="com.atlassian.confluence.pages"><id name="id">10</id><property name="title"><![CDATA[Home]]></property><property name="position">0</property><property name="contentStatus"><![CDATA[current]]></property><collection name="bodyContents" class="java.util.Collection"><element class="BodyContent"><id name="id">100</id></element></collection></object>
<object class="Page" package="com.atlassian.confluence.pages"><id name="id">11</id><property name="title"><![CDATA[Child & more]]></property><property name="parent" class="Page" package="com.atlassian.confluence.pages"><id name="id">10</id></property><property name="contentStatus"><![CDATA[current]]></property></object>
<object class="Page" package="com.atlassian.confluence.pages"><id name="id">12</id><property name="title"><![CDATA[Home]]></property><property name="originalVersion" class="Page" package="com.atlassian.confluence.pages"><id name="id">10</id></property></object>
<object class="Page" package="com.atlassian.confluence.pages"><id name="id">13</id><property name="title"><![CDATA[Draft]]></property><property name="contentStatus"><![CDATA[draft]]></property></object>
<object class="BodyContent" package="com.atlassian.confluence.core"><id name="id">100</id><property name="body"><![CDATA[<p>Welcome. See <ac:link><ri:page ri:content-title="Child &amp; more" /></ac:link>.</p><p><ac:image><ri:attachment ri:filename="diagram.png" /></ac:image></p>]]></property><property name="content" class="Page" package="com.atlassian.confluence.pages"><id name="id">10</id></property><property name="bodyType">2</property></object>
<object class="BodyContent" package="com.atlassian.confluence.core"><id name="id">101</id><property name="body"><![CDATA[<p>Child body</p>]]></property><property name="content" class="Page" package="com.atlassian.confluence.pages"><id name="id">11</id></property><property name="bodyType">2</property></object>
<object class="BodyContent" package="com.atlassian.confluence.core"><id name="id">102</id><property name="body"><![CDATA[<p>Nice page!</p>]]></property><property name="content" class="Comment" package="com.atlassian.confluence.pages"><id name="id">300</id></property><property name="bodyType">2</property></object>
<object class="Attachment" package="com.atlassian.confluence.pages"><id name="id">200</id><property name="title"><![CDATA[diagram.png]]></property><property name="containerContent" class="Page" package="com.atlassian.confluence.pages"><id name="id">10</id></property><property name="contentStatus"><![CDATA[current]]></property></object>
<object class="Attachment" package="com.atlassian.confluence.pages"><id name="id">201</id><property name="title"><![CDATA[spec.pdf]]></property><property name="containerContent" class="Page" package="com.atlassian.confluence.pages"><id name="id">11</id></property></object>
<object class="Comment" package="com.atlassian.confluence.pages"><id name="id">300</id><property name="containerContent" class="Page" package="com.atlassian.confluence.pages"><id name="id">10</id></property><property name="creator" class="ConfluenceUserImpl" package="com.atlassian.confluence.user"><id name="key">u1</id></property><property name="creationDate">2024-05-02 09:30:00.000</property></object>
</hibernate-generic>"#;

fn body_json(archive: &StagedArchive, title: &str) -> String {
    let block = archive.containers[0]
        .blocks
        .iter()
        .find(|block| block.title == title)
        .expect("page");
    serde_json::to_string(&block.body).expect("body")
}

#[tokio::test]
async fn an_xml_export_is_a_wiki_with_its_tree_files_and_comments() {
    let archive = convert(&[
        ("entities.xml", ENTITIES.as_bytes()),
        ("exportDescriptor.properties", b"spaceKey=ENG\n"),
        ("attachments/10/200/1", b"old"),
        ("attachments/10/200/2", b"\x89PNG new"),
        ("attachments/11/201", b"%PDF"),
    ])
    .await
    .expect("converted");
    let wiki = &archive.containers[0];
    assert_eq!(wiki.container.title, "Engineering");
    let pages: Vec<_> = wiki
        .blocks
        .iter()
        .filter(|block| block.block_type == BlockType::Page)
        .collect();
    assert_eq!(pages.len(), 2, "former versions and drafts are left out");
    let home = pages
        .iter()
        .find(|page| page.title == "Home")
        .expect("home");
    let child = pages
        .iter()
        .find(|page| page.title == "Child & more")
        .expect("child");
    assert_eq!(child.parent_id, home.id);
    assert_eq!(home.parent_id, "", "the home page is at the top");
    let home_body = body_json(&archive, "Home");
    assert!(
        home_body.contains(&format!("\"id\":\"{}\"", child.id)),
        "{home_body}"
    );
    let files: Vec<(&str, &str)> = wiki
        .files
        .iter()
        .map(|file| {
            let FileSource::Entry(entry) = &file.source else {
                panic!("a file of a space export is an entry of its bundle: {file:?}");
            };
            (file.original_name.as_str(), entry.path.as_str())
        })
        .collect();
    assert!(
        files.contains(&("diagram.png", "attachments/10/200/2")),
        "{files:?}"
    );
    assert!(
        files.contains(&("spec.pdf", "attachments/11/201")),
        "unlinked attachments are listed: {files:?}"
    );
    let comment = wiki
        .blocks
        .iter()
        .find(|block| block.block_type == BlockType::Comment)
        .expect("comment");
    assert_eq!(comment.parent_id, home.id);
    let comment_body = serde_json::to_string(&comment.body).expect("body");
    assert!(
        comment_body.contains("가져옴: alice · 2024-05-02 09:30 UTC")
            && comment_body.contains("Nice page!"),
        "{comment_body}"
    );
    assert_eq!(archive.summary.format, ImportFormat::Confluence);
}

#[tokio::test]
async fn an_html_export_nests_as_its_index_lists_the_pages() {
    let index = r#"<html><head><title>Engineering</title></head><body><div id="main-content"><h2>Available Pages:</h2>
<ul><li><a href="Home_10.html">Home</a><ul><li><a href="Child_11.html">Child</a></li></ul></li></ul></div></body></html>"#;
    let home = r#"<html><head><title>Engineering : Home</title></head><body>
<ol id="breadcrumbs"><li><a href="index.html">Engineering</a></li></ol>
<h1 id="title-heading"><span id="title-text">Engineering : Home</span></h1>
<div id="main-content"><p>Go to <a href="Child_11.html">the child</a>.</p>
<p><img class="confluence-embedded-image" src="attachments/10/200.png" data-linked-resource-default-alias="diagram.png"></p></div>
<div class="pageSection"><h2 id="attachments">Attachments:</h2><a href="attachments/10/200.png">diagram.png</a><a href="attachments/10/201.pdf">spec.pdf</a></div>
</body></html>"#;
    let child = r#"<html><head><title>Engineering : Child</title></head><body><span id="title-text">Engineering : Child</span><div id="main-content"><p>Hi</p></div></body></html>"#;
    let archive = convert(&[
        ("ENG/index.html", index.as_bytes()),
        ("ENG/Home_10.html", home.as_bytes()),
        ("ENG/Child_11.html", child.as_bytes()),
        ("ENG/attachments/10/200.png", b"\x89PNG"),
        ("ENG/attachments/10/201.pdf", b"%PDF"),
        (
            "ENG/attachments/10/202.html",
            b"<p>an attachment, not a page</p>",
        ),
        ("ENG/styles/site.css", b"body{}"),
    ])
    .await
    .expect("converted");
    let wiki = &archive.containers[0];
    assert_eq!(wiki.container.title, "Engineering");
    let pages: Vec<_> = wiki
        .blocks
        .iter()
        .filter(|block| block.block_type == BlockType::Page)
        .collect();
    assert_eq!(pages.len(), 2, "{pages:?}");
    let home = pages
        .iter()
        .find(|page| page.title == "Home")
        .expect("home");
    let child = pages
        .iter()
        .find(|page| page.title == "Child")
        .expect("child");
    assert_eq!(child.parent_id, home.id);
    let names: Vec<&str> = wiki
        .files
        .iter()
        .map(|file| file.original_name.as_str())
        .collect();
    assert_eq!(names, ["diagram.png", "spec.pdf"]);
    let home_body = body_json(&archive, "Home");
    assert!(
        home_body.contains(&format!("\"id\":\"{}\"", child.id)),
        "{home_body}"
    );
}

#[tokio::test]
async fn a_zip_of_no_space_is_refused() {
    let error = convert(&[("notes.txt", b"hello")])
        .await
        .expect_err("refused");
    assert_eq!(error.kind(), ErrorKind::BadRequest, "{error}");
    let error = convert(&[("../escape.html", b"<p>x</p>")])
        .await
        .expect_err("refused");
    assert_eq!(error.kind(), ErrorKind::BadRequest, "{error}");
}

#[test]
fn pages_deeper_than_a_wiki_takes_are_put_higher_and_loops_are_broken() {
    let keys: Vec<String> = (0..6).map(|at| at.to_string()).collect();
    let mut nodes: Vec<Node<'_>> = keys
        .iter()
        .enumerate()
        .map(|(at, key)| Node {
            key,
            title: key,
            parent: at.checked_sub(1).map(|above| keys[above].as_str()),
            position: None,
        })
        .collect();
    let mut summary = ImportSummary::new(ImportFormat::Confluence);
    let limits = PageLimits {
        depth: 3,
        pages: 100,
    };
    let placed = place_pages(&nodes, limits, &mut summary);
    let parent_of = |index: usize| {
        placed
            .iter()
            .find(|place| place.index == index)
            .expect("placed")
            .parent
    };
    assert_eq!(parent_of(0), None);
    assert_eq!(parent_of(2), Some(1));
    assert_eq!(
        parent_of(3),
        Some(1),
        "depth 4 goes below the page at depth 2"
    );
    assert_eq!(parent_of(5), Some(1));
    assert!(
        summary
            .warnings
            .iter()
            .any(|warning| warning.code == ImportWarningCode::ContentTruncated),
        "{:?}",
        summary.warnings
    );

    nodes[0].parent = Some("2");
    let mut summary = ImportSummary::new(ImportFormat::Confluence);
    let placed = place_pages(&nodes, limits, &mut summary);
    assert_eq!(placed.len(), 6, "every page is placed");
    assert_eq!(
        placed.iter().filter(|place| place.parent.is_none()).count(),
        1
    );
}

#[test]
fn a_cdata_section_ends_where_confluence_ends_it() {
    let storage =
        "<ac:plain-text-body><![CDATA[if m[i[0]] > 1 { x }]] ></ac:plain-text-body><p>after</p>";
    assert_eq!(
        prepare_storage(storage),
        "<ac:plain-text-body>if m[i[0]] &gt; 1 { x }</ac:plain-text-body><p>after</p>"
    );
    assert_eq!(
        prepare_storage("<b><![CDATA[a]]> b]] ></b>"),
        "<b>a b]] ></b>"
    );
}

#[tokio::test]
async fn a_markdown_page_nested_too_deep_is_kept_as_plain_text() {
    let deep = format!("{}deep words", "> ".repeat(80));
    let archive = convert(&[("ENG/Deep.md", deep.as_bytes())])
        .await
        .expect("converted");
    assert!(body_json(&archive, "Deep").contains("deep words"));
    assert!(
        archive
            .summary
            .warnings
            .iter()
            .any(|warning| warning.code == ImportWarningCode::MarkdownDegraded),
        "{:?}",
        archive.summary.warnings
    );
}
