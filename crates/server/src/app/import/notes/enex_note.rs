//! A note of an `.enex` once its element has been read: its ENML written as Markdown,
//! each `<en-media hash>` shown as the attachment of that MD5, the attachments no media
//! names listed at its end, and the dates, tags and source of the note kept.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::time::{Duration, Instant};

use fvoci_model::{CleanFilename, new_id};
use jiff::civil::DateTime;
use jiff::tz::TimeZone;
use md5::{Digest as _, Md5};

use super::super::markdown::is_allowed_href;
use super::super::staged::{FileSource, StagedFile};
use super::super::summary::ImportWarningCode;
use super::enex_data::Base64Span;
use super::evernote_enex::hex;
use super::html::{MediaRef, note_markdown};
use super::markdown_text::{Destination, destination, escaped};
use super::pages::page_title;
use super::resolve::Shown;
use super::{Exported, Note};
use crate::app::files::stored_extension;
use crate::error::AppError;

/// The longest the HTML of one note is read for.
const MOST_NOTE_TIME: Duration = Duration::from_secs(10);
/// The most tags of a note kept, as many as Evernote itself puts on one.
pub(super) const MOST_TAGS: usize = 100;

/// The fields of a `<note>` as they were read.
#[derive(Debug, Default)]
pub(super) struct NoteParts {
    pub(super) title: String,
    pub(super) created: String,
    pub(super) updated: String,
    /// Its tags, at most [`MOST_TAGS`], and how many more it had.
    pub(super) tags: Vec<String>,
    pub(super) tags_left_out: usize,
    pub(super) source_url: String,
    /// The ENML (`<en-note>`), and whether it was cut at the bound of a text.
    pub(super) content: String,
    pub(super) content_cut: bool,
    pub(super) resources: Vec<Resource>,
}

impl NoteParts {
    /// Begins a tag of the note: false past [`MOST_TAGS`], where the tag is only counted.
    pub(super) fn begin_tag(&mut self) -> bool {
        if self.tags.len() >= MOST_TAGS {
            self.tags_left_out = self.tags_left_out.saturating_add(1);
            return false;
        }
        self.tags.push(String::new());
        true
    }
}

/// A `<resource>` of a note: an attachment.
#[derive(Debug, Default)]
pub(super) struct Resource {
    pub(super) mime: String,
    pub(super) file_name: String,
    /// The MD5 of its bytes, in hexadecimal, as `<en-media hash>` names it.
    pub(super) hash: String,
    /// Where its base64 is, unless it was empty or past the bound of a file.
    pub(super) span: Option<Base64Span>,
    pub(super) decoded_bytes: u64,
}

/// An attachment of the note being made.
struct Attached {
    placeholder: String,
    name: String,
    shown: Shown,
    used: bool,
}

/// Makes the note of `parts` and adds it, and its attachments, to `exported`.
///
/// # Errors
///
/// 400 if its ENML declares entities of its own.
pub(super) fn add_note(
    exported: &mut Exported,
    parts: NoteParts,
    max_file_bytes: u64,
    deadline: Instant,
) -> Result<(), AppError> {
    if declares_entities(&parts.content) {
        return Err(AppError::bad_request(
            "a note of the .enex declares entities of its own, which is refused",
        ));
    }
    let title = page_title(&parts.title);
    let mut attached = stage_attachments(exported, parts.resources, &title, max_file_bytes);
    let time = deadline
        .saturating_duration_since(Instant::now())
        .min(MOST_NOTE_TIME);
    let mut missing = 0_usize;
    let mut media = |media: MediaRef<'_>| -> Option<String> {
        let Some(file) = attached.get_mut(&media.hash.to_ascii_lowercase()) else {
            missing += 1;
            return None;
        };
        file.used = true;
        Some(file_markdown(file))
    };
    let html = note_markdown(&parts.content, time, &mut media);
    if missing > 0 {
        let reason = format!(
            "{missing} files the note shows are not imported (missing, empty or too large)"
        );
        let summary = &mut exported.summary;
        summary.push_warning(ImportWarningCode::MissingLocalAsset, &title, reason);
    }
    let mut markdown = html.markdown;
    let mut rest: Vec<&Attached> = attached.values().filter(|file| !file.used).collect();
    rest.sort_by(|a, b| a.placeholder.cmp(&b.placeholder));
    for file in rest {
        markdown.push_str("\n\n");
        markdown.push_str(&file_markdown(file));
    }
    let source = parts.source_url.trim();
    if is_allowed_href(source) {
        let shown = escaped(source);
        let dest = destination(source, Destination::Address);
        let _ = write!(markdown, "\n\n🔗 [{shown}]({dest})");
    }
    let summary = &mut exported.summary;
    if parts.content_cut || html.cut {
        let reason = "only the first part of the note's text is imported";
        summary.push_warning(ImportWarningCode::ContentTruncated, &title, reason);
    }
    if html.encrypted > 0 {
        let reason = "encrypted text is kept as a notice: decrypt it in Evernote to import it";
        summary.push_warning(ImportWarningCode::MarkdownDegraded, &title, reason);
    }
    if html.inline_images > 0 {
        let reason = "images written into the note's HTML (data:) are not imported";
        summary.push_warning(ImportWarningCode::MarkdownDegraded, &title, reason);
    }
    if parts.tags_left_out > 0 {
        let reason = format!(
            "{} tags past the first {MOST_TAGS} are left out",
            parts.tags_left_out
        );
        summary.push_warning(ImportWarningCode::ContentTruncated, &title, reason);
    }
    let mut seen: HashSet<&str> = HashSet::new();
    let tags: Vec<String> = parts
        .tags
        .iter()
        .map(|tag| tag.trim())
        .filter(|tag| !tag.is_empty() && seen.insert(*tag))
        .map(str::to_owned)
        .collect();
    exported.notes.push(Note {
        id: new_id(),
        title,
        markdown,
        created: enex_time(&parts.created),
        updated: enex_time(&parts.updated),
        tags,
        ..Note::default()
    });
    Ok(())
}

/// Stages the attachments of a note, each once, by the MD5 `<en-media>` names it by. One
/// past the bound of a file is left out and said so.
fn stage_attachments(
    exported: &mut Exported,
    resources: Vec<Resource>,
    title: &str,
    max_file_bytes: u64,
) -> HashMap<String, Attached> {
    let mut attached: HashMap<String, Attached> = HashMap::new();
    for resource in resources {
        let name = resource_name(&resource);
        let Some(span) = resource.span else {
            if resource.decoded_bytes > max_file_bytes {
                let reason = format!("{name} is larger than {max_file_bytes} bytes");
                exported
                    .summary
                    .push_skipped(ImportWarningCode::ContentTruncated, title, reason);
            }
            continue;
        };
        let hash = resource.hash.to_ascii_lowercase();
        if attached.contains_key(&hash) {
            continue;
        }
        let placeholder = placeholder(&hash, &name);
        let shown = if resource.mime.starts_with("image/") {
            Shown::Image
        } else {
            Shown::File
        };
        exported.assets.stage(
            StagedFile {
                placeholder: placeholder.clone(),
                original_name: name.clone(),
                source: FileSource::Base64(span),
            },
            shown,
        );
        let file = Attached {
            placeholder,
            name,
            shown,
            used: false,
        };
        attached.insert(hash, file);
    }
    attached
}

/// The placeholder of the attachment of MD5 `hash` named `name`: the same bytes under two
/// names (in two notes) are two files, each under the name its note gives it.
fn placeholder(hash: &str, name: &str) -> String {
    let named = hex(&Md5::digest(name.as_bytes())[..4]);
    format!("enex-{hash}-{named}{}", stored_extension(name))
}

/// The Markdown that shows `file`: an image, or a link to it.
fn file_markdown(file: &Attached) -> String {
    let label = escaped(&file.name);
    if file.shown == Shown::Image {
        format!("![{label}]({})", file.placeholder)
    } else {
        format!("[📎 {label}]({})", file.placeholder)
    }
}

/// The name of an attachment: its own, else one its type gives.
fn resource_name(resource: &Resource) -> String {
    let own = resource.file_name.trim();
    let own = own.rsplit(['/', '\\']).next().unwrap_or(own).trim();
    // A name fvoci would not keep (a control or hidden character, too long) is left for
    // one made of the kind of file, so that one attachment does not refuse the notebook.
    if !own.is_empty() && CleanFilename::parse(own).is_ok() {
        return own.to_owned();
    }
    let extension = match resource.mime.trim() {
        "image/png" => ".png",
        "image/jpeg" | "image/jpg" => ".jpg",
        "image/gif" => ".gif",
        "image/webp" => ".webp",
        "image/svg+xml" => ".svg",
        "image/heic" => ".heic",
        "application/pdf" => ".pdf",
        "audio/mpeg" => ".mp3",
        "audio/wav" | "audio/x-wav" => ".wav",
        "audio/amr" => ".amr",
        "video/mp4" => ".mp4",
        "text/plain" => ".txt",
        _ => "",
    };
    let stem = if resource.mime.starts_with("image/") {
        "image"
    } else {
        "attachment"
    };
    format!("{stem}{extension}")
}

/// The time of an `.enex` date (`20240131T235959Z`, in UTC), in milliseconds.
pub(super) fn enex_time(text: &str) -> Option<i64> {
    let text = text.trim();
    let civil = DateTime::strptime("%Y%m%dT%H%M%SZ", text).ok()?;
    let stamp = TimeZone::UTC.to_timestamp(civil).ok()?;
    Some(stamp.as_millisecond())
}

/// Whether ENML declares entities or an internal subset of its document type.
fn declares_entities(enml: &str) -> bool {
    let bytes = enml.as_bytes();
    if bytes
        .windows(8)
        .any(|window| window.eq_ignore_ascii_case(b"<!entity"))
    {
        return true;
    }
    let lowered = enml[..enml.floor_char_boundary(64 * 1024)].to_ascii_lowercase();
    lowered.find("<!doctype").is_some_and(|at| {
        let rest = &lowered[at..];
        let end = rest.find('>').unwrap_or(rest.len());
        rest[..end].contains('[')
    })
}
