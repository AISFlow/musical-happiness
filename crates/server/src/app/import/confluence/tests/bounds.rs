//! What a space costs is held to its size, and what a page names is what the export
//! has: wide tables written without filling out their rows, CDATA sections looked
//! through once, a page past the bound of its tree or unreadable left out and told (not
//! the space), the links of a page told apart once each, an attachment named
//! `entities.xml` no XML export, and a Markdown page's link to a file named as a
//! placeholder that file.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::time::{Duration, Instant};

use fvoci_model::BlockType;

use super::super::assets::{PageIndex, PageLinks, Staged};
use super::super::emit::page_markdown;
use super::super::pages::list_other_attachments;
use super::super::storage::prepare_storage;
use super::{FakeTargets, convert};
use crate::app::reader::read_within;

/// How long these inputs may take, debug build and busy runner alike: each is many
/// times longer where its cost is the square of its size.
const LINEAR_TIME: Duration = Duration::from_secs(5);

#[test]
fn a_wide_table_is_written_without_filling_out_its_rows() {
    let mut html = String::from("<table><tr>");
    for at in 0..2_500 {
        write!(html, "<td>c{at}</td>").expect("a String takes any text");
    }
    html.push_str("</tr>");
    for at in 0..2_500 {
        write!(html, "<tr><td>r{at}</td></tr>").expect("a String takes any text");
    }
    html.push_str("</table>");
    let page = read_within(&html, Duration::from_secs(10)).page;
    let (markdown, _) = page_markdown(&page, 0, &mut FakeTargets);
    assert!(
        markdown.len() <= html.len(),
        "{} bytes of Markdown of {} of HTML",
        markdown.len(),
        html.len()
    );
    assert!(markdown.starts_with("c0 \\| c1"), "{}", &markdown[..40]);
    assert!(markdown.ends_with("r2499"), "the rows of one cell are kept");
}

#[test]
fn cdata_sections_are_looked_through_once() {
    let storage = "<ac:plain-text-body><![CDATA[x]] ></ac:plain-text-body>".repeat(60_000);
    let started = Instant::now();
    let prepared = prepare_storage(&storage);
    assert!(started.elapsed() < LINEAR_TIME, "{:?}", started.elapsed());
    assert!(
        prepared.starts_with("<ac:plain-text-body>x</ac:plain-text-body><ac:plain"),
        "{}",
        &prepared[..80]
    );
}

#[tokio::test]
async fn a_page_past_its_bounds_or_unreadable_is_left_out_and_told() {
    let index = r#"<html><head><title>Engineering</title></head><body><div id="main-content"><ul><li><a href="Home_10.html">Home</a><ul><li><a href="Child_11.html">Child</a></li></ul></li><li><a href="Broken_12.html">Broken</a></li></ul></div></body></html>"#;
    // Past the bound of its tree before its content: read in part, it would be stored
    // as if it said nothing.
    let home = format!(
        "<html><body>{}<div id=\"main-content\"><p>the content</p></div></body></html>",
        "<i></i>".repeat(200_001)
    );
    let child = r#"<html><body><div id="main-content"><p>Hi</p></div></body></html>"#;
    let broken: &[u8] = b"<html><body><p>\xff\xfe</p></body></html>";
    let archive = convert(&[
        ("ENG/index.html", index.as_bytes()),
        ("ENG/Home_10.html", home.as_bytes()),
        ("ENG/Child_11.html", child.as_bytes()),
        ("ENG/Broken_12.html", broken),
    ])
    .await
    .expect("the rest of the space is imported");
    let page = |title: &str| {
        archive.containers[0]
            .blocks
            .iter()
            .find(|block| block.block_type == BlockType::Page && block.title == title)
            .unwrap_or_else(|| panic!("no page {title}"))
    };
    let (home, child) = (page("Home"), page("Child"));
    assert!(home.body.is_none() && page("Broken").body.is_none());
    assert!(child.body.is_some());
    assert_eq!(
        child.parent_id, home.id,
        "the page under one left out stays"
    );
    let mut skipped: Vec<(&str, bool)> = archive
        .summary
        .skipped
        .iter()
        .map(|entry| {
            let told = entry.reason.starts_with("its content is left out");
            (entry.item.as_str(), told)
        })
        .collect();
    skipped.sort_unstable();
    assert_eq!(skipped, [("Broken", true), ("Home", true)]);
}

#[test]
fn the_attachments_a_page_lists_are_told_apart_in_linear_time() {
    let mut links = String::new();
    for at in 0..80_000 {
        write!(links, "<a href=\"attachments/10/{at}.png\"></a>").expect("a String takes any text");
    }
    let html = format!(
        r#"<html><body><div id="main-content"><p>Hello</p></div><div class="pageSection">{links}</div></body></html>"#
    );
    let page = read_within(&html, Duration::from_secs(60)).page;
    let (index, entries, mut staged) = (PageIndex::default(), HashMap::new(), Staged::default());
    let mut links = PageLinks {
        pages: &index,
        entries: &entries,
        attachments: &[],
        names: HashMap::new(),
        base_dir: "",
        staged: &mut staged,
        markdown: false,
    };
    let started = Instant::now();
    let listed = list_other_attachments(&page, &mut links, "Hello".to_owned());
    assert!(started.elapsed() < LINEAR_TIME, "{:?}", started.elapsed());
    assert_eq!(listed, "Hello", "no link names a file of the export");
}

#[tokio::test]
async fn an_attachment_named_entities_xml_is_no_xml_export() {
    let page = r#"<html><body><span id="title-text">Engineering : Home</span><div id="main-content"><p>Hello</p></div></body></html>"#;
    let archive = convert(&[
        ("ENG/Home_10.html", page.as_bytes()),
        ("ENG/attachments/10/entities.xml", b"<hibernate-generic/>"),
    ])
    .await
    .expect("an HTML export");
    let pages = archive.containers[0]
        .blocks
        .iter()
        .filter(|block| block.block_type == BlockType::Page)
        .count();
    assert_eq!(pages, 1);
}

#[tokio::test]
async fn a_markdown_page_links_the_file_it_names_not_a_placeholder() {
    let html = r#"<html><body><span id="title-text">Engineering : Guide</span><div id="main-content"><p><a href="attachments/10/300.pdf">manual.pdf</a></p></div></body></html>"#;
    let archive = convert(&[
        ("ENG/Guide_10.html", html.as_bytes()),
        ("ENG/attachments/10/300.pdf", b"%PDF manual"),
        ("ENG/Notes.md", b"See [the file](asset00001.pdf)."),
        ("ENG/asset00001.pdf", b"%PDF other"),
    ])
    .await
    .expect("converted");
    let names: Vec<&str> = archive.containers[0]
        .files
        .iter()
        .map(|file| file.original_name.as_str())
        .collect();
    assert_eq!(names, ["manual.pdf", "asset00001.pdf"]);
}
