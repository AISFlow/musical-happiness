//! One page of a space as a body: its storage format, HTML or Markdown read, written
//! as Markdown ([`super::emit`]) and read back into a body with its links resolved
//! ([`PageLinks`]), its attachments no link names listed at its end so none is lost;
//! and its comments, each named after the one who wrote it.

use std::time::Duration;

use fvoci_model::Body;
use serde_json::Value;

use super::assets::PageLinks;
use super::emit::{Note, page_markdown};
use super::sources::{is_attachment_path, page_path, title_text};
use super::storage::prepare_storage;
use crate::app::import::markdown::{
    BodyContext, blocks_to_body, markdown_to_blocks_with_wikilinks, text_paragraph,
};
use crate::app::import::summary::{ImportWarningCode, truncate_chars};
use crate::app::import::trackers::text::{escape_markdown, plain_markdown};
use crate::app::reader::{Page, parse_within};
use crate::error::{AppError, ErrorKind};

/// How a page's text is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Written {
    Storage,
    Html,
    Markdown,
}

/// A page read.
#[derive(Debug, Default)]
pub(crate) struct ReadPage {
    /// The title the page shows (HTML export).
    pub(crate) title: Option<String>,
    /// The key of the page its breadcrumbs put it under (HTML export).
    pub(crate) parent: Option<String>,
    pub(crate) body: Option<Body>,
    pub(crate) notes: Vec<Note>,
}

/// Reads the page `text`, written as `written`, within `time`.
///
/// # Errors
///
/// Returns 400 or 413 where its Markdown is past the limits of a body.
pub(crate) fn read_page(
    text: &str,
    written: Written,
    key: &str,
    space_title: Option<&str>,
    links: &mut PageLinks<'_>,
    max_depth: usize,
    time: Duration,
) -> Result<ReadPage, AppError> {
    let mut read = ReadPage::default();
    let markdown = match written {
        Written::Markdown => text.to_owned(),
        Written::Storage => {
            let page = parse_within(&prepare_storage(text), time);
            let (markdown, notes) = page_markdown(&page, 0, links);
            read.notes = notes;
            markdown
        }
        Written::Html => {
            let page = parse_within(text, time);
            links.names = attachment_names(&page, links.base_dir);
            read.title = title_text(&page).map(|title| without_space(&title, space_title));
            read.parent = breadcrumb_parent(&page, links, key);
            let root = (0..page.len())
                .find(|&at| page.attr(at, "id") == Some("main-content"))
                .unwrap_or(0);
            let (markdown, notes) = page_markdown(&page, root, links);
            read.notes = notes;
            list_other_attachments(&page, links, markdown)
        }
    };
    let markdown = if written == Written::Storage {
        list_unlinked(links, markdown)
    } else {
        markdown
    };
    let converted =
        match markdown_to_blocks_with_wikilinks(&markdown, BodyContext::Document, max_depth, links)
        {
            Ok(converted) => converted,
            // A Markdown page nested deeper than a body takes is kept, as plain text; the
            // Markdown written of storage and HTML is held to `MAX_NESTING` already.
            Err(error) if written == Written::Markdown && error.kind() == ErrorKind::BadRequest => {
                read.notes.push(Note {
                    code: ImportWarningCode::MarkdownDegraded,
                    reason: "its text nests deeper than a body takes; it is kept as plain text"
                        .to_owned(),
                });
                markdown_to_blocks_with_wikilinks(
                    &plain_markdown(&markdown),
                    BodyContext::Document,
                    max_depth,
                    links,
                )?
            }
            Err(error) => return Err(error),
        };
    read.notes
        .extend(converted.notices.into_iter().map(|notice| Note {
            code: notice.code,
            reason: notice.reason,
        }));
    read.body = blocks_to_body(converted.nodes)?;
    Ok(read)
}

/// The body of a comment (storage format) by `author`: their name first, as text.
///
/// # Errors
///
/// Returns 400 or 413 where its Markdown is past the limits of a body.
pub(crate) fn read_comment(
    storage: &str,
    author: &str,
    links: &mut PageLinks<'_>,
    max_depth: usize,
    time: Duration,
) -> Result<(Option<Body>, Vec<Note>), AppError> {
    let page = parse_within(&prepare_storage(storage), time);
    let (markdown, mut notices) = page_markdown(&page, 0, links);
    let named = author.trim();
    let named = if named.is_empty() {
        "알 수 없음"
    } else {
        named
    };
    // The author is named as text only: no account of the workspace is linked.
    let attribution = format!("가져옴: {}", truncate_chars(named, 100));
    let mut nodes: Vec<Value> = vec![text_paragraph(&attribution)];
    let converted =
        markdown_to_blocks_with_wikilinks(&markdown, BodyContext::Comment, max_depth, links)?;
    notices.extend(converted.notices.into_iter().map(|notice| Note {
        code: notice.code,
        reason: notice.reason,
    }));
    nodes.extend(converted.nodes);
    Ok((blocks_to_body(nodes)?, notices))
}

/// `title` without the name of the space an HTML export writes before it.
fn without_space(title: &str, space: Option<&str>) -> String {
    space
        .and_then(|space| title.strip_prefix(space))
        .and_then(|rest| rest.strip_prefix(" : "))
        .unwrap_or(title)
        .trim()
        .to_owned()
}

/// The names of the attachments a page links to, by their paths: the text of each link
/// to one, and the name an image of one gives.
fn attachment_names(page: &Page, base_dir: &str) -> std::collections::HashMap<String, String> {
    let mut names = std::collections::HashMap::new();
    for index in 0..page.len() {
        let (href, name) = match page.tag(index) {
            "a" => (page.attr(index, "href"), page.text(index)),
            "img" => (
                page.attr(index, "data-image-src")
                    .or_else(|| page.attr(index, "src")),
                page.attr(index, "data-linked-resource-default-alias")
                    .unwrap_or("")
                    .to_owned(),
            ),
            _ => continue,
        };
        let name = name.trim();
        let Some(href) = href else { continue };
        let Some(path) = attachment_path(base_dir, href) else {
            continue;
        };
        if !name.is_empty() && name.contains('.') && !name.contains('/') {
            names.entry(path).or_insert_with(|| name.to_owned());
        }
    }
    names
}

fn attachment_path(base_dir: &str, href: &str) -> Option<String> {
    let href = href.split(['#', '?']).next()?.trim();
    let path = crate::app::import::bundle::resolve_relative_bundle_path(base_dir, href)?;
    is_attachment_path(&path).then_some(path)
}

/// The page the breadcrumbs of an HTML export's page put it under: their last link to
/// another page of the export.
fn breadcrumb_parent(page: &Page, links: &PageLinks<'_>, key: &str) -> Option<String> {
    let trail = (0..page.len()).find(|&at| page.attr(at, "id") == Some("breadcrumbs"))?;
    page.descendants(trail)
        .into_iter()
        .filter(|&at| page.tag(at) == "a")
        .filter_map(|at| page.attr(at, "href"))
        .filter_map(|href| page_path(links.base_dir, href))
        .rfind(|path| path != key && links.pages.by_key.contains_key(path))
}

/// `markdown` with a list of the attachments of an XML export's page it does not link.
fn list_unlinked(links: &mut PageLinks<'_>, markdown: String) -> String {
    let unlinked: Vec<(String, String)> = links
        .attachments
        .iter()
        .filter(|attachment| !links.staged.has(&attachment.entry))
        .map(|attachment| (attachment.name.clone(), attachment.entry.path.clone()))
        .collect();
    let mut items = Vec::new();
    for (name, path) in unlinked {
        if let Some(entry) = links.entries.get(&path).cloned() {
            let placeholder = links.staged.stage(&entry, &name);
            items.push(format!("- [{}]({placeholder})", escape_markdown(&name)));
        }
    }
    with_list(markdown, &items)
}

/// `markdown` with a list of the attachments an HTML export's page lists (outside its
/// content) and its content does not link.
fn list_other_attachments(page: &Page, links: &mut PageLinks<'_>, markdown: String) -> String {
    let mut paths: Vec<String> = Vec::new();
    for anchor in page.elements("a") {
        if let Some(path) = page
            .attr(anchor, "href")
            .and_then(|href| attachment_path(links.base_dir, href))
            && !paths.contains(&path)
        {
            paths.push(path);
        }
    }
    let mut items = Vec::new();
    for path in paths {
        let Some(entry) = links.entries.get(&path).cloned() else {
            continue;
        };
        if links.staged.has(&entry) {
            continue;
        }
        let name = links
            .names
            .get(&path)
            .cloned()
            .unwrap_or_else(|| path.rsplit('/').next().unwrap_or(&path).to_owned());
        let placeholder = links.staged.stage(&entry, &name);
        items.push(format!("- [{}]({placeholder})", escape_markdown(&name)));
    }
    with_list(markdown, &items)
}

fn with_list(markdown: String, items: &[String]) -> String {
    if items.is_empty() {
        return markdown;
    }
    let list = items.join("\n");
    if markdown.trim().is_empty() {
        list
    } else {
        format!("{markdown}\n\n---\n\n{list}")
    }
}
