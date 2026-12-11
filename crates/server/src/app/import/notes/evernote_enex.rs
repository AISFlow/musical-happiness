//! An Evernote export (`.enex`) read as a stream of XML events, never held whole: each
//! note's fields and ENML as it passes, each attachment's base64 decoded a piece at a
//! time for its MD5 and size ([`Base64Span`]), and stored later from the same span.
//!
//! A document type is allowed only as Evernote writes it, naming its DTD: one with an
//! internal subset (`[`, where entities are declared) is refused, and no entity but the
//! five of XML and character references is read, so no entity expands and nothing
//! outside the file is ever loaded. How much markup or text is held at once, how many
//! notes and attachments there are and how many bytes they decode to are all bounded.

use std::fs::File;
use std::io::{self, BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::time::Instant;

use md5::{Digest as _, Md5};
use quick_xml::Reader;
use quick_xml::escape::resolve_predefined_entity;
use quick_xml::events::{BytesRef, Event};

use super::super::bundle_stream::check_parse_deadline;
use super::super::summary::{BundleLimits, ImportFormat};
use super::enex_data::{Base64Span, Decoder};
use super::enex_note::{NoteParts, Resource, add_note};
use super::{Exported, off_runtime};
use crate::error::{AppError, Reason};

/// The most bytes of markup or text held at once: a tag, or a run of text between tags.
const MOST_HELD_BYTES: usize = 32 * 1024 * 1024;
/// The deepest the elements of an export nest.
const MOST_DEPTH: usize = 64;
/// The most bytes kept of a short field (a tag, a date, a file name).
const SHORT_FIELD_BYTES: usize = 16 * 1024;
const READ_BUFFER_BYTES: usize = 64 * 1024;

/// Reads the `.enex` at `path`, off the runtime and within the import's deadline.
pub(super) async fn read_enex(
    path: &Path,
    limits: &BundleLimits,
    deadline: Instant,
) -> Result<Exported, AppError> {
    let limits = *limits;
    let path: PathBuf = path.to_owned();
    off_runtime(&limits, deadline, move || {
        let file = File::open(&path)
            .map_err(|error| AppError::internal(format_args!("cannot open the .enex: {error}")))?;
        EnexReader::new(file, limits, deadline).read()
    })
    .await
}

/// The input, refusing to give more once [`MOST_HELD_BYTES`] were taken since `held` was
/// last set to 0: the reader holds an event's bytes until the event ends, so one that
/// ends within the last read is refused as it ends. `taken` counts
/// every byte taken from the file, a byte order mark too, which the reader's own position
/// leaves out: where an attachment's base64 is in the file is told by it.
struct Metered<R> {
    inner: R,
    held: usize,
    taken: u64,
}

impl<R> Metered<R> {
    fn take(&mut self, amount: usize) {
        self.held = self.held.saturating_add(amount);
        self.taken = self
            .taken
            .saturating_add(u64::try_from(amount).unwrap_or(u64::MAX));
    }
}

impl<R: Read> Read for Metered<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let read = self.inner.read(buf)?;
        self.take(read);
        Ok(read)
    }
}

impl<R: BufRead> BufRead for Metered<R> {
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
        if self.held > MOST_HELD_BYTES {
            return Err(io::Error::new(io::ErrorKind::FileTooLarge, "held too much"));
        }
        self.inner.fill_buf()
    }

    fn consume(&mut self, amount: usize) {
        self.take(amount);
        self.inner.consume(amount);
    }
}

/// Which field of a note the text being read belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Field {
    Title,
    Created,
    Updated,
    Tag,
    Content,
    SourceUrl,
    Mime,
    FileName,
}

/// Whether the base64 being read is an attachment kept, or one passed over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Data {
    Kept,
    Passed,
}

struct EnexReader {
    reader: Reader<Metered<BufReader<File>>>,
    limits: BundleLimits,
    deadline: Instant,
    /// The names of the open elements, outermost first.
    open: Vec<Vec<u8>>,
    field: Option<Field>,
    note: Option<NoteParts>,
    resource: Option<Resource>,
    exported: Exported,
    /// How many bytes the attachments decode to, all told.
    decoded: u64,
    /// How many notes and attachments were read.
    items: u64,
    /// Whether the root, `en-export`, has opened: an XML document has one.
    rooted: bool,
}

impl EnexReader {
    fn new(file: File, limits: BundleLimits, deadline: Instant) -> Self {
        let input = Metered {
            inner: BufReader::with_capacity(READ_BUFFER_BYTES, file),
            held: 0,
            taken: 0,
        };
        let mut reader = Reader::from_reader(input);
        let config = reader.config_mut();
        config.check_end_names = true;
        config.allow_unmatched_ends = false;
        config.expand_empty_elements = false;
        Self {
            reader,
            limits,
            deadline,
            open: Vec::new(),
            field: None,
            note: None,
            resource: None,
            exported: Exported::new(ImportFormat::Evernote),
            decoded: 0,
            items: 0,
            rooted: false,
        }
    }

    fn read(mut self) -> Result<Exported, AppError> {
        let mut buf = Vec::new();
        let mut events: u32 = 0;
        loop {
            events = events.wrapping_add(1);
            if events.is_multiple_of(1024) {
                check_parse_deadline(self.deadline, self.limits.parse_timeout)?;
            }
            buf.clear();
            let event = self
                .reader
                .read_event_into(&mut buf)
                .map_err(|error| malformed(self.reader.get_ref().held, &error.to_string()))?;
            if self.reader.get_ref().held > MOST_HELD_BYTES {
                return Err(part_too_large());
            }
            match event {
                Event::DocType(doctype) => refuse_internal_subset(&doctype)?,
                Event::Start(start) => {
                    let name = start.local_name().as_ref().to_vec();
                    self.start(name)?;
                }
                Event::End(_) => self.end()?,
                Event::Text(text) => {
                    let text = text.xml10_content().map_err(|_| not_utf8())?;
                    self.text(&text);
                }
                Event::CData(data) => {
                    let data = data.into_inner();
                    let text = std::str::from_utf8(&data).map_err(|_| not_utf8())?;
                    self.text(text);
                }
                Event::GeneralRef(reference) => {
                    let resolved = resolve_reference(&reference)?;
                    self.text(&resolved);
                }
                Event::Eof => break,
                Event::Empty(_) | Event::Decl(_) | Event::PI(_) | Event::Comment(_) => {}
            }
            self.reader.get_mut().held = 0;
        }
        if !self.open.is_empty() {
            return Err(AppError::bad_request("the .enex ends inside an element"));
        }
        if self.exported.notes.is_empty() {
            return Err(AppError::bad_request("the .enex holds no notes"));
        }
        Ok(self.exported)
    }

    fn start(&mut self, name: Vec<u8>) -> Result<(), AppError> {
        if self.open.len() >= MOST_DEPTH {
            return Err(AppError::bad_request(
                "the elements of the .enex nest too deep",
            ));
        }
        let parent = self.open.last().map(Vec::as_slice);
        self.field = None;
        match (parent, name.as_slice()) {
            (None, b"en-export") if !self.rooted => self.rooted = true,
            (None, b"en-export") => {
                return Err(AppError::bad_request(
                    "the .enex goes on past the end of its export",
                ));
            }
            (None, _) => {
                return Err(AppError::bad_request("the file is not an Evernote export"));
            }
            (Some(b"en-export"), b"note") => self.begin_note()?,
            (Some(b"note"), b"title") => self.field = Some(Field::Title),
            (Some(b"note"), b"created") => self.field = Some(Field::Created),
            (Some(b"note"), b"updated") => self.field = Some(Field::Updated),
            (Some(b"note"), b"content") => self.field = Some(Field::Content),
            (Some(b"note"), b"tag") => {
                if self.note.as_mut().is_some_and(NoteParts::begin_tag) {
                    self.field = Some(Field::Tag);
                }
            }
            (Some(b"note-attributes"), b"source-url") => self.field = Some(Field::SourceUrl),
            (Some(b"note"), b"resource") => self.begin_resource()?,
            (Some(b"resource"), b"mime") => self.field = Some(Field::Mime),
            (Some(b"resource-attributes"), b"file-name") => self.field = Some(Field::FileName),
            (Some(b"resource"), b"data") => {
                self.open.push(name);
                return self.read_data(Data::Kept);
            }
            (Some(b"resource"), b"alternate-data") => {
                self.open.push(name);
                return self.read_data(Data::Passed);
            }
            _ => {}
        }
        self.open.push(name);
        Ok(())
    }

    fn end(&mut self) -> Result<(), AppError> {
        let name = self.open.pop().unwrap_or_default();
        self.field = None;
        match name.as_slice() {
            b"resource" => {
                if let (Some(note), Some(resource)) = (&mut self.note, self.resource.take()) {
                    note.resources.push(resource);
                }
            }
            b"note"
                if self
                    .open
                    .last()
                    .is_some_and(|parent| parent == b"en-export") =>
            {
                if let Some(note) = self.note.take() {
                    check_parse_deadline(self.deadline, self.limits.parse_timeout)?;
                    add_note(
                        &mut self.exported,
                        note,
                        self.limits.max_file_bytes,
                        self.deadline,
                    )?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn begin_note(&mut self) -> Result<(), AppError> {
        self.count_item()?;
        self.note = Some(NoteParts::default());
        Ok(())
    }

    fn begin_resource(&mut self) -> Result<(), AppError> {
        self.count_item()?;
        self.resource = Some(Resource::default());
        Ok(())
    }

    fn count_item(&mut self) -> Result<(), AppError> {
        self.items = self.items.saturating_add(1);
        if self.items > self.limits.max_entries {
            let most = self.limits.max_entries;
            return Err(AppError::too_large(
                format_args!("the .enex holds more than {most} notes and attachments"),
                most,
            )
            .with_reason(Reason::ArchiveTooLarge));
        }
        Ok(())
    }

    /// Adds `text` to the field being read, as far as the field may hold.
    fn text(&mut self, text: &str) {
        let Some(field) = self.field else {
            return;
        };
        let content_bytes = usize::try_from(self.limits.max_text_entry_bytes).unwrap_or(usize::MAX);
        if let Some(resource) = &mut self.resource {
            match field {
                Field::Mime => {
                    push_bounded(&mut resource.mime, text, SHORT_FIELD_BYTES);
                }
                Field::FileName => {
                    push_bounded(&mut resource.file_name, text, SHORT_FIELD_BYTES);
                }
                _ => {}
            }
            return;
        }
        let Some(note) = &mut self.note else {
            return;
        };
        let (target, most) = match field {
            Field::Title => (&mut note.title, SHORT_FIELD_BYTES),
            Field::Created => (&mut note.created, SHORT_FIELD_BYTES),
            Field::Updated => (&mut note.updated, SHORT_FIELD_BYTES),
            Field::SourceUrl => (&mut note.source_url, SHORT_FIELD_BYTES),
            Field::Content => (&mut note.content, content_bytes),
            Field::Tag => match note.tags.last_mut() {
                Some(tag) => (tag, SHORT_FIELD_BYTES),
                None => return,
            },
            Field::Mime | Field::FileName => return,
        };
        if !push_bounded(target, text, most) && field == Field::Content {
            note.content_cut = true;
        }
    }

    /// Reads the base64 of an attachment (`<data>`) a piece at a time, for its MD5 and
    /// decoded size, or passes over another (`<alternate-data>`, which is not imported).
    fn read_data(&mut self, data: Data) -> Result<(), AppError> {
        let kept = data == Data::Kept;
        let start = self.reader.get_ref().taken;
        let most = self.limits.max_file_bytes;
        let mut hasher = Md5::new();
        let mut decoded: u64 = 0;
        let mut base64 = Decoder::default();
        let mut sink = |bytes: &[u8]| -> io::Result<()> {
            decoded = decoded.saturating_add(u64::try_from(bytes.len()).unwrap_or(u64::MAX));
            if decoded <= most {
                hasher.update(bytes);
            }
            Ok(())
        };
        let mut pieces: u32 = 0;
        loop {
            let mut stream = self.reader.stream();
            let piece = stream.fill_buf().map_err(|error| unreadable(&error))?;
            if piece.is_empty() {
                return Err(AppError::bad_request("the .enex ends inside an attachment"));
            }
            let (take, ends) = piece
                .iter()
                .position(|&byte| byte == b'<')
                .map_or((piece.len(), false), |at| (at, true));
            if kept {
                base64
                    .push(&piece[..take], &mut sink)
                    .map_err(|e| not_base64(&e))?;
            }
            stream.consume(take);
            self.reader.get_mut().held = 0;
            if ends {
                break;
            }
            pieces = pieces.wrapping_add(1);
            if pieces.is_multiple_of(256) {
                check_parse_deadline(self.deadline, self.limits.parse_timeout)?;
            }
        }
        if !kept {
            return Ok(());
        }
        base64.finish(&mut sink).map_err(|e| not_base64(&e))?;
        self.decoded = self.decoded.saturating_add(decoded);
        if self.decoded > self.limits.max_total_unpacked_bytes {
            let most = self.limits.max_total_unpacked_bytes;
            return Err(AppError::too_large(
                format_args!("the attachments of the .enex are larger than {most} bytes"),
                most,
            )
            .with_reason(Reason::ArchiveTooLarge));
        }
        if let Some(resource) = &mut self.resource {
            let len = self.reader.get_ref().taken.saturating_sub(start);
            resource.decoded_bytes = decoded;
            if decoded <= most && decoded > 0 {
                resource.hash = hex(&hasher.finalize());
                resource.span = Some(Base64Span {
                    start,
                    len,
                    decoded_bytes: decoded,
                });
            }
        }
        Ok(())
    }
}

/// Refuses a document type with an internal subset, where entities would be declared.
fn refuse_internal_subset(doctype: &[u8]) -> Result<(), AppError> {
    let declares = doctype.contains(&b'[')
        || doctype
            .windows(8)
            .any(|window| window.eq_ignore_ascii_case(b"<!ENTITY"));
    if declares {
        return Err(AppError::bad_request(
            "the .enex declares a document type of its own (entities or markup), which is \
             refused",
        ));
    }
    Ok(())
}

/// The text of a reference: a character reference, or one of the five entities of XML.
fn resolve_reference(reference: &BytesRef<'_>) -> Result<String, AppError> {
    if let Ok(Some(c)) = reference.resolve_char_ref() {
        return Ok(c.to_string());
    }
    let name = reference.decode().map_err(|_| not_utf8())?;
    resolve_predefined_entity(&name)
        .map(str::to_owned)
        .ok_or_else(|| {
            AppError::bad_request(format_args!(
                "the .enex names an entity it may not (`&{}`;), which is refused",
                super::super::summary::truncate_chars(&name, 64)
            ))
        })
}

/// Adds `text` to `field` unless it would grow past `most` bytes; whether all was added.
fn push_bounded(field: &mut String, text: &str, most: usize) -> bool {
    let room = most.saturating_sub(field.len());
    if text.len() <= room {
        field.push_str(text);
        return true;
    }
    field.push_str(&text[..text.floor_char_boundary(room)]);
    false
}

/// `bytes` in small hexadecimal.
pub(super) fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes
        .iter()
        .fold(String::with_capacity(32), |mut out, byte| {
            let _ = write!(out, "{byte:02x}");
            out
        })
}

fn malformed(held: usize, why: &str) -> AppError {
    if held > MOST_HELD_BYTES {
        return part_too_large();
    }
    AppError::bad_request(format_args!("the .enex is not well-formed XML: {why}"))
}

fn part_too_large() -> AppError {
    AppError::too_large(
        format_args!("a part of the .enex is larger than {MOST_HELD_BYTES} bytes"),
        u64::try_from(MOST_HELD_BYTES).unwrap_or(u64::MAX),
    )
    .with_reason(Reason::ArchiveEntryTooLarge)
}

fn unreadable(error: &io::Error) -> AppError {
    AppError::internal(format_args!("cannot read the .enex: {error}"))
}

fn not_base64(error: &io::Error) -> AppError {
    AppError::bad_request(format_args!(
        "an attachment of the .enex is not base64: {error}"
    ))
}

fn not_utf8() -> AppError {
    AppError::bad_request("the .enex is not UTF-8")
}
