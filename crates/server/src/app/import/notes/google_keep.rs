//! Google Keep as Google Takeout exports it: a `.json` for each note (`Takeout/Keep/`),
//! beside the files attached to it. A note's title, text and checklist, its labels, its
//! links, whether it is pinned or archived, and when it was made and changed are kept;
//! a note in the trash is left out.

use std::fmt;
use std::marker::PhantomData;
use std::time::Instant;

use fvoci_model::{BODY_MAX_BYTES, new_id};
use serde::de::{IgnoredAny, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer};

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
/// The most items of a checklist kept.
const MOST_ITEMS: usize = 10_000;
/// The most labels of a note kept, as Bear's tags are.
const MOST_LABELS: usize = 64;
/// The most files a note shows, and the most links it lists.
const MOST_ATTACHMENTS: usize = 1_000;
const MOST_LINKS: usize = 1_000;
/// The most bytes of Markdown a note is written to: a body holds at most
/// [`BODY_MAX_BYTES`].
const MOST_NOTE_BYTES: usize = 2 * BODY_MAX_BYTES;

/// A note as Keep writes it. Every field may be missing.
#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct KeepNote {
    title: String,
    text_content: Option<String>,
    list_content: Option<Kept<ListItem, MOST_ITEMS>>,
    labels: Kept<Label, MOST_LABELS>,
    attachments: Kept<Attachment, MOST_ATTACHMENTS>,
    annotations: Kept<Annotation, MOST_LINKS>,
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

    /// How many items, labels, files and links the note lists past what is kept of them.
    fn left_out(&self) -> usize {
        let items = self.list_content.as_ref().map_or(0, |items| items.left_out);
        items + self.labels.left_out + self.attachments.left_out + self.annotations.left_out
    }
}

/// The first `MOST` of a list, and how many more it has: they are read past, not kept.
#[derive(Debug)]
struct Kept<T, const MOST: usize> {
    items: Vec<T>,
    left_out: usize,
}

impl<T, const MOST: usize> Default for Kept<T, MOST> {
    fn default() -> Self {
        Self {
            items: Vec::new(),
            left_out: 0,
        }
    }
}

impl<'de, T: Deserialize<'de>, const MOST: usize> Deserialize<'de> for Kept<T, MOST> {
    fn deserialize<D: Deserializer<'de>>(json: D) -> Result<Self, D::Error> {
        json.deserialize_seq(KeptVisitor(PhantomData))
    }
}

struct KeptVisitor<T, const MOST: usize>(PhantomData<T>);

impl<'de, T: Deserialize<'de>, const MOST: usize> Visitor<'de> for KeptVisitor<T, MOST> {
    type Value = Kept<T, MOST>;

    fn expecting(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str("a list")
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut list: A) -> Result<Self::Value, A::Error> {
        let mut kept = Kept::default();
        while kept.items.len() < MOST {
            match list.next_element()? {
                Some(item) => kept.items.push(item),
                None => return Ok(kept),
            }
        }
        while list.next_element::<IgnoredAny>()?.is_some() {
            kept.left_out += 1;
        }
        Ok(kept)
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
            read_note(&mut exported, &path, &text, depth)?;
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
/// file that is not one is passed over, and said so.
///
/// # Errors
///
/// 413 once the notes of the export hold more than an import may.
pub(super) fn read_note(
    exported: &mut Exported,
    path: &str,
    text: &str,
    depth: usize,
) -> Result<(), AppError> {
    let note = check_json_safety(text.as_bytes(), depth)
        .map_err(|error| error.to_string())
        .and_then(|()| serde_json::from_str::<KeepNote>(text).map_err(|error| error.to_string()));
    let reason = match note {
        Ok(note) if note.is_note() => return add_note(exported, path, &note),
        Ok(_) => "not a note of Google Keep: it has no text, list or time of one".to_owned(),
        Err(error) => format!("not a note of Google Keep ({error})"),
    };
    exported
        .summary
        .push_skipped(ImportWarningCode::UnsupportedEntrySkipped, path, reason);
    Ok(())
}

/// Adds `note`, read from `path`: a note in the trash is passed over, and said so.
fn add_note(exported: &mut Exported, path: &str, note: &KeepNote) -> Result<(), AppError> {
    let title = keep_title(note, path);
    if note.is_trashed {
        let reason = "the note is in Keep's trash";
        exported
            .summary
            .push_skipped(ImportWarningCode::ClosedItemSkipped, &title, reason);
        return Ok(());
    }
    let base_dir = path.rsplit_once('/').map_or("", |(dir, _)| dir).to_owned();
    let written = note_markdown(exported, &base_dir, note);
    if written.cut {
        let most = MOST_NOTE_BYTES / (1024 * 1024);
        let reason = format!("only the first {most} MiB of the note's Markdown are imported");
        exported
            .summary
            .push_warning(ImportWarningCode::ContentTruncated, &title, reason);
    }
    let left_out = note.left_out();
    if left_out > 0 {
        let reason = format!(
            "{left_out} of the note's checklist items, labels, files and links are left out: \
             a note keeps {MOST_ITEMS} items, {MOST_LABELS} labels, {MOST_ATTACHMENTS} files \
             and {MOST_LINKS} links"
        );
        exported
            .summary
            .push_warning(ImportWarningCode::ContentTruncated, &title, reason);
    }
    let created = note.created_timestamp_usec.map(|usec| usec / 1_000);
    let updated = note.user_edited_timestamp_usec.map(|usec| usec / 1_000);
    exported.push(Note {
        id: new_id(),
        title,
        markdown: written.out,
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
            .items
            .iter()
            .map(|label| label.name.trim().to_owned())
            .filter(|name| !name.is_empty())
            .collect(),
        icon: note.is_pinned.then_some("📌"),
        ..Note::default()
    })
}

/// The Markdown of a note, written to at most a number of bytes: what does not fit is
/// left out with all that follows it.
#[derive(Debug)]
struct Written {
    out: String,
    room: usize,
    cut: bool,
}

impl Written {
    /// Writes `text`, after `between` where anything was written before it; nothing once a
    /// part did not fit.
    fn push(&mut self, between: &str, text: &str) {
        let between = if self.out.is_empty() { "" } else { between };
        let bytes = between.len() + text.len();
        if self.cut || bytes > self.room {
            self.cut = true;
            return;
        }
        self.room -= bytes;
        self.out.push_str(between);
        self.out.push_str(text);
    }
}

/// The Markdown of `note`, its files read against `base_dir`: its text, its checklist, its
/// links and its files, to at most [`MOST_NOTE_BYTES`].
fn note_markdown(exported: &Exported, base_dir: &str, note: &KeepNote) -> Written {
    let mut written = Written {
        out: String::new(),
        room: MOST_NOTE_BYTES,
        cut: false,
    };
    if let Some(text) = note.text_content.as_deref().map(plain_text) {
        // As many of the text's paragraphs as fit.
        let mut fits = &text[..text.floor_char_boundary(written.room)];
        if fits.len() < text.len() {
            fits = fits.rfind("\n\n").map_or(fits, |end| &fits[..end]);
        }
        written.push("", fits);
        written.cut |= fits.len() < text.len();
    }
    let items = note
        .list_content
        .as_ref()
        .map_or(&[][..], |items| &items.items);
    let mut between = "\n\n";
    for item in items.iter().filter(|item| !item.text.trim().is_empty()) {
        let mark = if item.is_checked { "- [x] " } else { "- [ ] " };
        written.push(
            between,
            &format!("{mark}{}", escaped(&one_line(&item.text))),
        );
        between = "\n";
    }
    let mut between = "\n\n";
    for link in &note.annotations.items {
        let url = link.url.trim();
        if !is_allowed_href(url) {
            continue;
        }
        let label = Some(link.title.trim()).filter(|title| !title.is_empty());
        let label = escaped(&one_line(label.unwrap_or(url)));
        let dest = destination(url, Destination::Address);
        written.push(between, &format!("* 🔗 [{label}]({dest})"));
        between = "\n";
    }
    for attachment in &note.attachments.items {
        written.push("\n\n", &attachment_markdown(exported, base_dir, attachment));
    }
    written
}

/// An attached file as an image or a link to it.
fn attachment_markdown(exported: &Exported, base_dir: &str, attachment: &Attachment) -> String {
    let found = attachment_path(exported, base_dir, &attachment.file_path);
    let name = found.rsplit('/').next().unwrap_or(&found);
    let shown = escaped(name);
    let relative = found
        .strip_prefix(base_dir)
        .and_then(|rest| rest.strip_prefix('/'))
        .unwrap_or(&found);
    let dest = destination(relative, Destination::Path);
    if attachment.mimetype.starts_with("image/") || is_image_path(&found) {
        format!("![{shown}]({dest})")
    } else {
        format!("[📎 {shown}]({dest})")
    }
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
                    .items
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
