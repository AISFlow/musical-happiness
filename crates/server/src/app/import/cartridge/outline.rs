//! The outline of a cartridge's course: its modules as chapters, the items with a
//! resource below each as units, and what each unit shows, by its resource's kind. The
//! outline is two deep, as a course is; what nests deeper comes up into its module's
//! chapter, and a resource's dependencies are followed breadth first, each once.

use std::collections::{BTreeSet, HashSet, VecDeque};

use fvoci_model::{CHAPTERS_PER_COURSE, UNITS_PER_COURSE};

use super::manifest::{Manifest, OrgItem};
use super::sources::Entries;
use super::{MAX_COURSE_FILES, MAX_DEPENDENCIES, MAX_TITLE_CHARS, Planned, Source};
use crate::app::import::summary::{ImportSummary, ImportWarningCode};

/// The outline of the course: the modules of the organization (its own items, or those
/// of its one root item) as chapters, the items with a resource below each as its units,
/// a module that is a resource itself as a unit at the top, and the course's files no
/// unit shows as a last unit. Past a course's chapters or units, the rest are counted.
pub(super) fn plan_outline(
    manifest: &Manifest,
    entries: &Entries,
    summary: &mut ImportSummary,
) -> Vec<Planned> {
    let items = &manifest.items;
    let top: Vec<&OrgItem> = items.iter().filter(|i| i.depth == 1).collect();
    let level = if top.len() == 1 && top[0].resource.is_none() && items.len() > 1 {
        2
    } else {
        1
    };
    let mut plan = Vec::new();
    let mut used = HashSet::new();
    let (mut chapters, mut units) = (0_u32, 0_u32);
    let mut index = 0;
    while index < items.len() {
        let module = &items[index];
        let end = (index + 1..items.len())
            .find(|&j| items[j].depth <= module.depth.max(level))
            .unwrap_or(items.len());
        if module.depth != level {
            index += 1;
            continue;
        }
        let children: Vec<_> = items[index + 1..end]
            .iter()
            .filter(|item| item.resource.is_some())
            .collect();
        let in_chapter = !children.is_empty();
        if in_chapter {
            if chapters < CHAPTERS_PER_COURSE {
                chapters += 1;
                plan.push(Planned::Chapter(clip(&module.title)));
            } else {
                summary.push_skipped(
                    ImportWarningCode::ContentTruncated,
                    &module.title,
                    "past the chapters a course may have",
                );
                index = end;
                continue;
            }
        }
        // A module that is a resource itself is the first unit of its chapter.
        let leaves = std::iter::once(module).chain(children);
        for item in leaves.filter(|i| i.resource.is_some()) {
            let Some(mut planned) = plan_unit(manifest, entries, item, &mut used, summary) else {
                continue;
            };
            if let Planned::Unit {
                in_chapter: nested, ..
            } = &mut planned
            {
                *nested = in_chapter;
            }
            if units < UNITS_PER_COURSE {
                units += 1;
                plan.push(planned);
            } else {
                summary.push_skipped(
                    ImportWarningCode::ContentTruncated,
                    &item.title,
                    "past the units a course may have",
                );
            }
        }
        index = end;
    }
    let files = course_files(manifest, entries, &used);
    if !files.is_empty() && units < UNITS_PER_COURSE {
        plan.push(Planned::Unit {
            title: "강의 자료".to_owned(),
            source: Source::CourseFiles(files),
            in_chapter: false,
            attachments: Vec::new(),
        });
    }
    if manifest.left_out > 0 {
        summary.push_skipped(
            ImportWarningCode::ContentTruncated,
            format!("{} manifest entries", manifest.left_out),
            "past the items or resources a cartridge is read with",
        );
    }
    plan
}

fn clip(title: &str) -> String {
    let title: String = title.trim().chars().take(MAX_TITLE_CHARS).collect();
    if title.is_empty() {
        "Untitled".to_owned()
    } else {
        title
    }
}

/// The unit an item shows, by its resource's kind, at the top of the course; `None`,
/// counted, for a resource the manifest does not have, of a kind no unit shows, or whose
/// file the bundle lacks.
fn plan_unit(
    manifest: &Manifest,
    entries: &Entries,
    item: &OrgItem,
    used: &mut HashSet<String>,
    summary: &mut ImportSummary,
) -> Option<Planned> {
    let id = item.resource.as_deref()?;
    let Some(resource) = manifest.resources.get(id) else {
        summary.push_skipped(
            ImportWarningCode::UnresolvedReference,
            &item.title,
            "names a resource the manifest does not have",
        );
        return None;
    };
    used.insert(id.to_owned());
    let kind = resource.kind.to_ascii_lowercase();
    let first_xml = || {
        resource
            .files
            .iter()
            .find(|f| f.to_ascii_lowercase().ends_with(".xml"))
    };
    let source = if kind == "webcontent" {
        let href = resource.href.as_ref().or_else(|| resource.files.first())?;
        let entry = entries.find(href);
        let page = href.to_ascii_lowercase().ends_with(".html")
            || href.to_ascii_lowercase().ends_with(".htm");
        entry.map(|e| {
            if page {
                Source::Page(e)
            } else {
                Source::File(e)
            }
        })
    } else if kind.starts_with("imsqti") || kind.contains("assessment") {
        first_xml().and_then(|f| entries.find(f)).map(Source::Quiz)
    } else if kind.starts_with("imswl") || kind.starts_with("imsdt") {
        first_xml()
            .and_then(|f| entries.find(f))
            .map(Source::LinkOrTopic)
    } else {
        summary.push_skipped(
            ImportWarningCode::UnsupportedEntrySkipped,
            &item.title,
            format!("a resource of kind {} is not imported", resource.kind),
        );
        return None;
    };
    let Some(source) = source else {
        summary.push_skipped(
            ImportWarningCode::MissingLocalAsset,
            &item.title,
            "its file is not in the cartridge",
        );
        return None;
    };
    Some(Planned::Unit {
        title: clip(&item.title),
        source,
        in_chapter: false,
        attachments: dependency_files(manifest, entries, id, used),
    })
}

/// The files of the resource `id` and of those it depends on, followed breadth first with
/// each resource visited once (a dependency may name its dependent back) and at most
/// [`MAX_DEPENDENCIES`] of them: no page or XML, which the unit reads itself. The unit
/// attaches only those its body does not show already.
fn dependency_files(
    manifest: &Manifest,
    entries: &Entries,
    id: &str,
    used: &mut HashSet<String>,
) -> Vec<usize> {
    let mut seen: HashSet<&str> = HashSet::from([id]);
    let mut queue: VecDeque<&str> = VecDeque::from([id]);
    let mut files = BTreeSet::new();
    while let Some(next) = queue.pop_front() {
        let Some(resource) = manifest.resources.get(next) else {
            continue;
        };
        if next != id {
            used.insert(next.to_owned());
        }
        files.extend(resource.files.iter().filter_map(|f| entries.find(f)));
        for dependency in &resource.dependencies {
            if seen.len() < MAX_DEPENDENCIES && seen.insert(dependency.as_str()) {
                queue.push_back(dependency.as_str());
            }
        }
    }
    files
        .into_iter()
        .filter(|&e| !is_page_or_xml(&entries.list[e].path))
        .collect()
}

fn is_page_or_xml(path: &str) -> bool {
    std::path::Path::new(path)
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            ["html", "htm", "xml"]
                .iter()
                .any(|e| ext.eq_ignore_ascii_case(e))
        })
}

/// The files of the cartridge's own resources no unit shows.
fn course_files(manifest: &Manifest, entries: &Entries, used: &HashSet<String>) -> Vec<usize> {
    let mut ids: Vec<&String> = manifest
        .resources
        .keys()
        .filter(|id| !used.contains(*id))
        .collect();
    ids.sort();
    let mut files = BTreeSet::new();
    for id in ids {
        let resource = &manifest.resources[id];
        if !resource.kind.eq_ignore_ascii_case("webcontent") {
            continue;
        }
        // A page is no file of the course, and takes none of their room.
        files.extend(
            resource
                .files
                .iter()
                .filter_map(|f| entries.find(f))
                .filter(|&e| !is_page_or_xml(&entries.list[e].path)),
        );
        if files.len() >= MAX_COURSE_FILES {
            break;
        }
    }
    files.into_iter().take(MAX_COURSE_FILES).collect()
}
