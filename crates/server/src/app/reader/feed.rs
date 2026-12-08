//! A feed's entries: RSS 2.0, RSS 1.0 (RDF) and Atom 1.0, read as XML without a document
//! type (a feed that declares one is refused: no entity of its own is ever expanded) and
//! without any entity but the five of XML and the characters by number.
//!
//! At most [`FEED_ENTRIES_PER_REFRESH`] entries are read, in the order of the feed (the
//! newest first, as feeds are written). An entry's address is its link (Atom's
//! `alternate`, or the first), or its `guid` if that is an address; one without an
//! address the reader may keep is passed over. Its text (`content:encoded`, `content`,
//! `description`, `summary`) is HTML, written as Markdown as a page's article is.

mod xhtml;

use std::time::Instant;

use fvoci_model::reader::{
    BYLINE_MAX_CHARS, CONTENT_MAX_CHARS, EXCERPT_MAX_CHARS, FEED_ENTRIES_PER_REFRESH,
    FEED_TITLE_MAX_CHARS, NewReaderItem, TITLE_MAX_CHARS, plain_line,
};
use quick_xml::escape::resolve_predefined_entity;
use quick_xml::events::{BytesStart, Event};
use quick_xml::{Reader, XmlVersion};
use reqwest::Url;

use super::article::{keepable, reading_minutes, timestamp};
use super::dom;
use super::markdown::render;

/// What a feed says of itself, and its entries.
#[derive(Debug, Default)]
pub(super) struct Feed {
    pub(super) title: String,
    pub(super) site_url: String,
    pub(super) entries: Vec<NewReaderItem>,
}

/// Why a document is not read as a feed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum NotFeed {
    /// Its root is no feed's.
    Root,
    /// It declares a document type.
    DocumentType,
    /// It is not XML that can be read.
    Malformed,
}

/// An entry being read.
#[derive(Debug, Default)]
struct Draft {
    title: String,
    link: String,
    guid: String,
    html: String,
    summary: String,
    author: String,
    published: String,
}

/// Which text of an entry, or of the feed, an element holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Field {
    Title,
    Link,
    Guid,
    Content,
    Summary,
    Author,
    Published,
    FeedTitle,
    FeedLink,
}

/// The feed of `xml`, read from `base`.
pub(super) fn parse(xml: &str, base: &Url) -> Result<Feed, NotFeed> {
    let mut reader = Reader::from_str(xml);
    let mut state = State {
        base,
        ends: dom::reading_ends(),
        feed: Feed::default(),
        rooted: false,
        depth: 0,
        draft: None,
        skip_depth: None,
        author_depth: None,
        author_direct: String::new(),
        field: None,
        text: String::new(),
    };
    loop {
        let event = match reader.read_event() {
            Ok(event) => event,
            Err(_) if state.rooted && !state.feed.entries.is_empty() => break,
            Err(_) => return Err(NotFeed::Malformed),
        };
        if state.handle(event)? {
            break;
        }
    }
    if !state.rooted {
        return Err(NotFeed::Root);
    }
    Ok(state.feed)
}

struct State<'a> {
    base: &'a Url,
    /// Shared reading deadline for all entries' HTML.
    ends: Instant,
    feed: Feed,
    rooted: bool,
    depth: usize,
    draft: Option<Draft>,
    /// Depth of a skipped subtree (`<source>` or channel-level `<image>`).
    skip_depth: Option<usize>,
    /// Depth of an entry's `<author>` container (Atom `<name>` or RSS direct text).
    author_depth: Option<usize>,
    author_direct: String,
    /// Active field, the depth of its opening tag, and whether it carries `type="xhtml"`.
    field: Option<(Field, usize, bool)>,
    text: String,
}

impl State<'_> {
    /// Handles one XML event; returns `Ok(true)` once parsing should stop.
    fn handle(&mut self, event: Event<'_>) -> Result<bool, NotFeed> {
        match event {
            Event::DocType(_) => return Err(NotFeed::DocumentType),
            Event::Start(start) if !self.rooted => {
                self.open_root(&start)?;
                self.depth = 1;
            }
            Event::Empty(start) if !self.rooted => {
                self.open_root(&start)?;
            }
            Event::Start(start) => self.on_start(&start),
            Event::Empty(start) => self.on_empty(&start),
            Event::End(end) => return Ok(self.on_end(end.name().as_ref())),
            Event::Text(part) => {
                if let Ok(part) = part.xml_content(XmlVersion::Implicit1_0) {
                    self.push_text(&part);
                }
            }
            Event::CData(part) => {
                if let Ok(part) = part.xml_content(XmlVersion::Implicit1_0) {
                    self.push_text(&part);
                }
            }
            Event::GeneralRef(reference) => {
                let character = reference
                    .resolve_char_ref()
                    .ok()
                    .flatten()
                    .map(String::from);
                let named = reference
                    .decode()
                    .ok()
                    .and_then(|name| resolve_predefined_entity(&name).map(str::to_owned));
                if let Some(resolved) = character.or(named) {
                    self.push_text(&resolved);
                }
            }
            Event::Eof => return Ok(true),
            _ => {}
        }
        Ok(false)
    }

    fn open_root(&mut self, start: &BytesStart<'_>) -> Result<(), NotFeed> {
        let root = name(start);
        if !matches!(root.as_str(), "rss" | "feed" | "rdf:rdf") {
            return Err(NotFeed::Root);
        }
        self.rooted = true;
        Ok(())
    }

    fn on_start(&mut self, start: &BytesStart<'_>) {
        self.depth += 1;
        if self.skip_depth.is_some() {
            return;
        }
        if let Some((_, at, xhtml)) = self.field {
            if xhtml && self.depth > at {
                xhtml::push_open(&mut self.text, start);
            }
            return;
        }
        let tag = name(start);
        if matches!(tag.as_str(), "source" | "atom:source")
            || (self.draft.is_none() && tag == "image")
        {
            self.skip_depth = Some(self.depth);
            return;
        }
        if self.draft.is_some()
            && self.author_depth.is_none()
            && matches!(tag.as_str(), "author" | "atom:author")
        {
            self.author_depth = Some(self.depth);
            self.author_direct.clear();
            return;
        }
        if let Some(at) = self.author_depth {
            if self.depth == at + 1 && matches!(tag.as_str(), "name" | "atom:name") {
                self.field = Some((Field::Author, self.depth, false));
                self.text.clear();
            }
            return;
        }
        if let Some(kind) = open(start, &mut self.draft, &mut self.feed, self.base) {
            let xhtml = matches!(kind, Field::Content | Field::Summary | Field::Title)
                && attribute(start, "type")
                    .is_some_and(|kind| kind.trim().eq_ignore_ascii_case("xhtml"));
            self.field = Some((kind, self.depth, xhtml));
            self.text.clear();
        }
    }

    fn on_empty(&mut self, start: &BytesStart<'_>) {
        if self.skip_depth.is_some() {
            return;
        }
        if let Some((_, _, xhtml)) = self.field {
            if xhtml {
                xhtml::push_empty(&mut self.text, start);
            }
            return;
        }
        if self.author_depth.is_some() {
            return;
        }
        open(start, &mut self.draft, &mut self.feed, self.base);
    }

    fn on_end(&mut self, raw_name: &[u8]) -> bool {
        let mut stop = false;
        if self.skip_depth == Some(self.depth) {
            self.skip_depth = None;
        } else if self.skip_depth.is_none() {
            if let Some((kind, at, xhtml)) = self.field {
                if at == self.depth {
                    close(
                        (kind, std::mem::take(&mut self.text)),
                        (self.base, self.ends),
                        &mut self.draft,
                        &mut self.feed,
                    );
                    self.field = None;
                } else if xhtml && self.depth > at {
                    xhtml::push_end(&mut self.text, raw_name);
                }
            }
            if self.author_depth == Some(self.depth) {
                self.author_depth = None;
                let direct = std::mem::take(&mut self.author_direct);
                if let Some(draft) = self.draft.as_mut()
                    && draft.author.is_empty()
                    && !direct.trim().is_empty()
                {
                    draft.author = direct;
                }
            }
            let tag = String::from_utf8_lossy(raw_name).to_ascii_lowercase();
            if matches!(tag.as_str(), "item" | "entry")
                && let Some(done) = self.draft.take()
            {
                self.author_depth = None;
                self.author_direct.clear();
                if let Some(entry) = entry(&done, (self.base, self.ends), &self.feed.title) {
                    self.feed.entries.push(entry);
                    if self.feed.entries.len() >= FEED_ENTRIES_PER_REFRESH {
                        stop = true;
                    }
                }
            }
        }
        self.depth = self.depth.saturating_sub(1);
        stop
    }

    fn push_text(&mut self, part: &str) {
        if self.skip_depth.is_some() {
            return;
        }
        if let Some((_, _, xhtml)) = self.field {
            if xhtml {
                xhtml::push_escaped(&mut self.text, part);
            } else {
                self.text.push_str(part);
            }
        } else if self.author_depth == Some(self.depth) {
            self.author_direct.push_str(part);
        }
    }
}

/// The qualified name of an element, in small letters.
fn name(start: &BytesStart<'_>) -> String {
    String::from_utf8_lossy(start.name().as_ref()).to_ascii_lowercase()
}

/// The value of the attribute `key` of an element.
fn attribute(start: &BytesStart<'_>, key: &str) -> Option<String> {
    let found = start.try_get_attribute(key).ok()??;
    let value = found.normalized_value(XmlVersion::Implicit1_0).ok()?;
    Some(value.into_owned())
}

/// Opens the element `start`: begins an entry, or names the field whose text it holds
/// (of the entry where one is open, of the feed otherwise). An Atom link is read from its
/// attributes here.
fn open(
    start: &BytesStart<'_>,
    draft: &mut Option<Draft>,
    feed: &mut Feed,
    base: &Url,
) -> Option<Field> {
    let in_entry = draft.is_some();
    let name = name(start);
    if matches!(name.as_str(), "item" | "entry") {
        *draft = Some(Draft::default());
        return None;
    }
    if name == "link" || name == "atom:link" {
        if let Some(href) = attribute(start, "href") {
            let rel = attribute(start, "rel").unwrap_or_else(|| "alternate".to_owned());
            if rel == "alternate" {
                match draft {
                    Some(draft) if draft.link.is_empty() => draft.link = href,
                    None if feed.site_url.is_empty() => {
                        feed.site_url = keepable(base, &href).unwrap_or_default();
                    }
                    _ => {}
                }
            }
            return None;
        }
        return Some(if in_entry {
            Field::Link
        } else {
            Field::FeedLink
        });
    }
    if !in_entry {
        return (name == "title" && feed.title.is_empty()).then_some(Field::FeedTitle);
    }
    match name.as_str() {
        "title" => Some(Field::Title),
        "guid" | "id" => Some(Field::Guid),
        "content:encoded" | "content" => Some(Field::Content),
        "description" | "summary" => Some(Field::Summary),
        "dc:creator" => Some(Field::Author),
        "pubdate" | "published" | "updated" | "dc:date" => Some(Field::Published),
        _ => None,
    }
}

/// Keeps the text of a field.
fn close(
    (field, text): (Field, String),
    (base, ends): (&Url, Instant),
    draft: &mut Option<Draft>,
    feed: &mut Feed,
) {
    let Some(draft) = draft else {
        match field {
            Field::FeedTitle => {
                feed.title = plain_line(&html_text(&text, ends), FEED_TITLE_MAX_CHARS);
            }
            Field::FeedLink if feed.site_url.is_empty() => {
                feed.site_url = keepable(base, text.trim()).unwrap_or_default();
            }
            _ => {}
        }
        return;
    };
    let keep = |kept: &mut String| {
        if kept.is_empty() {
            kept.clone_from(&text);
        }
    };
    match field {
        Field::Title => keep(&mut draft.title),
        Field::Link => keep(&mut draft.link),
        Field::Guid => keep(&mut draft.guid),
        // `content:encoded` and `content` before a `description` or a `summary`.
        Field::Content => draft.html = text,
        Field::Summary => keep(&mut draft.summary),
        Field::Author => keep(&mut draft.author),
        Field::Published => keep(&mut draft.published),
        Field::FeedTitle | Field::FeedLink => {}
    }
}

/// The entry of a draft, if it has an address the reader may keep; its HTML read until
/// `ends`.
fn entry(draft: &Draft, (base, ends): (&Url, Instant), site: &str) -> Option<NewReaderItem> {
    let url = keepable(base, &draft.link).or_else(|| {
        let guid = draft.guid.trim();
        guid.starts_with("http")
            .then(|| keepable(base, guid))
            .flatten()
    })?;
    let at = Url::parse(&url).ok()?;
    let html = if draft.html.trim().is_empty() {
        &draft.summary
    } else {
        &draft.html
    };
    let page = dom::parse_until(html, ends);
    let body = page.elements("body").first().copied().unwrap_or(0);
    let markdown = render(&page, &[body], &at, CONTENT_MAX_CHARS);
    let summary = if draft.summary.trim().is_empty() {
        page.text(body)
    } else {
        html_text(&draft.summary, ends)
    };
    let excerpt = plain_line(&summary, EXCERPT_MAX_CHARS);
    let mut title = plain_line(&html_text(&draft.title, ends), TITLE_MAX_CHARS);
    if title.is_empty() {
        title = plain_line(if excerpt.is_empty() { &url } else { &excerpt }, 80);
    }
    let published = draft.published.trim();
    let published_at = jiff::fmt::rfc2822::parse(published)
        .ok()
        .map(|at| at.timestamp().as_millisecond())
        .filter(|millis| (0..=253_402_300_799_999).contains(millis))
        .or_else(|| timestamp(published));
    Some(NewReaderItem {
        canonical_url: url.clone(),
        url,
        title,
        site_name: plain_line(site, BYLINE_MAX_CHARS),
        author: plain_line(&html_text(&draft.author, ends), BYLINE_MAX_CHARS),
        excerpt,
        reading_minutes: reading_minutes(&markdown),
        content_markdown: markdown,
        published_at,
        tags: Vec::new(),
    })
}

/// The text of what may be HTML, read until `ends`: of a title written as HTML, its text;
/// of plain text, the text.
fn html_text(text: &str, ends: Instant) -> String {
    if !text.contains('<') && !text.contains('&') {
        return text.to_owned();
    }
    let page = dom::parse_until(text, ends);
    let body = page.elements("body").first().copied().unwrap_or(0);
    page.text(body)
}
