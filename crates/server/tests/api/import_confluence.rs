//! Confluence space exports (`.zip`) imported as wikis: an XML export's pages in their
//! tree with links between them renewed, its attachments stored as the wiki's files and
//! its comments named after their authors; an HTML export's panels, code and expands as
//! callouts, code blocks and toggles; and a ZIP that leaves the folder, declares a
//! document type or holds no space refused with nothing stored.

use std::io::{Cursor, Write as _};
use std::path::{Path, PathBuf};

use fvoci_model::{BlockType, Container, PageNode, new_id};
use fvoci_server::app::{ImportFormat, ImportSummary};
use fvoci_server::error::{AppError, ErrorKind};
use serde_json::Value;
use zip::write::SimpleFileOptions;

use crate::common::{Setup, TEST_WORKSPACE_ID, TEST_WS, TestServer};

struct TestDir(PathBuf);

impl TestDir {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("fvoci-confluence-api-{}", new_id()));
        std::fs::create_dir_all(&path).expect("create temp dir");
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn zip_of(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, bytes) in entries {
        writer.start_file(*name, options).expect("start entry");
        writer.write_all(bytes).expect("write entry");
    }
    writer.finish().expect("finish zip").into_inner()
}

async fn import(ts: &TestServer, entries: &[(&str, &[u8])]) -> Result<ImportSummary, AppError> {
    let dir = TestDir::new();
    let path = dir.path().join("space.zip");
    std::fs::write(&path, zip_of(entries)).expect("write zip");
    let importer = ts.client.me().await.id;
    ts.app
        .import_external_archive(
            &path,
            ImportFormat::Confluence,
            TEST_WORKSPACE_ID,
            &importer,
        )
        .await
}

async fn the_wiki(ts: &TestServer) -> (Container, Vec<PageNode>) {
    let wikis: Vec<Container> = ts.client.get(&format!("{TEST_WS}/wikis")).await.ok_json();
    assert_eq!(wikis.len(), 1, "one wiki is stored");
    let wiki = wikis.into_iter().next().expect("wiki");
    let tree: Vec<PageNode> = ts
        .client
        .get(&format!("{TEST_WS}/wikis/{}/pages", wiki.id))
        .await
        .ok_json();
    (wiki, tree)
}

async fn page_body(ts: &TestServer, wiki: &Container, page: &PageNode) -> Value {
    let res = ts
        .client
        .get(&format!("{TEST_WS}/wikis/{}/pages/{}", wiki.id, page.id))
        .await;
    res.check_ok();
    res.value()["body"].clone()
}

fn page<'a>(tree: &'a [PageNode], title: &str) -> &'a PageNode {
    tree.iter()
        .find(|page| page.title == title)
        .unwrap_or_else(|| panic!("no page {title}"))
}

fn nodes_of<'a>(value: &'a Value, kind: &str, out: &mut Vec<&'a Value>) {
    if value["type"] == kind {
        out.push(value);
    }
    if let Some(children) = value["content"].as_array() {
        for child in children {
            nodes_of(child, kind, out);
        }
    }
}

fn count(value: &Value, kind: &str) -> usize {
    let mut found = Vec::new();
    nodes_of(value, kind, &mut found);
    found.len()
}

const ENTITIES: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<hibernate-generic datetime="2024-06-01 10:00:00">
<object class="Space" package="com.atlassian.confluence.spaces"><id name="id">7</id><property name="name"><![CDATA[Engineering]]></property></object>
<object class="ConfluenceUserImpl" package="com.atlassian.confluence.user"><id name="key">u1</id><property name="name"><![CDATA[alice]]></property></object>
<object class="Page" package="com.atlassian.confluence.pages"><id name="id">10</id><property name="title"><![CDATA[Home]]></property><property name="position">0</property><property name="contentStatus"><![CDATA[current]]></property></object>
<object class="Page" package="com.atlassian.confluence.pages"><id name="id">11</id><property name="title"><![CDATA[Runbook]]></property><property name="parent" class="Page" package="com.atlassian.confluence.pages"><id name="id">10</id></property><property name="contentStatus"><![CDATA[current]]></property></object>
<object class="Page" package="com.atlassian.confluence.pages"><id name="id">12</id><property name="title"><![CDATA[Home]]></property><property name="originalVersion" class="Page" package="com.atlassian.confluence.pages"><id name="id">10</id></property></object>
<object class="BodyContent" package="com.atlassian.confluence.core"><id name="id">100</id><property name="body"><![CDATA[<p>Start at <ac:link><ri:page ri:content-title="Runbook" /></ac:link>.</p><ac:structured-macro ac:name="info"><ac:rich-text-body><p>Read me</p></ac:rich-text-body></ac:structured-macro><p><ac:image><ri:attachment ri:filename="diagram.png" /></ac:image></p><p><a href="http://127.0.0.1:9/never-fetched">a link</a></p>]]></property><property name="content" class="Page" package="com.atlassian.confluence.pages"><id name="id">10</id></property><property name="bodyType">2</property></object>
<object class="BodyContent" package="com.atlassian.confluence.core"><id name="id">101</id><property name="body"><![CDATA[<ac:structured-macro ac:name="code"><ac:parameter ac:name="language">bash</ac:parameter><ac:plain-text-body><![CDATA[systemctl restart api]]]]><![CDATA[></ac:plain-text-body></ac:structured-macro>]]></property><property name="content" class="Page" package="com.atlassian.confluence.pages"><id name="id">11</id></property><property name="bodyType">2</property></object>
<object class="BodyContent" package="com.atlassian.confluence.core"><id name="id">102</id><property name="body"><![CDATA[<p>Nice page!</p>]]></property><property name="content" class="Comment" package="com.atlassian.confluence.pages"><id name="id">300</id></property><property name="bodyType">2</property></object>
<object class="Attachment" package="com.atlassian.confluence.pages"><id name="id">200</id><property name="title"><![CDATA[diagram.png]]></property><property name="containerContent" class="Page" package="com.atlassian.confluence.pages"><id name="id">10</id></property></object>
<object class="Attachment" package="com.atlassian.confluence.pages"><id name="id">201</id><property name="title"><![CDATA[spec.pdf]]></property><property name="containerContent" class="Page" package="com.atlassian.confluence.pages"><id name="id">11</id></property></object>
<object class="Comment" package="com.atlassian.confluence.pages"><id name="id">300</id><property name="containerContent" class="Page" package="com.atlassian.confluence.pages"><id name="id">10</id></property><property name="creator" class="ConfluenceUserImpl" package="com.atlassian.confluence.user"><id name="key">u1</id></property><property name="creationDate">2024-05-02 09:30:00.000</property></object>
</hibernate-generic>"#;

const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x01\0\0\0\x01\x08\x06\0\0\0\x1f\x15\xc4\x89\0\0\0\nIDATx\x9cc\0\x01\0\0\x05\0\x01\r\n-\xb4\0\0\0\0IEND\xaeB`\x82";

#[tokio::test]
async fn an_xml_space_export_imports_its_tree_links_files_and_comments() {
    let ts = Setup::native().start().await.init_basic().await;
    let importer = ts.client.me().await.id;
    let summary = import(
        &ts,
        &[
            ("entities.xml", ENTITIES.as_bytes()),
            ("attachments/10/200/1", b"an older version"),
            ("attachments/10/200/2", PNG),
            ("attachments/11/201", b"%PDF-1.4 spec"),
        ],
    )
    .await
    .expect("the space is imported");
    assert_eq!(summary.format, ImportFormat::Confluence);
    let counts = &summary.imported;
    assert_eq!(
        (counts.wikis, counts.pages, counts.files, counts.comments),
        (1, 2, 2, 1)
    );

    let (wiki, tree) = the_wiki(&ts).await;
    assert_eq!(wiki.title, "Engineering");
    let home = page(&tree, "Home");
    let runbook = page(&tree, "Runbook");
    assert_eq!(runbook.parent_id, home.id, "the tree is kept");
    let body = page_body(&ts, &wiki, home).await;
    let mut references = Vec::new();
    nodes_of(&body, "reference", &mut references);
    assert_eq!(references.len(), 1, "{body}");
    assert_eq!(
        references[0]["attrs"]["id"], runbook.id,
        "the link names the stored page"
    );
    assert_eq!(count(&body, "callout"), 1, "{body}");
    assert_eq!(count(&body, "image"), 1, "{body}");
    let runbook_body = page_body(&ts, &wiki, runbook).await;
    let mut code = Vec::new();
    nodes_of(&runbook_body, "codeBlock", &mut code);
    assert_eq!(code[0]["attrs"]["language"], "bash", "{runbook_body}");
    assert_eq!(
        count(&runbook_body, "file"),
        1,
        "an attachment no link names is listed"
    );

    let blocks = ts
        .app
        .store()
        .get_blocks(&fvoci_store::BlockFilter::container(&wiki.id))
        .await
        .expect("read wiki blocks");
    let comment = blocks
        .iter()
        .find(|block| block.block_type == BlockType::Comment)
        .expect("a comment");
    assert_eq!(
        (comment.parent_id.as_str(), comment.created_by.as_str()),
        (home.id.as_str(), importer.as_str())
    );
    let text = serde_json::to_string(&comment.body).expect("body");
    assert!(
        text.contains("가져옴: alice") && text.contains("Nice page!"),
        "{text}"
    );
    ts.teardown().await;
}

#[tokio::test]
async fn an_html_space_export_keeps_its_panels_code_toggles_and_tree() {
    let ts = Setup::native().start().await.init_basic().await;
    let index = r#"<html><head><title>Engineering</title></head><body><span id="title-text">Engineering</span><div id="main-content">
<ul><li><a href="Home_10.html">Home</a><ul><li><a href="Child_11.html">Child</a></li></ul></li></ul></div></body></html>"#;
    let home = r#"<!DOCTYPE html><html><head><title>Engineering : Home</title></head><body>
<span id="title-text">Engineering : Home</span><div id="main-content">
<div class="confluence-information-macro confluence-information-macro-warning"><div class="confluence-information-macro-body"><p>Stop</p></div></div>
<div class="code panel pdl"><div class="codeContent panelContent pdl"><pre data-syntaxhighlighter-params="brush: sql; gutter: false">SELECT 1;</pre></div></div>
<div class="expand-container"><div class="expand-control"><span class="expand-control-text">Details</span></div><div class="expand-content"><p>Hidden</p></div></div>
<p><img class="confluence-embedded-image" src="attachments/10/200.png" data-linked-resource-default-alias="chart.png"> <a href="Child_11.html">child</a></p>
<script>alert(1)</script></div></body></html>"#;
    let child = r#"<html><body><span id="title-text">Engineering : Child</span><div id="main-content"><p>Hi</p></div></body></html>"#;
    let summary = import(
        &ts,
        &[
            ("ENG/index.html", index.as_bytes()),
            ("ENG/Home_10.html", home.as_bytes()),
            ("ENG/Child_11.html", child.as_bytes()),
            ("ENG/attachments/10/200.png", PNG),
        ],
    )
    .await
    .expect("the space is imported");
    assert_eq!((summary.imported.pages, summary.imported.files), (2, 1));
    let (wiki, tree) = the_wiki(&ts).await;
    let home = page(&tree, "Home");
    assert_eq!(page(&tree, "Child").parent_id, home.id);
    let body = page_body(&ts, &wiki, home).await;
    let mut callouts = Vec::new();
    nodes_of(&body, "callout", &mut callouts);
    assert_eq!(callouts.len(), 1, "{body}");
    assert_eq!(callouts[0]["attrs"]["tone"], "danger", "{body}");
    assert_eq!(count(&body, "codeBlock"), 1, "{body}");
    assert_eq!(count(&body, "details"), 1, "{body}");
    assert_eq!(count(&body, "image"), 1, "{body}");
    assert!(!body.to_string().contains("alert(1)"), "{body}");
    ts.teardown().await;
}

/// The entries of a ZIP: each name with its bytes.
type Entries<'a> = Vec<(&'a str, &'a [u8])>;

#[tokio::test]
async fn unsafe_or_foreign_zips_are_refused_with_nothing_stored() {
    let ts = Setup::native().start().await.init_basic().await;
    let xxe = r#"<?xml version="1.0"?><!DOCTYPE x [<!ENTITY xxe SYSTEM "file:///etc/passwd">]><hibernate-generic><object class="Space"><id name="id">1</id><property name="name">&xxe;</property></object></hibernate-generic>"#;
    let billion = r#"<?xml version="1.0"?><!DOCTYPE x [<!ENTITY a "aaaaaaaaaa"><!ENTITY b "&a;&a;&a;&a;&a;&a;&a;&a;&a;&a;">]><hibernate-generic><object class="Space"><id name="id">1</id><property name="name">&b;</property></object></hibernate-generic>"#;
    let cases: [(&str, Entries<'_>); 5] = [
        ("an external entity", vec![("entities.xml", xxe.as_bytes())]),
        (
            "an entity expansion",
            vec![("entities.xml", billion.as_bytes())],
        ),
        (
            "a path out of the folder",
            vec![("../escape/index.html", b"<p>x</p>".as_slice())],
        ),
        (
            "an absolute path",
            vec![("/etc/index.html", b"<p>x</p>".as_slice())],
        ),
        ("no space", vec![("notes.txt", b"hello".as_slice())]),
    ];
    for (case, entries) in cases {
        let error = import(&ts, &entries).await.expect_err(case);
        assert_eq!(error.kind(), ErrorKind::BadRequest, "{case}: {error}");
    }
    let dir = TestDir::new();
    let path = dir.path().join("not-a-zip.zip");
    std::fs::write(&path, b"plain text").expect("write");
    let importer = ts.client.me().await.id;
    let error = ts
        .app
        .import_external_archive(
            &path,
            ImportFormat::Confluence,
            TEST_WORKSPACE_ID,
            &importer,
        )
        .await
        .expect_err("not a ZIP");
    assert_eq!(error.kind(), ErrorKind::BadRequest, "{error}");
    let wikis: Vec<Container> = ts.client.get(&format!("{TEST_WS}/wikis")).await.ok_json();
    assert!(wikis.is_empty(), "nothing is stored: {wikis:?}");
    ts.teardown().await;
}
