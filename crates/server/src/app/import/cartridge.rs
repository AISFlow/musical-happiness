//! An IMS Common Cartridge (`.imscc`, as Canvas and Moodle export a course) as one
//! course: its modules as chapters and the items in them as units, a page's HTML as the
//! unit's body (written as the reader writes a page, never as HTML), a quiz as numbered
//! questions with the answers in a toggle, a web link as a link, a discussion as its
//! text, and the files they show or attach as the unit's images and files. A course is
//! two deep: what nests deeper comes up into its module's chapter. A resource of another
//! kind (an LTI tool) is left out and counted, and so is a file whose name no file may
//! have or that is larger than the organization's largest file.

mod course;
mod manifest;
mod outline;
mod qti;
mod sources;

use std::collections::HashSet;
use std::time::Instant;

use self::course::build_course;
use self::manifest::{MAX_MANIFEST_BYTES, read_manifest};
use self::outline::plan_outline;
pub(crate) use self::sources::is_image;
use self::sources::{Entries, name_of};
use super::bundle::SafeBundle;
use super::bundle_stream::check_parse_deadline;
use super::staged::StagedArchive;
use super::summary::{BundleLimits, ImportSummary, ImportWarningCode};
use crate::error::AppError;

/// The most bytes read of one page, quiz, link or discussion.
const MAX_SOURCE_BYTES: u64 = 2 * 1024 * 1024;
/// The most bytes read of every page, quiz, link and discussion of a cartridge together.
const MAX_SOURCES_BYTES: u64 = 64 * 1024 * 1024;
/// The most characters of Markdown written for one unit.
const MAX_UNIT_MARKDOWN_CHARS: usize = 200_000;
/// The most resources a unit's dependencies are followed to.
const MAX_DEPENDENCIES: usize = 64;
/// The most files of the course the last unit, "강의 자료", lists.
const MAX_COURSE_FILES: usize = 500;
/// The most characters of a title kept.
const MAX_TITLE_CHARS: usize = 200;

/// What a unit shows, as its resource is.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Source {
    Page(usize),
    Quiz(usize),
    LinkOrTopic(usize),
    File(usize),
    /// The course's files no unit shows.
    CourseFiles(Vec<usize>),
}

/// An entry of the course's outline.
#[derive(Debug)]
enum Planned {
    Chapter(String),
    Unit {
        title: String,
        source: Source,
        in_chapter: bool,
        /// The files of the resources the unit's resource depends on.
        attachments: Vec<usize>,
    },
}

/// What [`read_and_plan`] gives: the entries back, the outline, the cartridge's title
/// and what was counted.
type ManifestPlan = (Entries, Vec<Planned>, Option<String>, ImportSummary);

/// Reads the manifest and plans the outline off the runtime: the walk of a manifest of
/// [`MAX_MANIFEST_BYTES`] would hold a runtime's thread.
async fn read_and_plan(manifest_text: String, entries: Entries) -> Result<ManifestPlan, AppError> {
    tokio::task::spawn_blocking(move || {
        let manifest = read_manifest(manifest_text.as_bytes())
            .map_err(|error| AppError::bad_request(error.to_string()))?;
        let mut summary = ImportSummary::default();
        let plan = plan_outline(&manifest, &entries, &mut summary);
        Ok((entries, plan, manifest.title, summary))
    })
    .await
    .map_err(|e| AppError::internal(format_args!("manifest worker failed: {e}")))?
}

/// Converts the cartridge in `bundle` into one course, staged.
///
/// # Errors
///
/// Returns 400 for a bundle without `imsmanifest.xml` or with a manifest the bounded
/// XML reader refuses (a document type among it), 413 past the body budget, and the
/// bundle's errors past its deadline.
pub(crate) async fn convert_cartridge(
    bundle: &SafeBundle,
    limits: &BundleLimits,
    upload_name: &str,
) -> Result<StagedArchive, AppError> {
    let deadline = Instant::now() + limits.parse_timeout;
    let entries = Entries::new(bundle.entries());
    let manifest_entry = entries
        .find("imsmanifest.xml")
        .ok_or_else(|| AppError::bad_request("the cartridge has no imsmanifest.xml"))?;
    let manifest_text = bundle
        .read_text_before(&entries.list[manifest_entry], MAX_MANIFEST_BYTES, deadline)
        .await?;
    let (entries, plan, manifest_title, mut summary) =
        read_and_plan(manifest_text, entries).await?;
    check_parse_deadline(deadline, limits.parse_timeout)?;
    let texts = read_sources(bundle, &entries, &plan, deadline, &mut summary).await?;
    let plan = without_empty(plan, &texts);
    let title = course_title(manifest_title.as_deref(), upload_name);
    let bounds = (
        limits.max_file_bytes,
        limits.max_markdown_depth,
        limits.parse_timeout,
    );
    tokio::task::spawn_blocking(move || {
        let course = build_course(
            &entries,
            plan,
            &texts,
            &title,
            bounds,
            deadline,
            &mut summary,
        )?;
        Ok(StagedArchive {
            containers: vec![course],
            summary,
            authors: super::staged_authors::StagedAuthors::default(),
        })
    })
    .await
    .map_err(|e| AppError::internal(format_args!("cartridge worker failed: {e}")))?
}

/// The course's title: the manifest's, or the upload's name without its extension.
/// Overlong titles are truncated with a warning downstream in [`course::build_course`].
fn course_title(manifest_title: Option<&str>, upload_name: &str) -> String {
    let name = name_of(upload_name);
    let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
    let title = manifest_title
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .unwrap_or(stem)
        .trim();
    if title.is_empty() {
        "Course".to_owned()
    } else {
        title.to_owned()
    }
}

/// The text of each page, quiz, link and discussion of the plan, by entry, each read
/// once and its bytes counted before it is: one that is too large, not UTF-8 or holds
/// U+0000 is left out and counted, and so is every one past [`MAX_SOURCES_BYTES`]
/// together.
async fn read_sources(
    bundle: &SafeBundle,
    entries: &Entries,
    plan: &[Planned],
    deadline: Instant,
    summary: &mut ImportSummary,
) -> Result<Vec<Option<String>>, AppError> {
    let mut texts = vec![None; entries.list.len()];
    let mut tried = HashSet::new();
    let mut spent = 0_u64;
    for planned in plan {
        let Planned::Unit {
            source: Source::Page(e) | Source::Quiz(e) | Source::LinkOrTopic(e),
            ..
        } = planned
        else {
            continue;
        };
        let entry = &entries.list[*e];
        if !tried.insert(*e) {
            continue;
        }
        if spent.saturating_add(entry.unpacked_bytes) > MAX_SOURCES_BYTES {
            summary.push_skipped(
                ImportWarningCode::ContentTruncated,
                &entry.path,
                "past the text a cartridge is read with",
            );
            continue;
        }
        spent = spent.saturating_add(entry.unpacked_bytes);
        match bundle
            .read_text_before(entry, MAX_SOURCE_BYTES, deadline)
            .await
        {
            Ok(text) => texts[*e] = Some(text),
            Err(error) if Instant::now() >= deadline => return Err(error),
            Err(error) => summary.push_skipped(
                ImportWarningCode::UnsupportedEntrySkipped,
                &entry.path,
                error.to_string(),
            ),
        }
    }
    Ok(texts)
}

/// The plan without the units whose text could not be read (each counted already) and
/// the chapters left without a unit, so that the course has neither empty.
fn without_empty(plan: Vec<Planned>, texts: &[Option<String>]) -> Vec<Planned> {
    let readable = |planned: &Planned| match planned {
        Planned::Unit {
            source: Source::Page(e) | Source::Quiz(e) | Source::LinkOrTopic(e),
            ..
        } => texts.get(*e).is_some_and(Option::is_some),
        _ => true,
    };
    let mut units = plan.into_iter().filter(readable).peekable();
    let mut kept = Vec::new();
    while let Some(planned) = units.next() {
        let empty_chapter = matches!(planned, Planned::Chapter(_))
            && !matches!(
                units.peek(),
                Some(Planned::Unit {
                    in_chapter: true,
                    ..
                })
            );
        if !empty_chapter {
            kept.push(planned);
        }
    }
    kept
}

#[cfg(test)]
mod tests;
