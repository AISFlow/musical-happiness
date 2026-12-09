//! Bear and Apple Notes. Bear backs its notes up as `TextBundles` (`.bear2bk`, or one note
//! as `.textpack`/`.textbundle`): a `text.md` with its `assets/` and an `info.json` of
//! dates and flags. Bear's Markdown export, and the exports of Apple Notes, are folders
//! of `.md`, `.html` or `.txt` notes beside their attachments, in a `.zip`.
//!
//! A note's `#tags`, `#nested/tags` and `#multi word tags#` stay in its text and are
//! listed at the top of its page; the folders of an export become pages; a note in the
//! trash is left out and an archived one is put under its own page.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use fvoci_model::new_id;
use serde::{Deserialize, Deserializer};

use super::super::bundle::{BundleEntry, SafeBundle, check_json_safety};
use super::super::summary::{BundleLimits, ImportFormat, ImportWarningCode};
use super::google_keep::has_extension;
use super::html::note_markdown;
use super::markdown_text::plain_text;
use super::pages::page_title;
use super::{Exported, Note, note_text, off_runtime};
use crate::error::AppError;

/// The folder of the notes archived in Bear.
const ARCHIVED: &str = "보관됨 / Archived";
/// The longest the HTML of one note is read for.
const MOST_NOTE_TIME: Duration = Duration::from_secs(10);
/// The most tags of a note listed at the top of its page.
const MOST_TAGS: usize = 64;
/// The longest a tag is.
const MOST_TAG_CHARS: usize = 128;

/// What kind of note an entry is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// The `text.md` of a `TextBundle`, its title on its first line.
    Bundle,
    Markdown,
    Html,
    Text,
}

/// Reads the notes of a Bear backup or a Bear or Apple Notes export in `bundle`.
pub(super) async fn read_notes(
    bundle: &SafeBundle,
    format: ImportFormat,
    limits: &BundleLimits,
    deadline: Instant,
) -> Result<Exported, AppError> {
    let mut exported = Exported::new(format);
    let mut notes: Vec<(&BundleEntry, Kind)> = Vec::new();
    // A TextPack unpacked at the top of the bundle: its `assets/` are files its note shows.
    let pack_at_top = bundle
        .entries()
        .iter()
        .any(|entry| !entry.path.contains('/') && note_kind(&entry.path) == Some(Kind::Bundle));
    for entry in bundle.entries() {
        let pack_asset = pack_at_top && entry.path.starts_with("assets/");
        match note_kind(&entry.path).filter(|_| !pack_asset) {
            Some(kind) => notes.push((entry, kind)),
            None => exported.assets.offer(entry),
        }
    }
    let root = common_root(notes.iter().map(|(entry, _)| entry.path.as_str()));
    let infos: HashMap<&str, &BundleEntry> = bundle
        .entries()
        .iter()
        .filter(|entry| entry.path.rsplit('/').next() == Some("info.json"))
        .map(|entry| (entry.path.as_str(), entry))
        .collect();
    for (entry, kind) in notes {
        let limit = limits.max_text_entry_bytes;
        let Some(text) = note_text(bundle, entry, limit, deadline, &mut exported.summary).await?
        else {
            // Passed over as a note, it may still be a file a note shows.
            exported.assets.offer(entry);
            continue;
        };
        let mut info = None;
        if kind == Kind::Bundle {
            let dir = entry.path.rsplit_once('/').map_or("", |(dir, _)| dir);
            let info_path = if dir.is_empty() {
                "info.json".to_owned()
            } else {
                format!("{dir}/info.json")
            };
            if let Some(&found) = infos.get(info_path.as_str()) {
                let most = limits.max_text_entry_bytes.min(1024 * 1024);
                let summary = &mut exported.summary;
                let read = note_text(bundle, found, most, deadline, summary).await?;
                info = read.map(|read| (found.path.clone(), read));
            }
        }
        let (entry, root, depth) = (entry.clone(), root.clone(), limits.max_json_nesting_depth);
        exported = off_runtime(limits, deadline, move || {
            let bear = match info {
                Some((path, text)) => bundle_info(&path, &text, depth, &mut exported),
                None => BearInfo::default(),
            };
            add_note(&mut exported, &entry, kind, &text, &bear, &root, deadline)?;
            Ok(exported)
        })
        .await?;
    }
    if exported.notes.is_empty() {
        return Err(AppError::bad_request(
            "the file holds no notes (TextBundles, or .md, .html or .txt files)",
        ));
    }
    Ok(exported)
}

fn note_kind(path: &str) -> Option<Kind> {
    let name = path.rsplit('/').next().unwrap_or(path);
    let in_bundle = path
        .split('/')
        .rev()
        .nth(1)
        .is_some_and(|dir| has_extension(dir, "textbundle") || has_extension(dir, "textpack"))
        || !path.contains('/') && name.starts_with("text.");
    if in_bundle
        && (name.eq_ignore_ascii_case("text.md")
            || name.eq_ignore_ascii_case("text.markdown")
            || name.eq_ignore_ascii_case("text.txt"))
    {
        return Some(Kind::Bundle);
    }
    if path.contains(".textbundle/") || path.contains(".textpack/") {
        return None;
    }
    if has_extension(name, "md") || has_extension(name, "markdown") {
        Some(Kind::Markdown)
    } else if has_extension(name, "html") || has_extension(name, "htm") {
        Some(Kind::Html)
    } else if has_extension(name, "txt") {
        Some(Kind::Text)
    } else {
        None
    }
}

/// What is read of a `TextBundle`'s `info.json`: Bear's part of it, if it has one.
#[derive(Debug, Default, Deserialize)]
struct BundleInfo {
    #[serde(default, rename = "net.shinyfrog.bear")]
    bear: BearInfo,
}

/// Bear's flags and dates of a note (RFC 3339).
#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct BearInfo {
    #[serde(deserialize_with = "flag")]
    trashed: bool,
    #[serde(deserialize_with = "flag")]
    archived: bool,
    #[serde(deserialize_with = "flag")]
    pinned: bool,
    creation_date: Option<String>,
    modification_date: Option<String>,
}

/// A flag as Bear writes it: a boolean, or a number that is 0 or not.
#[derive(Deserialize)]
#[serde(untagged)]
enum FlagValue {
    Bool(bool),
    Number(i64),
    Other(serde::de::IgnoredAny),
}

fn flag<'de, D: Deserializer<'de>>(input: D) -> Result<bool, D::Error> {
    Ok(match FlagValue::deserialize(input)? {
        FlagValue::Bool(set) => set,
        FlagValue::Number(number) => number != 0,
        FlagValue::Other(_) => false,
    })
}

/// Bear's part of the `info.json` at `path` of a `TextBundle`, `text`, nesting at most
/// `depth` deep. One that is unsafe or not of the shape Bear writes is told in the
/// summary, and its note is imported without its flags and dates.
fn bundle_info(path: &str, text: &str, depth: usize, exported: &mut Exported) -> BearInfo {
    let info = check_json_safety(text.as_bytes(), depth)
        .map_err(|error| error.to_string())
        .and_then(|()| serde_json::from_str::<BundleInfo>(text).map_err(|error| error.to_string()));
    info.unwrap_or_else(|error| {
        let reason = format!(
            "not an info.json Bear writes ({error}): its note is imported without its dates and flags"
        );
        exported
            .summary
            .push_warning(ImportWarningCode::UnsupportedEntrySkipped, path, reason);
        BundleInfo::default()
    })
    .bear
}

fn add_note(
    exported: &mut Exported,
    entry: &BundleEntry,
    kind: Kind,
    text: &str,
    bear: &BearInfo,
    root: &str,
    deadline: Instant,
) -> Result<(), AppError> {
    let path = entry.path.as_str();
    let dir = path.rsplit_once('/').map_or("", |(dir, _)| dir);
    let (title, markdown) = match kind {
        Kind::Html => {
            let time = deadline
                .saturating_duration_since(Instant::now())
                .min(MOST_NOTE_TIME);
            let html = note_markdown(text, time, &mut |_| None);
            if html.cut {
                let reason = "only the first part of the note's text is imported";
                exported
                    .summary
                    .push_warning(ImportWarningCode::ContentTruncated, path, reason);
            }
            if html.inline_images > 0 {
                let reason = "images written into the note's HTML (data:) are not imported";
                exported
                    .summary
                    .push_warning(ImportWarningCode::MarkdownDegraded, path, reason);
            }
            (html.title, html.markdown)
        }
        Kind::Text => (None, plain_text(text)),
        Kind::Bundle | Kind::Markdown => {
            let (front, body) = split_front_matter(text);
            let (heading, rest) = first_heading(body);
            (front.or(heading), rest.to_owned())
        }
    };
    let title = page_title(&title.unwrap_or_else(|| file_title(path, kind)));
    if bear.trashed {
        let reason = "the note is in Bear's trash";
        exported
            .summary
            .push_skipped(ImportWarningCode::ClosedItemSkipped, &title, reason);
        return Ok(());
    }
    let mut folders = if kind == Kind::Bundle {
        Vec::new()
    } else {
        folders_of(dir, root)
    };
    if bear.archived {
        folders.insert(0, ARCHIVED.to_owned());
    }
    let tags = if kind == Kind::Html {
        Vec::new()
    } else {
        hashtags(&markdown)
    };
    exported.push(Note {
        id: new_id(),
        title,
        markdown,
        base_dir: dir.to_owned(),
        path: Some(path.to_owned()),
        folders,
        created: bear.creation_date.as_deref().and_then(date),
        updated: bear.modification_date.as_deref().and_then(date),
        tags,
        icon: bear.pinned.then_some("📌"),
        ..Note::default()
    })
}

/// The folders of a note at `dir`, below the folder every note of the export is in.
fn folders_of(dir: &str, root: &str) -> Vec<String> {
    let below = dir
        .strip_prefix(root)
        .unwrap_or(dir)
        .trim_start_matches('/');
    below
        .split('/')
        .filter(|part| !part.is_empty())
        .map(page_title)
        .collect()
}

/// The folder every path of `paths` is in, if they share one.
pub(super) fn common_root<'a>(mut paths: impl Iterator<Item = &'a str>) -> String {
    let Some(first) = paths.next() else {
        return String::new();
    };
    let mut root = first.rsplit_once('/').map_or("", |(dir, _)| dir).to_owned();
    for path in paths {
        while !root.is_empty() && !path.starts_with(&format!("{root}/")) {
            root = root.rsplit_once('/').map_or("", |(dir, _)| dir).to_owned();
        }
    }
    root
}

/// The title a note's file gives: its name, or its bundle's, without the extension.
fn file_title(path: &str, kind: Kind) -> String {
    let mut parts = path.rsplit('/');
    let name = parts.next().unwrap_or(path);
    let name = if kind == Kind::Bundle {
        parts.next().unwrap_or(name)
    } else {
        name
    };
    name.rsplit_once('.')
        .map_or(name, |(stem, _)| stem)
        .to_owned()
}

/// A YAML front matter's `title`, and the text after the front matter. One is opened and
/// closed by a line of its own (`---`, or `...` to close it), and each of its lines is a
/// `key:`, what goes on from one (indented, or a list's `- `), a comment or blank: a note
/// that opens otherwise (a rule, then its text) is its own text, kept whole.
pub(super) fn split_front_matter(text: &str) -> (Option<String>, &str) {
    let Some(rest) = text
        .strip_prefix("---\n")
        .or_else(|| text.strip_prefix("---\r\n"))
    else {
        return (None, text);
    };
    let mut keyed = false;
    let mut at = 0;
    for line in rest.split_inclusive('\n') {
        let bare = line.trim_end_matches(['\r', '\n']);
        if bare == "---" || bare == "..." {
            if !keyed {
                break;
            }
            let body = rest[at + line.len()..].trim_start_matches(['\r', '\n']);
            let title = rest[..at].lines().find_map(|line| {
                let value = line
                    .strip_prefix("title:")?
                    .trim()
                    .trim_matches(['"', '\'']);
                (!value.is_empty()).then(|| value.to_owned())
            });
            return (title, body);
        }
        let fits = if bare.trim().is_empty() || bare.starts_with('#') {
            true
        } else if bare.starts_with([' ', '\t', '-']) {
            keyed
        } else {
            keyed = bare.contains(':');
            keyed
        };
        if !fits {
            break;
        }
        at += line.len();
    }
    (None, text)
}

/// The text of a note's first line if it is a heading, and the text after it.
fn first_heading(text: &str) -> (Option<String>, &str) {
    let trimmed = text.trim_start_matches(['\r', '\n']);
    let (line, rest) = trimmed.split_once('\n').unwrap_or((trimmed, ""));
    let heading = line.trim_start_matches('#');
    if line.starts_with('#') && heading.starts_with(' ') && line.len() - heading.len() <= 6 {
        let heading = heading.trim().trim_end_matches('#').trim();
        if !heading.is_empty() {
            return (
                Some(heading.to_owned()),
                rest.trim_start_matches(['\r', '\n']),
            );
        }
    }
    (None, text)
}

/// The tags of Bear's Markdown: `#tag`, `#nested/tag` and `#multi word tag#`, outside
/// code. A `#` after a letter, or before a space (a heading), is no tag.
pub(super) fn hashtags(markdown: &str) -> Vec<String> {
    let mut tags: Vec<String> = Vec::new();
    let mut fenced = false;
    for line in markdown.lines() {
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
            continue;
        }
        if fenced {
            continue;
        }
        let chars: Vec<char> = line.chars().collect();
        let mut at = 0;
        while at < chars.len() && tags.len() < MOST_TAGS {
            let before_ok = at == 0 || chars[at - 1].is_whitespace();
            if chars[at] != '#' || !before_ok {
                at += 1;
                continue;
            }
            let (tag, next) = read_tag(&chars, at + 1);
            if !tag.is_empty() && !tags.contains(&tag) {
                tags.push(tag);
            }
            at = next.max(at + 1);
        }
    }
    tags
}

/// The tag that starts at `start` of `chars`, and where it ends.
fn read_tag(chars: &[char], start: usize) -> (String, usize) {
    let stops = |c: char| c.is_whitespace() || matches!(c, '#' | ',' | ';' | ')' | ']' | '`');
    // `#multi word tag#`: a closing `#` on the same line, after a letter.
    if let Some(close) = chars[start..].iter().position(|&c| c == '#')
        && close > 0
        && !chars[start].is_whitespace()
        && !chars[start + close - 1].is_whitespace()
        && chars[start..start + close]
            .iter()
            .any(|c| c.is_whitespace())
    {
        let tag: String = chars[start..start + close].iter().collect();
        return (tidy_tag(&tag), start + close + 1);
    }
    let end = chars[start..]
        .iter()
        .position(|&c| stops(c))
        .map_or(chars.len(), |len| start + len);
    let tag: String = chars[start..end].iter().collect();
    let tag = tag.trim_end_matches(['.', ':', '!', '?', '/']);
    if tag.chars().all(|c| c.is_ascii_digit()) {
        return (String::new(), end);
    }
    (tidy_tag(tag), end)
}

fn tidy_tag(tag: &str) -> String {
    let tag = tag.trim();
    if tag.chars().any(char::is_control) {
        return String::new();
    }
    tag.chars().take(MOST_TAG_CHARS).collect()
}

/// A date of Bear's `info.json` (RFC 3339) in milliseconds; none if it is not one.
fn date(text: &str) -> Option<i64> {
    let stamp: jiff::Timestamp = text.trim().parse().ok()?;
    Some(stamp.as_millisecond()).filter(|ms| *ms > 0)
}
