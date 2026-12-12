//! Logseq and Roam Research. A Logseq graph is a folder of Markdown outlines: `pages/`,
//! the days of `journals/`, and `assets/`; Roam exports its graph as one JSON or as a
//! Markdown file for each page. Every page becomes a page of the wiki, a namespaced one
//! (`Project/Notes`) under the page of its namespace, and every day of a journal under
//! `일간 노트 / Journals` by year and month. `[[links]]`, `#[[tags]]` and `((block
//! references))` are resolved across the pages, by title, alias and identifier.

use std::mem::size_of;
use std::rc::Rc;
use std::time::Instant;

use fvoci_model::{BODY_MAX_BYTES, new_id};
use jiff::civil::Date;

use super::super::bundle::{SafeBundle, percent_decode_utf8};
use super::super::held::Held;
use super::super::summary::{BundleLimits, ImportFormat, ImportWarningCode};
use super::bear_apple::common_root;
use super::google_keep::has_extension;
use super::outline::{
    Dialect, Outline, References, Referred, outline_bytes, parse_outline, plain_bytes,
    reference_text, render,
};
use super::roam::{MOST_ROAM_JSON_BYTES, add_roam_json, daily_date, day_names};
use super::roam_json::Unread;
use super::{Exported, Note, note_text, off_runtime};
use crate::error::AppError;

/// The folders of a Logseq graph that hold no pages of it.
const NOT_PAGES: [&str; 4] = ["logseq/", ".recycle/", "bak/", "version-files/"];
/// The deepest JSON of Roam nests, as [`super::roam`] reads it.
const MOST_ROAM_JSON_DEPTH: usize = 120;
/// The most bytes one page is written to: a body holds at most [`BODY_MAX_BYTES`].
const MOST_PAGE_BYTES: usize = 2 * BODY_MAX_BYTES;
/// What a block reference holds beside its identifier and text: its entry in the
/// [`References`] of an export, with room for the table to grow.
const REFERENCE_BYTES: usize = 2 * size_of::<(String, Referred)>();

/// A page of an outliner, before it is a note.
#[derive(Debug, Default)]
pub(super) struct OutlinePage {
    pub(super) title: String,
    pub(super) outline: Outline,
    pub(super) day: Option<Date>,
    pub(super) folders: Vec<String>,
    pub(super) aliases: Vec<String>,
    pub(super) base_dir: String,
    pub(super) path: Option<String>,
    pub(super) created: Option<i64>,
    pub(super) updated: Option<i64>,
}

/// Reads the pages of a Logseq graph, or of Roam's Markdown or JSON, in `bundle`.
pub(super) async fn read_outliner(
    bundle: &SafeBundle,
    format: ImportFormat,
    limits: &BundleLimits,
    deadline: Instant,
) -> Result<Exported, AppError> {
    let dialect = if format == ImportFormat::Roam {
        Dialect::Roam
    } else {
        Dialect::Logseq
    };
    let mut exported = Exported::new(format);
    let outlines = bundle
        .entries()
        .iter()
        .filter(|entry| has_extension(&entry.path, "md") || has_extension(&entry.path, "markdown"));
    let root = common_root(outlines.map(|entry| entry.path.as_str()));
    let root_dir = if root.is_empty() {
        String::new()
    } else {
        format!("{root}/")
    };
    let mut pages = Vec::new();
    for entry in bundle.entries() {
        let below = entry.path.strip_prefix(&root_dir).unwrap_or(&entry.path);
        if NOT_PAGES.iter().any(|dir| below.starts_with(dir)) {
            continue;
        }
        if has_extension(below, "md") || has_extension(below, "markdown") {
            let limit = limits.max_text_entry_bytes;
            let summary = &mut exported.summary;
            let Some(text) = note_text(bundle, entry, limit, deadline, summary).await? else {
                exported.assets.offer(entry);
                continue;
            };
            let (path, below, mut held) = (entry.path.clone(), below.to_owned(), exported.held);
            let read = off_runtime(limits, deadline, move || {
                let page = page_of(&path, &below, &text, dialect, &mut held)?;
                Ok((page, held))
            });
            let page;
            (page, exported.held) = read.await?;
            pages.push(page);
        } else if dialect == Dialect::Roam && has_extension(below, "json") {
            let summary = &mut exported.summary;
            let read = note_text(bundle, entry, MOST_ROAM_JSON_BYTES, deadline, summary);
            let Some(text) = read.await? else {
                continue;
            };
            let depth = limits.max_json_nesting_depth.max(MOST_ROAM_JSON_DEPTH);
            let (path, most_pages) = (entry.path.clone(), limits.max_entries);
            exported = off_runtime(limits, deadline, move || {
                let most_pages = usize::try_from(most_pages).unwrap_or(usize::MAX);
                match add_roam_json(&mut exported, text.as_bytes(), depth, most_pages) {
                    Ok(()) => {}
                    Err(Unread::Refused(error)) => return Err(error),
                    // One JSON of a Roam export that is not Roam's is passed over.
                    Err(Unread::NotRoam(reason)) => exported.summary.push_skipped(
                        ImportWarningCode::UnsupportedEntrySkipped,
                        &path,
                        format!("not a Roam JSON export: {reason}"),
                    ),
                }
                Ok(exported)
            })
            .await?;
        } else if has_extension(below, "org") {
            let reason = "Org-mode pages are not imported: export the graph as Markdown";
            exported.summary.push_skipped(
                ImportWarningCode::UnsupportedEntrySkipped,
                &entry.path,
                reason,
            );
        } else {
            exported.assets.offer(entry);
        }
    }
    exported = off_runtime(limits, deadline, move || {
        add_pages(&mut exported, pages, dialect)?;
        Ok(exported)
    })
    .await?;
    if exported.notes.is_empty() {
        return Err(AppError::bad_request(
            "the file holds no pages of an outliner",
        ));
    }
    if dialect == Dialect::Logseq && !root.is_empty() {
        exported.title = root.rsplit('/').next().map(str::to_owned);
    }
    Ok(exported)
}

/// The page of the Markdown `text` at `path` (`below` the graph's folder), what it holds
/// taken from `held` as it is read.
fn page_of(
    path: &str,
    below: &str,
    text: &str,
    dialect: Dialect,
    held: &mut Held,
) -> Result<OutlinePage, AppError> {
    let name = below.rsplit('/').next().unwrap_or(below);
    let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
    let outline = parse_outline(text, held)?;
    let decoded = match dialect {
        Dialect::Logseq => {
            let joined = stem.replace("___", "/");
            percent_decode_utf8(&joined).unwrap_or(joined)
        }
        Dialect::Roam => stem.to_owned(),
    };
    let title = outline.property("title").map_or(decoded, str::to_owned);
    let day = match dialect {
        Dialect::Logseq if below.starts_with("journals/") => file_date(stem),
        Dialect::Logseq => None,
        Dialect::Roam => daily_date(&title),
    };
    let mut aliases: Vec<String> = outline.property("alias").map_or_else(Vec::new, list);
    let mut folders = Vec::new();
    let mut shown = title.clone();
    if day.is_none() && dialect == Dialect::Logseq && title.contains('/') {
        let parts: Vec<&str> = title
            .split('/')
            .map(str::trim)
            .filter(|p| !p.is_empty())
            .collect();
        if let Some((last, namespace)) = parts.split_last() {
            folders = namespace.iter().map(|part| (*part).to_owned()).collect();
            aliases.push(title.clone());
            (*last).clone_into(&mut shown);
        }
    }
    Ok(OutlinePage {
        title: shown,
        outline,
        day,
        folders,
        aliases,
        base_dir: path.rsplit_once('/').map_or("", |(dir, _)| dir).to_owned(),
        path: Some(path.to_owned()),
        ..OutlinePage::default()
    })
}

/// Adds `pages` to `exported` as notes, their block references resolved across them. Each
/// is written to at most [`MOST_PAGE_BYTES`], and all of them grow past what they were
/// read from by no more than the export's room ([`Exported::growth`]); a page cut there
/// is said so. What a page's outline held is given back as it is written.
///
/// # Errors
///
/// 413 once what the notes and their references hold is past [`Exported::held`].
pub(super) fn add_pages(
    exported: &mut Exported,
    mut pages: Vec<OutlinePage>,
    dialect: Dialect,
) -> Result<(), AppError> {
    let ids: Vec<Rc<str>> = pages.iter().map(|_| Rc::from(new_id())).collect();
    let mut references = References::new();
    // What the references hold, their identifiers taken when their blocks were read.
    let mut referred = 0;
    for (page, id) in pages.iter_mut().zip(&ids) {
        for block in &mut page.outline.blocks {
            if let Some(uid) = block.uid.take()
                && !references.contains_key(&uid)
            {
                let text = reference_text(&block.text, dialect);
                exported.held.take(REFERENCE_BYTES + text.len())?;
                referred += REFERENCE_BYTES + text.len() + uid.len();
                let page_id = Rc::clone(id);
                references.insert(uid, Referred { page_id, text });
            }
        }
    }
    for (page, id) in pages.into_iter().zip(ids) {
        let plain = plain_bytes(&page.outline);
        let most = plain.saturating_add(exported.growth).min(MOST_PAGE_BYTES);
        let rendered = render(&page.outline, dialect, &references, most);
        exported.held.give_back(outline_bytes(&page.outline));
        let grown = rendered.markdown.len().saturating_sub(plain);
        exported.growth = exported.growth.saturating_sub(grown);
        if rendered.cut {
            let reason = "the page is longer written out (its block references and nesting) \
                          than a page may be: only its first part is imported";
            exported
                .summary
                .push_warning(ImportWarningCode::ContentTruncated, &page.title, reason);
        }
        let markdown = rendered.markdown;
        let tags = page.outline.property("tags").map_or_else(Vec::new, list);
        let mut aliases = page.aliases;
        let title = match page.day {
            Some(day) => {
                aliases.push(page.title.clone());
                aliases.extend(day_names(day));
                day.to_string()
            }
            None => page.title,
        };
        exported.push(Note {
            id: id.to_string(),
            title,
            markdown,
            base_dir: page.base_dir,
            path: page.path,
            folders: page.folders,
            day: page.day,
            created: page.created,
            updated: page.updated,
            tags,
            aliases,
            ..Note::default()
        })?;
    }
    drop(references);
    exported.held.give_back(referred);
    Ok(())
}

/// The day a Logseq journal's file is named for (`2024_01_31`, `2024-01-31`).
fn file_date(stem: &str) -> Option<Date> {
    let digits: String = stem.chars().filter(char::is_ascii_digit).collect();
    if digits.len() != 8 || stem.len() > 10 {
        return None;
    }
    let year: i16 = digits[..4].parse().ok()?;
    let month: i8 = digits[4..6].parse().ok()?;
    let day: i8 = digits[6..].parse().ok()?;
    Date::new(year, month, day).ok()
}

/// The items of a property's list (`a, [[b c]], #d`).
fn list(value: &str) -> Vec<String> {
    value
        .split(',')
        .map(|item| {
            item.trim()
                .trim_start_matches('#')
                .trim_start_matches("[[")
                .trim_end_matches("]]")
                .trim()
                .to_owned()
        })
        .filter(|item| !item.is_empty())
        .collect()
}
