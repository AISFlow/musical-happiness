//! The wiki an export of notes becomes: one page for each note, under pages for its
//! folders, the journals of an outliner under `일간 노트 / Journals` by year and month,
//! and every note by the month it was made in where the import asks for it. The tree is
//! held to the wiki's limits before any body is made, and each body is made with the
//! importers' Markdown converter, its files and `[[links]]` resolved in the export.

use std::collections::{BTreeMap, HashMap};
use std::time::Instant;

use fvoci_model::{
    BLOCK_TITLE_MAX_CHARS, Block, BlockError, BlockType, Body, CONTAINER_TITLE_MAX_CHARS,
    Container, ContainerKind, ContainerVisibility, JsonMap, PAGE_ICON_FIELD, PAGE_ORDER_FIELD,
    PageLimits, TimeZone, day_at, new_id, order_between,
};
use fvoci_store::StoreError;
use serde_json::Value;

use super::super::ImportOptions;
use super::super::bundle_stream::check_parse_deadline;
use super::super::markdown::{
    BodyContext, MarkdownNotice, blocks_to_body, markdown_to_blocks_with_wikilinks,
};
use super::super::markdown_nodes::BodyBudget;
use super::super::staged::{StagedArchive, StagedContainer};
use super::super::staged_authors::StagedAuthors;
use super::super::summary::{
    BundleLimits, ImportSummary, ImportWarningCode, truncate_chars, truncate_with_warning,
};
use super::markdown_text::escaped;
use super::resolve::{Assets, NoteResolver, Shelf, Titles};
use super::{Exported, Note, default_title, off_runtime};
use crate::app::pages::refused_without_member;
use crate::error::{AppError, Reason};

/// The page the days of a journal sit under.
pub(super) const JOURNALS: &str = "일간 노트 / Journals";

/// How much of a note's Markdown is made into its body again when the whole of it is
/// past a body's bounds (nodes, text, depth): the rest is left out, and said so.
const CUT_MARKDOWN_BYTES: usize = 512 * 1024;

/// How the notes that are no journal's days are grouped.
#[derive(Debug, Clone)]
pub(super) enum Grouping {
    /// Under their folders alone.
    None,
    /// Under their folders and the year and month each was made, as the importer's time
    /// zone counts them.
    Month(TimeZone),
}

/// Lays out the notes of `exported` as one wiki and makes their bodies, off the runtime.
/// The wiki is titled as the export says, else `named` (the uploaded file's name), else
/// after its format.
pub(super) async fn stage(
    exported: Exported,
    named: Option<String>,
    grouping: Grouping,
    limits: &BundleLimits,
    options: &ImportOptions,
    deadline: Instant,
) -> Result<StagedArchive, AppError> {
    let limits = *limits;
    let page_limits = options.page_limits;
    off_runtime(&limits, deadline, move || {
        let layout = Layout {
            grouping,
            limits: &limits,
            page_limits,
            deadline,
        };
        layout.stage(exported, named)
    })
    .await
}

/// How the pages of an import are laid out and bounded.
struct Layout<'a> {
    grouping: Grouping,
    limits: &'a BundleLimits,
    page_limits: PageLimits,
    deadline: Instant,
}

/// A page that holds others and has no note of its own: a folder, a year, a month.
struct Folder {
    id: String,
    title: String,
}

/// The folders made as pages and where each stands, and where each note stands.
type Placed = (Vec<(Folder, Place)>, Vec<Place>);

/// Where a page stands: its parent (empty at the top) and its order there.
#[derive(Default, Clone)]
struct Place {
    parent: String,
    order: String,
}

impl Layout<'_> {
    fn stage(&self, exported: Exported, named: Option<String>) -> Result<StagedArchive, AppError> {
        let Exported {
            title,
            mut notes,
            assets,
            mut summary,
            ..
        } = exported;
        if notes.is_empty() {
            return Err(AppError::bad_request("the export holds no notes to import"));
        }
        // The days of a journal in the order they came, after the notes.
        notes.sort_by_key(|note| note.day);
        let (folders, places) = self.place(&mut notes)?;
        let mut titles = Titles::default();
        for note in &notes {
            titles.name(&note.title, &note.id);
            for alias in &note.aliases {
                titles.name(alias, &note.id);
            }
            if let Some(path) = &note.path {
                titles.place(path, &note.id);
            }
        }
        let wiki_id = new_id();
        let mut blocks = Vec::with_capacity(folders.len() + notes.len());
        for (folder, at) in folders {
            blocks.push(page(&folder.id, &folder.title, &at, JsonMap::new()));
        }
        let mut staged = Shelf::default();
        let mut budget = BodyBudget::default();
        for (note, place) in notes.iter().zip(places) {
            check_parse_deadline(self.deadline, self.limits.parse_timeout)?;
            let body = self.body(note, &assets, &titles, &mut staged, &mut summary);
            budget.charge(body.as_ref())?;
            let mut fields = JsonMap::new();
            if let Some(icon) = note.icon {
                fields.insert(PAGE_ICON_FIELD.to_owned(), Value::from(icon));
            }
            let mut block = page(&note.id, &note.title, &place, fields);
            block.body = body;
            if let Some(created) = note.created.or(note.updated) {
                block.created_at = created;
                block.updated_at = note.updated.unwrap_or(created).max(created);
            }
            blocks.push(block);
        }
        let format = summary.format;
        let title = title.or(named).filter(|title| !title.trim().is_empty());
        let container = Container {
            id: wiki_id,
            visibility: ContainerVisibility::Private,
            kind: ContainerKind::Wiki,
            title: container_title(
                title.as_deref().unwrap_or(default_title(format)),
                &mut summary,
            ),
            ..Container::default()
        };
        Ok(StagedArchive {
            containers: vec![StagedContainer {
                container,
                blocks,
                files: staged.files,
            }],
            summary,
            authors: StagedAuthors::default(),
        })
    }

    /// The folder of each note, made as pages where no note is that folder, and where each
    /// page stands. Refused past the wiki's limits, before any body is made.
    fn place(&self, notes: &mut [Note]) -> Result<Placed, AppError> {
        let most_folders = usize::try_from(self.page_limits.depth.saturating_sub(1))
            .unwrap_or(usize::MAX)
            .max(1);
        let mut by_path: HashMap<Vec<String>, String> = HashMap::new();
        for note in notes.iter_mut() {
            note.folders = self.folders_of(note, most_folders);
            let mut path = note.folders.clone();
            path.push(note.title.clone());
            by_path.entry(path).or_insert_with(|| note.id.clone());
        }
        let mut folders: BTreeMap<Vec<String>, String> = BTreeMap::new();
        for note in notes.iter() {
            for depth in 1..=note.folders.len() {
                let prefix = &note.folders[..depth];
                if !by_path.contains_key(prefix) && !folders.contains_key(prefix) {
                    folders.insert(prefix.to_vec(), new_id());
                }
            }
        }
        self.check_room(notes.len().saturating_add(folders.len()))?;
        let parent_of = |path: &[String]| -> String {
            if path.is_empty() {
                return String::new();
            }
            by_path
                .get(path)
                .or_else(|| folders.get(path))
                .cloned()
                .unwrap_or_default()
        };
        let mut last: HashMap<String, String> = HashMap::new();
        let mut next_place = |parent: String| -> Place {
            let before = last.get(&parent).map(String::as_str);
            let order = order_between(before, None).unwrap_or_else(|_| "V".to_owned());
            last.insert(parent.clone(), order.clone());
            Place { parent, order }
        };
        let mut made = Vec::with_capacity(folders.len());
        for (path, id) in &folders {
            let place = next_place(parent_of(&path[..path.len() - 1]));
            let title = path.last().cloned().unwrap_or_default();
            made.push((
                Folder {
                    id: id.clone(),
                    title,
                },
                place,
            ));
        }
        let places = notes
            .iter()
            .map(|note| next_place(parent_of(&note.folders)))
            .collect();
        Ok((made, places))
    }

    /// The folders `note` sits in as the import lays it out: a journal's day under the
    /// journals by year and month, any other note under its own folders and, grouped by
    /// month, under the year and month it was made. At most `most` deep: the folders past
    /// that are joined into the last.
    fn folders_of(&self, note: &Note, most: usize) -> Vec<String> {
        let mut folders = if let Some(day) = note.day {
            vec![
                JOURNALS.to_owned(),
                format!("{:04}", day.year()),
                format!("{:04}-{:02}", day.year(), day.month()),
            ]
        } else {
            let mut folders: Vec<String> = note.folders.iter().map(|f| page_title(f)).collect();
            // The day as `YYYY-MM-DD`, in years 1 to 9999.
            if let Grouping::Month(zone) = &self.grouping
                && let Some(made) = note.created.or(note.updated)
                && let Some(day) = day_at(made, zone)
            {
                folders.push(day[..4].to_owned());
                folders.push(day[..7].to_owned());
            }
            folders
        };
        if folders.len() > most {
            let tail = folders.split_off(most - 1).join(" / ");
            folders.push(tail);
        }
        folders
    }

    fn check_room(&self, pages: usize) -> Result<(), AppError> {
        let items = u64::try_from(pages).unwrap_or(u64::MAX).saturating_add(1);
        if items > self.limits.max_entries {
            let most = self.limits.max_entries;
            return Err(AppError::too_large(
                format_args!("the export makes more than {most} pages and files"),
                most,
            )
            .with_reason(Reason::ArchiveTooLarge));
        }
        if usize::try_from(self.page_limits.pages).is_ok_and(|most| pages > most) {
            return Err(refused_without_member(StoreError::InvalidBlock {
                id: String::new(),
                source: BlockError::TooManyPages {
                    limit: self.page_limits.pages,
                },
            }));
        }
        Ok(())
    }

    /// The body of `note`. One past a body's bounds is made again of its first part, and
    /// one that is not made at all is left empty, each said so in `summary`.
    fn body(
        &self,
        note: &Note,
        assets: &Assets,
        titles: &Titles,
        staged: &mut Shelf,
        summary: &mut ImportSummary,
    ) -> Option<Body> {
        let markdown = note_markdown(note);
        let mut resolver = NoteResolver {
            base_dir: &note.base_dir,
            assets,
            titles,
            shelf: staged,
        };
        let mark = resolver.shelf.mark();
        let depth = self.limits.max_markdown_depth;
        let made = convert(&markdown, depth, &mut resolver).or_else(|error| {
            resolver.shelf.rewind(mark);
            let reason = format!("only the first part of the note is imported: {error}");
            summary.push_warning(ImportWarningCode::ContentTruncated, &note.title, reason);
            let cut = &markdown[..markdown.floor_char_boundary(CUT_MARKDOWN_BYTES)];
            let cut = cut.rsplit_once("\n\n").map_or(cut, |(head, _)| head);
            convert(cut, depth, &mut resolver)
        });
        match made {
            Ok((body, notices)) => {
                for notice in notices {
                    summary.push_warning(notice.code, &note.title, notice.reason);
                }
                body
            }
            Err(error) => {
                resolver.shelf.rewind(mark);
                let reason = format!("the note's text is left out: {error}");
                summary.push_warning(ImportWarningCode::ContentTruncated, &note.title, reason);
                None
            }
        }
    }
}

fn convert(
    markdown: &str,
    depth: usize,
    resolver: &mut NoteResolver<'_>,
) -> Result<(Option<Body>, Vec<MarkdownNotice>), AppError> {
    let made = markdown_to_blocks_with_wikilinks(markdown, BodyContext::Document, depth, resolver)?;
    Ok((blocks_to_body(made.nodes)?, made.notices))
}

/// The Markdown of a note's page: its tags first, then its own, without U+0000.
fn note_markdown(note: &Note) -> String {
    let mut markdown = String::with_capacity(note.markdown.len() + 64);
    if !note.tags.is_empty() {
        let tags: Vec<String> = note.tags.iter().map(|tag| escaped(tag)).collect();
        markdown.push_str("🏷️ ");
        markdown.push_str(&tags.join(" · "));
        markdown.push_str("\n\n");
    }
    markdown.push_str(&note.markdown);
    if markdown.contains('\0') {
        markdown = markdown.replace('\0', "");
    }
    markdown
}

fn page(id: &str, title: &str, place: &Place, mut fields: JsonMap) -> Block {
    fields.insert(
        PAGE_ORDER_FIELD.to_owned(),
        Value::String(place.order.clone()),
    );
    Block {
        id: id.to_owned(),
        parent_id: place.parent.clone(),
        block_type: BlockType::Page,
        title: page_title(title),
        fields,
        ..Block::default()
    }
}

fn clean_title_line(raw: &str) -> String {
    let clean: String = raw
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let clean = clean.split_whitespace().collect::<Vec<_>>().join(" ");
    if clean.is_empty() {
        "Untitled".to_owned()
    } else {
        clean
    }
}

/// `raw` as a page's title: on one line, without control letters, not blank, no longer
/// than a block title may be.
pub(super) fn page_title(raw: &str) -> String {
    truncate_chars(&clean_title_line(raw), BLOCK_TITLE_MAX_CHARS)
}

fn container_title(raw: &str, summary: &mut ImportSummary) -> String {
    let clean = clean_title_line(raw);
    truncate_with_warning(&clean, CONTAINER_TITLE_MAX_CHARS, "title", summary)
}
