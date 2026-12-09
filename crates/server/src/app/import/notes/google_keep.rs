//! Google Keep as Google Takeout exports it: a `.json` for each note (`Takeout/Keep/`),
//! beside the files attached to it. A note's title, text and checklist, its labels, its
//! links, whether it is pinned or archived, and when it was made and changed are kept;
//! a note in the trash is left out.

use std::time::Instant;

use fvoci_model::new_id;
use serde::Deserialize;

use super::super::bundle::{BundleEntry, SafeBundle, check_json_safety};
use super::super::markdown::is_allowed_href;
use super::super::summary::{BundleLimits, ImportFormat, ImportWarningCode};
use super::markdown_text::{Destination, destination, escaped, plain_text};
use super::pages::page_title;
use super::resolve::is_image_path;
use super::{Exported, Note, note_text, off_runtime};
use crate::error::AppError;

/// The folder of the notes archived in Keep.
const ARCHIVED: &str = "보관됨 / Archived";
/// The most characters of a note's text that title it when it has no title.
const TITLE_FROM_TEXT_CHARS: usize = 60;

/// A note as Keep writes it. Every field may be missing.
#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct KeepNote {
    title: String,
    text_content: Option<String>,
    list_content: Option<Vec<ListItem>>,
    labels: Vec<Label>,
    attachments: Vec<Attachment>,
    annotations: Vec<Annotation>,
    is_pinned: bool,
    is_archived: bool,
    is_trashed: bool,
    created_timestamp_usec: Option<i64>,
    user_edited_timestamp_usec: Option<i64>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct ListItem {
    text: String,
    is_checked: bool,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Label {
    name: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Attachment {
    file_path: String,
    mimetype: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Annotation {
    title: String,
    url: String,
}

impl KeepNote {
    /// Whether the JSON is a note of Keep, not another file of the Takeout.
    fn is_note(&self) -> bool {
        self.text_content.is_some()
            || self.list_content.is_some()
            || self.user_edited_timestamp_usec.is_some()
    }
}

/// Reads the notes of a Keep Takeout in `bundle`.
pub(super) async fn read_keep(
    bundle: &SafeBundle,
    limits: &BundleLimits,
    deadline: Instant,
) -> Result<Exported, AppError> {
    let mut exported = Exported::new(ImportFormat::Keep);
    // A Takeout holds other products' files beside Keep's: only Keep's are read as notes.
    let keeps = bundle.entries().iter().any(|entry| in_keep(&entry.path));
    let mut notes: Vec<&BundleEntry> = Vec::new();
    for entry in bundle.entries() {
        if has_extension(&entry.path, "json") && (!keeps || in_keep(&entry.path)) {
            notes.push(entry);
        } else {
            exported.assets.offer(entry);
        }
    }
    for entry in notes {
        let limit = limits.max_text_entry_bytes;
        let Some(text) = note_text(bundle, entry, limit, deadline, &mut exported.summary).await?
        else {
            continue;
        };
        let (path, depth) = (entry.path.clone(), limits.max_json_nesting_depth);
        exported = off_runtime(limits, deadline, move || {
            read_note(&mut exported, &path, &text, depth);
            Ok(exported)
        })
        .await?;
    }
    if exported.notes.is_empty() {
        return Err(AppError::bad_request(
            "the file holds no notes of Google Keep (Takeout/Keep/*.json)",
        ));
    }
    Ok(exported)
}

/// Whether `path` is in a folder named `Keep`, where a Takeout puts Keep's notes.
fn in_keep(path: &str) -> bool {
    path.rsplit('/').skip(1).any(|folder| folder == "Keep")
}

/// Reads the JSON `text` at `path`, nesting at most `depth` deep, as a note of Keep: a
/// file that is not one is passed over, said so where it is no JSON of a note.
fn read_note(exported: &mut Exported, path: &str, text: &str, depth: usize) {
    let note = check_json_safety(text.as_bytes(), depth)
        .map_err(|error| error.to_string())
        .and_then(|()| serde_json::from_str::<KeepNote>(text).map_err(|error| error.to_string()));
    match note {
        Ok(note) if note.is_note() => add_note(exported, path, &note),
        Ok(_) => {}
        Err(error) => {
            let reason = format!("not a note of Google Keep ({error})");
            exported
                .summary
                .push_skipped(ImportWarningCode::UnsupportedEntrySkipped, path, reason);
        }
    }
}

fn add_note(exported: &mut Exported, path: &str, note: &KeepNote) {
    let title = keep_title(note, path);
    if note.is_trashed {
        let reason = "the note is in Keep's trash";
        exported
            .summary
            .push_skipped(ImportWarningCode::ClosedItemSkipped, &title, reason);
        return;
    }
    let base_dir = path.rsplit_once('/').map_or("", |(dir, _)| dir).to_owned();
    let mut parts: Vec<String> = Vec::new();
    if let Some(text) = note.text_content.as_deref().map(plain_text)
        && !text.is_empty()
    {
        parts.push(text);
    }
    if let Some(items) = &note.list_content {
        let lines: Vec<String> = items
            .iter()
            .filter(|item| !item.text.trim().is_empty())
            .map(|item| {
                let mark = if item.is_checked { "- [x] " } else { "- [ ] " };
                format!("{mark}{}", escaped(&one_line(&item.text)))
            })
            .collect();
        if !lines.is_empty() {
            parts.push(lines.join("\n"));
        }
    }
    let links: Vec<String> = note
        .annotations
        .iter()
        .filter(|link| is_allowed_href(link.url.trim()))
        .map(|link| {
            let url = link.url.trim();
            let label = if link.title.trim().is_empty() {
                url
            } else {
                link.title.trim()
            };
            format!(
                "* 🔗 [{}]({})",
                escaped(&one_line(label)),
                destination(url, Destination::Address)
            )
        })
        .collect();
    if !links.is_empty() {
        parts.push(links.join("\n"));
    }
    for attachment in &note.attachments {
        let found = attachment_path(exported, &base_dir, &attachment.file_path);
        let name = found.rsplit('/').next().unwrap_or(&found);
        let shown = escaped(name);
        let relative = found
            .strip_prefix(base_dir.as_str())
            .and_then(|rest| rest.strip_prefix('/'))
            .unwrap_or(&found);
        let dest = destination(relative, Destination::Path);
        let image = attachment.mimetype.starts_with("image/") || is_image_path(&found);
        parts.push(if image {
            format!("![{shown}]({dest})")
        } else {
            format!("[📎 {shown}]({dest})")
        });
    }
    let created = note.created_timestamp_usec.map(|usec| usec / 1_000);
    let updated = note.user_edited_timestamp_usec.map(|usec| usec / 1_000);
    exported.notes.push(Note {
        id: new_id(),
        title,
        markdown: parts.join("\n\n"),
        base_dir,
        path: Some(path.to_owned()),
        folders: if note.is_archived {
            vec![ARCHIVED.to_owned()]
        } else {
            Vec::new()
        },
        created: created.filter(|ms| *ms > 0),
        updated: updated.filter(|ms| *ms > 0),
        tags: note
            .labels
            .iter()
            .map(|label| label.name.trim().to_owned())
            .filter(|name| !name.is_empty())
            .collect(),
        icon: note.is_pinned.then_some("📌"),
        ..Note::default()
    });
}

/// The path of an attached file in the bundle. Takeout names some images `.jpeg` in
/// the note and `.jpg` beside it, or the other way round.
fn attachment_path(exported: &Exported, base_dir: &str, file_path: &str) -> String {
    let file_path = file_path.trim().trim_start_matches("./");
    let joined = if base_dir.is_empty() {
        file_path.to_owned()
    } else {
        format!("{base_dir}/{file_path}")
    };
    if exported.assets.entry(&joined).is_some() {
        return joined;
    }
    let swapped = if let Some(stem) = joined.strip_suffix(".jpeg") {
        format!("{stem}.jpg")
    } else if let Some(stem) = joined.strip_suffix(".jpg") {
        format!("{stem}.jpeg")
    } else {
        return joined;
    };
    if exported.assets.entry(&swapped).is_some() {
        swapped
    } else {
        joined
    }
}

/// The title of a note: its own, else the start of its text, else its file's name.
fn keep_title(note: &KeepNote, path: &str) -> String {
    if !note.title.trim().is_empty() {
        return page_title(&note.title);
    }
    let first_text = note
        .text_content
        .as_deref()
        .and_then(|text| text.lines().find(|line| !line.trim().is_empty()))
        .or_else(|| {
            note.list_content.as_ref().and_then(|items| {
                items
                    .iter()
                    .map(|item| item.text.as_str())
                    .find(|t| !t.trim().is_empty())
            })
        });
    if let Some(text) = first_text {
        let cut: String = text.trim().chars().take(TITLE_FROM_TEXT_CHARS).collect();
        return page_title(&cut);
    }
    let name = path.rsplit('/').next().unwrap_or(path);
    page_title(name.strip_suffix(".json").unwrap_or(name))
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub(super) fn has_extension(path: &str, extension: &str) -> bool {
    path.rsplit_once('.')
        .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case(extension))
}
