//! What a Confluence space export holds, before any page's body is read: its pages,
//! each with the page above it where the export says, its attachments and comments.
//!
//! An XML export has `entities.xml` and the attachments under `attachments/<page>/
//! <attachment>` (Confluence 8.1 and later: a folder of versions, the highest the one
//! shown). An HTML export has a page (`.html`) of each page and `index.html`, whose list
//! of pages nests as the space does, with the attachments under `attachments/` again.
//! Pages written as Markdown (`.md`) are read as an HTML export's are, the page of a
//! folder's name above the pages in it.

use std::collections::{HashMap, HashSet};

use super::entities::{Entities, XmlComment};
use crate::app::import::bundle::{BundleEntry, SafeBundle, resolve_relative_bundle_path};
use crate::app::reader::Page;

/// How a page's body is written.
#[derive(Debug, Clone)]
pub(crate) enum Body {
    /// Storage format, read from `entities.xml`.
    Storage(String),
    /// A page of the HTML export.
    Html(BundleEntry),
    /// A page written as Markdown.
    Markdown(BundleEntry),
}

/// A page of the export.
#[derive(Debug, Clone)]
pub(crate) struct SourcePage {
    /// What the export knows it by: its identifier (XML), or its path (files).
    pub(crate) key: String,
    pub(crate) title: String,
    /// The key of the page above it, where the export says.
    pub(crate) parent: Option<String>,
    /// Where it stands among its siblings, where the export says.
    pub(crate) position: Option<i64>,
    pub(crate) body: Body,
}

impl SourcePage {
    /// The folder its links are relative to.
    pub(crate) fn base_dir(&self) -> &str {
        match &self.body {
            Body::Storage(_) => "",
            Body::Html(_) | Body::Markdown(_) => {
                self.key.rsplit_once('/').map_or("", |(dir, _)| dir)
            }
        }
    }
}

/// An attachment of a page: its name and where it is in the export.
#[derive(Debug, Clone)]
pub(crate) struct SourceAttachment {
    pub(crate) name: String,
    pub(crate) entry: BundleEntry,
}

/// A space as the export holds it.
#[derive(Debug, Default)]
pub(crate) struct Space {
    pub(crate) title: Option<String>,
    pub(crate) pages: Vec<SourcePage>,
    /// The attachments of each page (XML), by its key.
    pub(crate) attachments: HashMap<String, Vec<SourceAttachment>>,
    /// The comments on each page (XML), by its key.
    pub(crate) comments: HashMap<String, Vec<XmlComment>>,
    /// Every entry of the export by its path.
    pub(crate) entries: HashMap<String, BundleEntry>,
    /// Pages, attachments and comments left out, and why.
    pub(crate) left_out: Vec<(String, String)>,
}

/// Whether `path` is an attachment of the export: under a folder `attachments`.
pub(crate) fn is_attachment_path(path: &str) -> bool {
    path.split('/')
        .rev()
        .skip(1)
        .any(|segment| segment == "attachments")
}

fn extension_of(path: &str) -> String {
    path.rsplit('/')
        .next()
        .and_then(|name| name.rsplit_once('.'))
        .map_or_default(|(_, extension)| extension.to_ascii_lowercase())
}

/// The `entities.xml` of an XML export: the shortest path of that name that is no
/// attachment (a page of an HTML export may have a file of that name attached).
pub(crate) fn entities_entry(bundle: &SafeBundle) -> Option<&BundleEntry> {
    bundle
        .entries()
        .iter()
        .filter(|entry| {
            entry.path.rsplit('/').next() == Some("entities.xml")
                && !is_attachment_path(&entry.path)
        })
        .min_by_key(|entry| entry.path.len())
}

/// The space of an XML export, of what `entities.xml` says and the attachments under
/// `root` (the folder of `entities.xml`).
pub(crate) fn xml_space(bundle: &SafeBundle, root: &str, entities: Entities) -> Space {
    let mut space = Space {
        title: entities.space_name,
        entries: entries_of(bundle),
        ..Space::default()
    };
    if entities.left_out > 0 {
        space.left_out.push((
            "entities.xml".to_owned(),
            format!(
                "{} former versions, drafts or deleted pages, attachments and comments are not imported",
                entities.left_out
            ),
        ));
    }
    let files = attachment_files(bundle, root);
    for attachment in entities.attachments {
        let Some(entry) = files.get(&(attachment.page.clone(), attachment.id.clone())) else {
            space.left_out.push((
                attachment.name,
                "an attachment entities.xml names is not in the export".to_owned(),
            ));
            continue;
        };
        let name = if attachment.name.is_empty() {
            attachment.id
        } else {
            attachment.name
        };
        space
            .attachments
            .entry(attachment.page)
            .or_default()
            .push(SourceAttachment {
                name,
                entry: entry.clone(),
            });
    }
    for comment in entities.comments {
        space
            .comments
            .entry(comment.page.clone())
            .or_default()
            .push(comment);
    }
    let mut seen = HashSet::new();
    space.pages = entities
        .pages
        .into_iter()
        .filter(|page| {
            let first = seen.insert(page.id.clone());
            if !first {
                space.left_out.push((
                    page.title.clone(),
                    format!("a second page of the identifier {} is left out", page.id),
                ));
            }
            first
        })
        .map(|page| SourcePage {
            key: page.id,
            title: page.title,
            parent: page.parent,
            position: page.position,
            body: Body::Storage(page.body),
        })
        .collect();
    space
}

/// The file of each attachment under `root`'s `attachments/`, by its page and its
/// identifier: `<page>/<attachment>`, or the highest version in `<page>/<attachment>/`.
fn attachment_files(bundle: &SafeBundle, root: &str) -> HashMap<(String, String), BundleEntry> {
    let prefix = format!("{root}attachments/");
    let mut found: HashMap<(String, String), (u64, BundleEntry)> = HashMap::new();
    for entry in bundle.entries() {
        let Some(rest) = entry.path.strip_prefix(&prefix) else {
            continue;
        };
        let parts: Vec<&str> = rest.split('/').collect();
        let (page, attachment, version) = match parts.as_slice() {
            [page, attachment] => (*page, *attachment, 0),
            [page, attachment, version] => match version.parse::<u64>() {
                Ok(version) => (*page, *attachment, version),
                Err(_) => continue,
            },
            _ => continue,
        };
        let key = (page.to_owned(), attachment.to_owned());
        if found.get(&key).is_none_or(|(held, _)| *held < version) {
            found.insert(key, (version, entry.clone()));
        }
    }
    found
        .into_iter()
        .map(|(key, (_, entry))| (key, entry))
        .collect()
}

fn entries_of(bundle: &SafeBundle) -> HashMap<String, BundleEntry> {
    bundle
        .entries()
        .iter()
        .map(|entry| (entry.path.clone(), entry.clone()))
        .collect()
}

/// The `index.html` of an HTML export: the shortest path of that name.
pub(crate) fn index_entry(bundle: &SafeBundle) -> Option<&BundleEntry> {
    bundle
        .entries()
        .iter()
        .filter(|entry| {
            entry.path.rsplit('/').next() == Some("index.html") && !is_attachment_path(&entry.path)
        })
        .min_by_key(|entry| entry.path.len())
}

/// The space of an HTML or Markdown export: a page of each `.html`, `.htm` and `.md`
/// file but `index` and attachments, nested as `index` (the parsed `index.html`, if
/// any) lists them, or as their folders are.
pub(crate) fn file_space(bundle: &SafeBundle, index: Option<(&str, &Page)>) -> Space {
    let mut space = Space {
        entries: entries_of(bundle),
        ..Space::default()
    };
    let index_path = index.map(|(path, _)| path);
    for entry in bundle.entries() {
        if is_attachment_path(&entry.path) || Some(entry.path.as_str()) == index_path {
            continue;
        }
        let body = match extension_of(&entry.path).as_str() {
            "html" | "htm" => Body::Html(entry.clone()),
            "md" | "markdown" => Body::Markdown(entry.clone()),
            _ => continue,
        };
        space.pages.push(SourcePage {
            key: entry.path.clone(),
            title: title_of_name(&entry.path),
            parent: None,
            position: None,
            body,
        });
    }
    let listed = index.map_or_default(|(path, page)| index_tree(path, page));
    let keys: HashMap<String, usize> = space
        .pages
        .iter()
        .enumerate()
        .map(|(at, page)| (page.key.clone(), at))
        .collect();
    for (at, page) in space.pages.iter_mut().enumerate() {
        if let Some(listing) = listed.get(&page.key) {
            page.position = Some(listing.position);
            page.parent = listing
                .parent
                .clone()
                .filter(|parent| keys.contains_key(parent));
            if let Some(title) = listing.title.as_ref().filter(|title| !title.is_empty()) {
                title.clone_into(&mut page.title);
            }
        } else {
            page.position = i64::try_from(at).ok().map(|at| at + 1_000_000);
            page.parent = folder_parent(&page.key, &keys);
        }
    }
    if let Some((_, index)) = index {
        space.title =
            title_text(index).map(|title| title.rsplit(" : ").next().unwrap_or(&title).to_owned());
    }
    space
}

/// A page's title of its file name: its stem, without the `_<id>` an HTML export adds
/// and with its dashes as spaces.
fn title_of_name(path: &str) -> String {
    let name = path.rsplit('/').next().unwrap_or(path);
    let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
    let stem = match stem.rsplit_once('_') {
        Some((title, id)) if !title.is_empty() && id.bytes().all(|byte| byte.is_ascii_digit()) => {
            title
        }
        _ => stem,
    };
    stem.replace(['-', '+'], " ").trim().to_owned()
}

/// The page of the folder `key` is in: `<folder>.md` (or `.html`) beside the folder.
fn folder_parent(key: &str, keys: &HashMap<String, usize>) -> Option<String> {
    let (folder, _) = key.rsplit_once('/')?;
    ["md", "html", "htm", "markdown"]
        .iter()
        .map(|extension| format!("{folder}.{extension}"))
        .find(|candidate| keys.contains_key(candidate))
}

/// A page as `index.html` lists it.
#[derive(Debug, Default)]
struct Listing {
    parent: Option<String>,
    position: i64,
    title: Option<String>,
}

/// The pages `index.html` lists, by their paths: each link in an item of a list, the
/// page above it the first link of the item its list is in.
fn index_tree(index_path: &str, page: &Page) -> HashMap<String, Listing> {
    let base_dir = index_path.rsplit_once('/').map_or("", |(dir, _)| dir);
    let mut listed = HashMap::new();
    let mut position = 0_i64;
    for anchor in page.elements("a") {
        let Some(path) = page
            .attr(anchor, "href")
            .and_then(|href| page_path(base_dir, href))
        else {
            continue;
        };
        let Some(item) = ancestor(page, anchor, "li") else {
            continue;
        };
        let parent = ancestor(page, item, "li")
            .and_then(|above| first_link(page, above))
            .and_then(|href| page_path(base_dir, &href));
        position += 1;
        let title = page.text(anchor).trim().to_owned();
        listed.entry(path).or_insert(Listing {
            parent,
            position,
            title: Some(title),
        });
    }
    listed
}

/// The path of the page `href` leads to, relative to `base_dir`.
pub(crate) fn page_path(base_dir: &str, href: &str) -> Option<String> {
    let href = href.split(['#', '?']).next()?.trim();
    if href.is_empty() {
        return None;
    }
    let path = resolve_relative_bundle_path(base_dir, href)?;
    matches!(
        extension_of(&path).as_str(),
        "html" | "htm" | "md" | "markdown"
    )
    .then_some(path)
}

/// The nearest element above `index` named `tag`.
fn ancestor(page: &Page, index: usize, tag: &str) -> Option<usize> {
    let mut at = index;
    while at != 0 {
        at = page.item(at).parent;
        if page.tag(at) == tag {
            return Some(at);
        }
    }
    None
}

/// The address of the first link under `index`, not under a list within it.
fn first_link(page: &Page, index: usize) -> Option<String> {
    let mut stack: Vec<usize> = page.item(index).children.iter().rev().copied().collect();
    while let Some(at) = stack.pop() {
        match page.tag(at) {
            "a" => {
                if let Some(href) = page.attr(at, "href") {
                    return Some(href.to_owned());
                }
            }
            "ul" | "ol" => {}
            _ => stack.extend(page.item(at).children.iter().rev()),
        }
    }
    None
}

/// The title an HTML export shows a page under (`#title-text`, else `<title>`).
pub(crate) fn title_text(page: &Page) -> Option<String> {
    let shown = (0..page.len())
        .find(|&at| page.attr(at, "id") == Some("title-text"))
        .or_else(|| page.elements("title").into_iter().next())?;
    let text = page
        .text(shown)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    (!text.is_empty()).then_some(text)
}
