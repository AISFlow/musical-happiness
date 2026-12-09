//! The feeds of an OPML file, as Feedly, Inoreader and `NetNewsWire` export them: each
//! `<outline>` with an `xmlUrl` is a feed, filed under the `<outline>`s around it.
//!
//! Read as XML without a document type (a file that declares one is refused, so no
//! entity of its own is ever expanded) and without any entity but the five of XML and
//! the characters by number. The outlines around a feed are a stack of their titles at
//! most [`MOST_FOLDER_DEPTH`] high, and a count past it: an outline nested a million
//! deep costs a number, never a frame of a recursion or a title held.

use std::fmt;

use fvoci_model::reader::{FOLDER_MAX_CHARS, plain_line};
use quick_xml::events::{BytesStart, Event};
use quick_xml::{Reader, XmlVersion};

use super::{ColdStartWarningCode, MOST_FOLDER_DEPTH, Report};

/// The most feeds one file brings: a workspace subscribes to at most 200, so more than
/// this is no file of one person's feeds. What it has past them is counted, not read.
pub(crate) const MOST_FEEDS: usize = 1_000;

/// A feed as the file names it: its address not checked yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RawFeed {
    /// Its address, as written.
    pub(crate) url: String,
    /// Its title (`title`, else `text`), as written.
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

/// The feeds of the OPML file `bytes`.
///
/// # Errors
///
/// Returns why the file is no OPML: a document type, another root, or XML that breaks
/// before any feed was read. XML that breaks after keeps the feeds read before.
pub(crate) fn read(bytes: &[u8]) -> Result<Opml, NotOpml> {
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    let mut reader = Reader::from_reader(bytes);
    let mut walk = Walk::default();
    loop {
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
    /// The title of each outline open, up to [`MOST_FOLDER_DEPTH`]; empty for a feed's.
    titles: Vec<String>,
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
        let folders: Vec<&str> = self
            .titles
            .iter()
            .map(String::as_str)
            .filter(|title| !title.is_empty())
            .collect();
        let folder = plain_line(&folders.join(" / "), FOLDER_MAX_CHARS);
        if self.depth > MOST_FOLDER_DEPTH {
            self.opml.report.notice(ColdStartWarningCode::TooDeep);
        } else if !outline.feed {
            self.titles.push(outline.title.clone().unwrap_or_default());
        } else {
            self.titles.push(String::new());
        }
        self.feed(outline, folder);
        Ok(())
    }

    /// Closes the element of `name`.
    fn close(&mut self, name: &str) {
        if name != "outline" || self.depth == 0 {
            return;
        }
        if self.depth <= MOST_FOLDER_DEPTH {
            self.titles.pop();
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
            report.notice(ColdStartWarningCode::LeftOut);
            return;
        }
        self.opml.feeds.push(RawFeed {
            url,
            title: outline.title.unwrap_or_default(),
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
