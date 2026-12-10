//! The feeds of an OPML file, as Feedly, Inoreader and `NetNewsWire` export them: each
//! `<outline>` with an `xmlUrl` is a feed, filed under the `<outline>`s around it.
//!
//! Read as XML without a document type (a file that declares one is refused, so no
//! entity of its own is ever expanded) and without any entity but the five of XML and
//! the characters by number. The outlines around a feed are a stack of their folder
//! lines at most [`MOST_FOLDER_DEPTH`] high, and a count past it: an outline nested a
//! million deep costs a number, never a frame of a recursion or a title held. Each line
//! is made once, as its outline opens, from the line around it and its own title cut to
//! what the line shows: an outline costs its own title, never the titles around it. The
//! file is read for at most [`READING_TIME`].

use std::fmt;
use std::time::Instant;

use fvoci_model::reader::{FEED_TITLE_MAX_CHARS, FOLDER_MAX_CHARS, plain_line};
use quick_xml::events::{BytesStart, Event};
use quick_xml::{Reader, XmlVersion};

use super::{ColdStartWarningCode, MOST_FOLDER_DEPTH, READING_TIME, Report};

/// The most feeds one file brings: a workspace subscribes to at most 200, so more than
/// this is no file of one person's feeds. What it has past them is counted, not read.
pub(crate) const MOST_FEEDS: usize = 1_000;

/// A feed as the file names it: its address not checked yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RawFeed {
    /// Its address, as written.
    pub(crate) url: String,
    /// Its title (`title`, else `text`), on one line of at most 300 characters.
    pub(crate) title: String,
    /// The titles of the outlines around it, outermost first, on one line of at most 60
    /// characters.
    pub(crate) folder: String,
}

/// The feeds of a file, and what was skipped or noticed reading it.
#[derive(Debug, Default)]
pub(crate) struct Opml {
    pub(crate) feeds: Vec<RawFeed>,
    pub(crate) report: Report,
}

/// Why a file is not read as OPML.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NotOpml {
    /// It declares a document type.
    DocumentType,
    /// Its root is not `<opml>`.
    Root,
    /// It is not XML that can be read.
    Malformed,
}

impl fmt::Display for NotOpml {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::DocumentType => "it declares a document type",
            Self::Root => "its root is not <opml>",
            Self::Malformed => "it is not well-formed XML",
        })
    }
}

/// The feeds of the OPML file `bytes`, read for at most [`READING_TIME`].
///
/// # Errors
///
/// Returns why the file is no OPML: a document type, another root, or XML that breaks
/// before any feed was read. XML that breaks after keeps the feeds read before.
pub(crate) fn read(bytes: &[u8]) -> Result<Opml, NotOpml> {
    read_until(bytes, Instant::now() + READING_TIME)
}

/// [`read`], stopping at `ends`: what was read by then is kept, and the rest is said to
/// be left unread.
///
/// # Errors
///
/// As [`read`].
pub(crate) fn read_until(bytes: &[u8], ends: Instant) -> Result<Opml, NotOpml> {
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    let mut reader = Reader::from_reader(bytes);
    let mut walk = Walk::default();
    loop {
        // Once the root is read: a file the time runs out on before is no OPML read.
        if walk.rooted && Instant::now() >= ends {
            walk.opml.report.notice(ColdStartWarningCode::Unfinished);
            break;
        }
        let event = match reader.read_event() {
            Ok(Event::Eof) => break,
            Ok(event) => event,
            Err(_) if !walk.opml.feeds.is_empty() => {
                walk.opml.report.notice(ColdStartWarningCode::Unfinished);
                break;
            }
            Err(_) => return Err(NotOpml::Malformed),
        };
        match event {
            Event::DocType(_) => return Err(NotOpml::DocumentType),
            Event::Start(start) => walk.open(&start)?,
            Event::Empty(start) => {
                walk.open(&start)?;
                walk.close(local_name(&start).as_str());
            }
            Event::End(end) => {
                let name = String::from_utf8_lossy(end.local_name().as_ref()).to_ascii_lowercase();
                walk.close(&name);
            }
            _ => {}
        }
    }
    if !walk.rooted {
        return Err(NotOpml::Root);
    }
    Ok(walk.opml)
}

/// Where the reading of a file is.
#[derive(Debug, Default)]
struct Walk {
    opml: Opml,
    rooted: bool,
    /// How many outlines are open.
    depth: usize,
    /// The folder each outline open files the outlines in it under, up to
    /// [`MOST_FOLDER_DEPTH`]: a feed's is the one around it.
    lines: Vec<FolderLine>,
}

/// The folder an outline files the feeds in it under: the titles of the outlines around
/// them, outermost first, apart by ` / `, on one line of at most 60 characters.
#[derive(Debug, Clone, Default)]
struct FolderLine {
    line: String,
    /// Whether an outline around has a title: the next is put after ` / `.
    titled: bool,
}

impl FolderLine {
    /// The line of an outline titled `title` in the one of this line.
    fn within(&self, title: &str) -> Self {
        if title.is_empty() {
            return self.clone();
        }
        // The line shows at most 60 characters: no more of the title can reach it.
        let title = plain_line(title, FOLDER_MAX_CHARS);
        let line = if self.titled {
            plain_line(&format!("{} / {title}", self.line), FOLDER_MAX_CHARS)
        } else {
            title
        };
        Self { line, titled: true }
    }
}

impl Walk {
    /// Opens the element `start`: the root, or an outline, which names a feed or a folder.
    fn open(&mut self, start: &BytesStart<'_>) -> Result<(), NotOpml> {
        let name = local_name(start);
        if !self.rooted {
            if name != "opml" {
                return Err(NotOpml::Root);
            }
            self.rooted = true;
            return Ok(());
        }
        if name != "outline" {
            return Ok(());
        }
        self.depth += 1;
        let outline = Outline::of(start);
        let around = self.lines.last().cloned().unwrap_or_default();
        if self.depth > MOST_FOLDER_DEPTH {
            self.opml.report.notice(ColdStartWarningCode::TooDeep);
        } else if outline.feed {
            self.lines.push(around.clone());
        } else {
            let title = outline.title.as_deref().unwrap_or_default();
            self.lines.push(around.within(title));
        }
        self.feed(outline, around.line);
        Ok(())
    }

    /// Closes the element of `name`.
    fn close(&mut self, name: &str) {
        if name != "outline" || self.depth == 0 {
            return;
        }
        if self.depth <= MOST_FOLDER_DEPTH {
            self.lines.pop();
        }
        self.depth -= 1;
    }

    /// Keeps the feed `outline` names, if it names one, filed in `folder`.
    fn feed(&mut self, outline: Outline, folder: String) {
        if !outline.feed {
            return;
        }
        let report = &mut self.opml.report;
        let url = match outline.url {
            Some(url) if !outline.unreadable => url,
            url => {
                report.skip(
                    ColdStartWarningCode::Unreadable,
                    url.as_deref().unwrap_or_default(),
                );
                return;
            }
        };
        if self.opml.feeds.len() >= MOST_FEEDS {
            report.skipped = report.skipped.saturating_add(1);
            report.notice(ColdStartWarningCode::LeftOut);
            return;
        }
        self.opml.feeds.push(RawFeed {
            url,
            title: plain_line(&outline.title.unwrap_or_default(), FEED_TITLE_MAX_CHARS),
            folder,
        });
    }
}

/// What an `<outline>` says of itself.
#[derive(Debug, Default)]
struct Outline {
    /// Whether it has an `xmlUrl`: it is a feed, whether or not its address reads.
    feed: bool,
    url: Option<String>,
    title: Option<String>,
    /// Whether a value of it is not UTF-8, names an entity that is not XML's, or holds
    /// U+0000.
    unreadable: bool,
}

impl Outline {
    /// Reads the attributes of `start` once, each as it comes: no attribute is looked
    /// for twice, so a tag of many costs their number.
    fn of(start: &BytesStart<'_>) -> Self {
        let mut outline = Self::default();
        let mut text = None;
        let mut attributes = start.attributes();
        attributes.with_checks(false);
        for attribute in attributes {
            let Ok(attribute) = attribute else {
                outline.unreadable = true;
                continue;
            };
            let key = attribute.key.local_name();
            let slot = match key.as_ref().to_ascii_lowercase().as_slice() {
                b"xmlurl" => {
                    outline.feed = true;
                    &mut outline.url
                }
                b"title" => &mut outline.title,
                b"text" => &mut text,
                _ => continue,
            };
            match attribute.normalized_value(XmlVersion::Implicit1_0) {
                Ok(value) if !value.contains('\0') => *slot = Some(value.into_owned()),
                _ => outline.unreadable = true,
            }
        }
        outline.url = outline.url.filter(|url| !url.trim().is_empty());
        if outline
            .title
            .as_deref()
            .is_none_or(|title| title.trim().is_empty())
        {
            outline.title = text;
        }
        outline
    }
}

/// The local name of an element, in lower case.
fn local_name(start: &BytesStart<'_>) -> String {
    String::from_utf8_lossy(start.local_name().as_ref()).to_ascii_lowercase()
}
