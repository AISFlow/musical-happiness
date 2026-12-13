//! A Confluence space export (`.zip`) as a wiki: a page of each page, nested as the
//! space nests them, with their attachments as the wiki's files and their comments.
//!
//! The ZIP is opened as every bundle is ([`SafeBundle`]: no path out of it, no link,
//! no entry past the limits of size, count or ratio). An XML export is read from its
//! `entities.xml` ([`entities`]: no document type, so no entity of one, is read) and
//! its bodies in storage format; an HTML export from its pages and the list of them in
//! `index.html` ([`sources`]); pages written as Markdown are read as they are. Every
//! page is written as Markdown of what it shows ([`emit`], [`macros`]) and read back
//! into a body, so nothing of it is kept but what a body may hold: info, note, warning
//! and tip panels are callouts, code macros code blocks, expands toggles, links to
//! pages references, and images and links of attachments files of the wiki. A page or
//! comment past the bounds of one, or unreadable, is left out (a page kept, empty, under
//! its title) and the summary tells so; the rest of the space is imported.

mod assets;
mod emit;
mod entities;
mod macros;
mod pages;
mod plan;
mod sources;
mod storage;
#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use fvoci_model::{
    BLOCK_TITLE_MAX_CHARS, Block, BlockType, CONTAINER_TITLE_MAX_CHARS, Container, ContainerKind,
    ContainerVisibility, JsonMap, PAGE_ORDER_FIELD, PageLimits, new_id,
};
use serde_json::Value;

use super::ImportOptions;
use super::bundle::{BundleEntry, SafeBundle};
use super::bundle_stream::check_parse_deadline;
use super::markdown_nodes::BodyBudget;
use super::staged::{FileOrigin, StagedArchive, StagedContainer};
use super::staged_authors::StagedAuthors;
use super::summary::{
    BundleLimits, ImportFormat, ImportSummary, ImportWarningCode, truncate_chars,
    truncate_with_warning,
};
use crate::app::App;
use crate::error::{AppError, Reason};
use assets::{PageIndex, PageLinks, Staged};
use pages::{ReadPage, Written, leaves_out, read_comment, read_page};
use plan::{Node, place_pages};
use sources::{Body, SourceAttachment, SourcePage, Space};

/// The largest `entities.xml` read: it holds every page's body, all in memory at once.
const MAX_ENTITIES_BYTES: u64 = 64 * 1024 * 1024;

impl App {
    /// Imports a Confluence space export at `path` as a wiki.
    ///
    /// # Errors
    ///
    /// Returns 400 for a ZIP that is not a Confluence space export or is unsafe, an
    /// `entities.xml` with a document type, and 413 past the limits of `limits` or of
    /// the organization's wiki pages; and the errors of storing it.
    pub(super) async fn import_confluence(
        &self,
        path: &Path,
        options: &ImportOptions,
        limits: BundleLimits,
    ) -> Result<ImportSummary, AppError> {
        let temp_root = self.config().tmp_dir();
        let bundle = SafeBundle::open(path, &temp_root, limits).await?;
        let staged = convert_confluence_bundle(&bundle, &limits, options.page_limits).await?;
        self.commit_staged_archive(staged, FileOrigin::Bundle(&bundle), options, &limits)
            .await
    }
}

/// Converts the space export in `bundle` into a staged wiki.
///
/// # Errors
///
/// As [`App::import_confluence`], before anything is stored.
pub(crate) async fn convert_confluence_bundle(
    bundle: &SafeBundle,
    limits: &BundleLimits,
    page_limits: PageLimits,
) -> Result<StagedArchive, AppError> {
    let deadline = Instant::now() + limits.parse_timeout;
    let mut summary = ImportSummary::new(ImportFormat::Confluence);
    for skipped in bundle.skipped() {
        let why = "what macOS adds beside the files, which is no page or file of the export";
        summary.push_warning(ImportWarningCode::UnsupportedEntrySkipped, skipped, why);
    }
    let mut space = read_space(bundle, limits, deadline).await?;
    for (item, why) in std::mem::take(&mut space.left_out) {
        summary.push_warning(ImportWarningCode::UnsupportedEntrySkipped, &item, why);
    }
    check_counts(&space, limits, page_limits)?;
    let index = Arc::new(page_index(&space.pages));
    let space = Arc::new(space);
    let mut work = Work {
        staged: Staged::default(),
        budget: BodyBudget::default(),
    };
    let mut read = Vec::with_capacity(space.pages.len());
    for at in 0..space.pages.len() {
        check_parse_deadline(deadline, limits.parse_timeout)?;
        let text = match page_text(bundle, &space.pages[at], limits, deadline).await {
            Ok(text) => text,
            Err(error) if leaves_out(&error, deadline) => {
                read.push((ReadPage::without_content(&error), Vec::new()));
                continue;
            }
            Err(error) => return Err(error),
        };
        let (page, comments, back) = read_off_thread(
            Arc::clone(&space),
            Arc::clone(&index),
            at,
            text,
            work,
            limits,
            deadline,
        )
        .await?;
        work = back;
        work.budget.charge(page.body.as_ref())?;
        for comment in &comments {
            work.budget.charge(comment.body.as_ref())?;
        }
        read.push((page, comments));
    }
    // A page read as time ran out was read in part: the import is refused instead.
    check_parse_deadline(deadline, limits.parse_timeout)?;
    let container = build_wiki(&space, &index, read, page_limits, work.staged, &mut summary);
    Ok(StagedArchive {
        containers: vec![container],
        summary,
        authors: StagedAuthors::default(),
    })
}

/// The space of the export: an XML export where it has `entities.xml`, else its pages.
async fn read_space(
    bundle: &SafeBundle,
    limits: &BundleLimits,
    deadline: Instant,
) -> Result<Space, AppError> {
    if let Some(entry) = sources::entities_entry(bundle) {
        let root = entry
            .path
            .strip_suffix("entities.xml")
            .unwrap_or_default()
            .to_owned();
        let xml = bundle
            .read_text_before(entry, MAX_ENTITIES_BYTES, deadline)
            .await?;
        let entities = tokio::task::spawn_blocking(move || entities::read_entities(&xml))
            .await
            .map_err(|error| {
                AppError::internal(format_args!("entities.xml task failed: {error}"))
            })??;
        return Ok(sources::xml_space(bundle, &root, entities));
    }
    let index = match sources::index_entry(bundle) {
        Some(entry) => {
            let html = bundle
                .read_text_before(entry, limits.max_text_entry_bytes, deadline)
                .await?;
            Some((entry.path.clone(), html))
        }
        None => None,
    };
    let space = match index {
        Some((path, html)) => {
            let page = tokio::task::spawn_blocking(move || {
                crate::app::reader::parse_until(&html, deadline)
            })
            .await
            .map_err(|error| AppError::internal(format_args!("index.html task failed: {error}")))?;
            sources::file_space(bundle, Some((&path, &page)))
        }
        None => sources::file_space(bundle, None),
    };
    if space.pages.is_empty() {
        return Err(AppError::bad_request(
            "not a Confluence space export: it has no entities.xml and no HTML or Markdown pages",
        ));
    }
    Ok(space)
}

/// Refuses a space of more pages than a wiki may have, or of more items than an
/// import takes.
fn check_counts(
    space: &Space,
    limits: &BundleLimits,
    page_limits: PageLimits,
) -> Result<(), AppError> {
    let pages = space.pages.len();
    if usize::try_from(page_limits.pages).is_ok_and(|most| pages > most) {
        return Err(crate::app::pages::refused_without_member(
            fvoci_store::StoreError::InvalidBlock {
                id: String::new(),
                source: fvoci_model::BlockError::TooManyPages {
                    limit: page_limits.pages,
                },
            },
        ));
    }
    let comments: usize = space.comments.values().map(Vec::len).sum();
    let attachments: usize = space.attachments.values().map(Vec::len).sum();
    let items = 1 + pages + comments + attachments;
    if u64::try_from(items).is_ok_and(|items| items > limits.max_entries) {
        return Err(AppError::too_large(
            format_args!(
                "the Confluence export holds more than {} items",
                limits.max_entries
            ),
            limits.max_entries,
        )
        .with_reason(Reason::ArchiveTooLarge));
    }
    Ok(())
}

/// The new identifier of each page, and what links name them by.
fn page_index(pages: &[SourcePage]) -> PageIndex {
    let mut index = PageIndex::default();
    for page in pages {
        let id = new_id();
        index
            .by_title
            .entry(page.title.trim().to_owned())
            .or_insert_with(|| id.clone());
        index.by_key.insert(page.key.clone(), id.clone());
        index.ids.insert(id);
    }
    index
}

/// The text of a page: its storage format, or its file read.
async fn page_text(
    bundle: &SafeBundle,
    page: &SourcePage,
    limits: &BundleLimits,
    deadline: Instant,
) -> Result<String, AppError> {
    let entry: &BundleEntry = match &page.body {
        Body::Storage(text) => return Ok(text.clone()),
        Body::Html(entry) | Body::Markdown(entry) => entry,
    };
    bundle
        .read_text_before(entry, limits.max_text_entry_bytes, deadline)
        .await
}

/// What reading the pages carries from one to the next.
struct Work {
    staged: Staged,
    budget: BodyBudget,
}

/// A comment read, and when it was made: comments are stored oldest first, each as
/// made now, its time in its first line.
struct ReadComment {
    body: Option<fvoci_model::Body>,
    created_at: i64,
}

/// Reads the page at `at` of `space`, and its comments, off the runtime.
async fn read_off_thread(
    space: Arc<Space>,
    index: Arc<PageIndex>,
    at: usize,
    text: String,
    mut work: Work,
    limits: &BundleLimits,
    deadline: Instant,
) -> Result<(ReadPage, Vec<ReadComment>, Work), AppError> {
    let max_depth = limits.max_markdown_depth;
    tokio::task::spawn_blocking(move || {
        let page = &space.pages[at];
        let written = match page.body {
            Body::Storage(_) => Written::Storage,
            Body::Html(_) => Written::Html,
            Body::Markdown(_) => Written::Markdown,
        };
        let no_attachments: &[SourceAttachment] = &[];
        let mut links = PageLinks {
            pages: &index,
            entries: &space.entries,
            attachments: space
                .attachments
                .get(&page.key)
                .map_or(no_attachments, Vec::as_slice),
            names: HashMap::new(),
            base_dir: page.base_dir(),
            staged: &mut work.staged,
            markdown: written == Written::Markdown,
        };
        let time = deadline.saturating_duration_since(Instant::now());
        let title = space.title.as_deref();
        let mut read = match read_page(
            &text, written, &page.key, title, &mut links, max_depth, time,
        ) {
            Ok(read) => read,
            Err(error) if leaves_out(&error, deadline) => ReadPage::without_content(&error),
            Err(error) => return Err(error),
        };
        let mut comments = Vec::new();
        for comment in space.comments.get(&page.key).map_or(&[][..], Vec::as_slice) {
            let time = deadline.saturating_duration_since(Instant::now());
            let (body, notes) = match read_comment(comment, &mut links, max_depth, time) {
                Ok(read) => read,
                Err(error) if leaves_out(&error, deadline) => {
                    read.left_out
                        .push(format!("a comment is left out: {error}"));
                    continue;
                }
                Err(error) => return Err(error),
            };
            read.notes.extend(notes);
            comments.push(ReadComment {
                body,
                created_at: comment.created_at.unwrap_or(0),
            });
        }
        comments.sort_by_key(|comment| comment.created_at);
        Ok((read, comments, work))
    })
    .await
    .map_err(|error| AppError::internal(format_args!("Confluence page task failed: {error}")))?
}

/// The wiki of the pages read.
fn build_wiki(
    space: &Space,
    index: &PageIndex,
    read: Vec<(ReadPage, Vec<ReadComment>)>,
    page_limits: PageLimits,
    staged: Staged,
    summary: &mut ImportSummary,
) -> StagedContainer {
    let wiki_id = new_id();
    let titles = page_titles(space, &read);
    let nodes: Vec<Node<'_>> = space
        .pages
        .iter()
        .zip(&read)
        .zip(&titles)
        .map(|((page, (read, _)), title)| Node {
            key: &page.key,
            title,
            parent: page.parent.as_deref().or(read.parent.as_deref()),
            position: page.position,
        })
        .collect();
    let placed = place_pages(&nodes, page_limits, summary);
    let ids: Vec<&String> = space
        .pages
        .iter()
        .map(|page| &index.by_key[&page.key])
        .collect();
    let mut read: Vec<Option<(ReadPage, Vec<ReadComment>)>> = read.into_iter().map(Some).collect();
    let mut blocks = Vec::with_capacity(placed.len());
    for place in placed {
        let Some((page, comments)) = read[place.index].take() else {
            continue;
        };
        let title = &titles[place.index];
        for note in page.notes {
            summary.push_warning(note.code, title, note.reason);
        }
        for why in page.left_out {
            summary.push_skipped(ImportWarningCode::UnsupportedEntrySkipped, title, why);
        }
        if title.chars().count() > BLOCK_TITLE_MAX_CHARS {
            summary.push_warning(
                ImportWarningCode::ContentTruncated,
                title,
                "its title is cut to fit",
            );
        }
        let mut fields = JsonMap::new();
        fields.insert(PAGE_ORDER_FIELD.to_owned(), Value::String(place.order));
        let id = ids[place.index].clone();
        blocks.push(Block {
            id: id.clone(),
            container_id: wiki_id.clone(),
            parent_id: place
                .parent
                .map_or_else(String::new, |above| ids[above].clone()),
            block_type: BlockType::Page,
            title: truncate_chars(title, BLOCK_TITLE_MAX_CHARS),
            fields,
            body: page.body,
            ..Block::default()
        });
        blocks.extend(comments.into_iter().map(|comment| Block {
            id: new_id(),
            container_id: wiki_id.clone(),
            parent_id: id.clone(),
            block_type: BlockType::Comment,
            body: comment.body,
            ..Block::default()
        }));
    }
    let title = space
        .title
        .as_deref()
        .map(str::trim)
        .filter(|title| !title.is_empty())
        .unwrap_or("Confluence import");
    StagedContainer {
        container: Container {
            id: wiki_id,
            visibility: ContainerVisibility::Private,
            kind: ContainerKind::Wiki,
            title: truncate_with_warning(title, CONTAINER_TITLE_MAX_CHARS, "title", summary),
            ..Container::default()
        },
        blocks,
        files: staged.files,
    }
}

/// The title of each page: the one its page shows (HTML export), else the export's.
fn page_titles(space: &Space, read: &[(ReadPage, Vec<ReadComment>)]) -> Vec<String> {
    space
        .pages
        .iter()
        .zip(read)
        .map(|(page, (read, _))| {
            let title = read.title.as_deref().unwrap_or(&page.title).trim();
            if title.is_empty() {
                "Untitled".to_owned()
            } else {
                title.to_owned()
            }
        })
        .collect()
}
