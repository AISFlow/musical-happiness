//! An Anki card's two sides as FSRS keeps them: plain text, from the fields its note
//! type's template names (a cloze card's own field, `{{c1::…}}` kept), the field's HTML
//! read as text (a line break where a block ends, entities resolved, scripts and styles
//! left out), and each picture or sound it names written as a marker with its media's
//! name. Every walk here is a single pass over its text, never a recursion, and looks
//! ahead a bounded window only: an entity's `;` within [`MAX_ENTITY_BYTES`], a sound's `]`
//! within [`MAX_SOUND_NAME_BYTES`]; a field is cut to [`MAX_FIELD_BYTES`] before it is
//! read, so that reading a note costs at most what the cut field does.
//!
//! The child reads each field of a note as text once ([`note_sides`]), keeping what a
//! card keeps of it, and each template once, as the places of the fields it shows
//! ([`Template::of`]); the parent puts a card's sides together from them
//! ([`card_sides`]), at the cost of the fields a card shows.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;

use crate::collection::{NoteType, Side, Template};

/// The most characters of a template read.
const MAX_TEMPLATE_CHARS: usize = 64 * 1024;
/// The most bytes of a field's HTML read: what a note's fields and tags may have.
const MAX_FIELD_BYTES: usize = 256 * 1024;
/// The most bytes of a side's text put together from its fields: a side keeps
/// `FSRS_CARD_TEXT_MAX_CHARS` characters of up to four bytes, so that many fields of a
/// note cost a card no more than its side keeps.
const MAX_JOINED_BYTES: usize = fvoci_model::fsrs::FSRS_CARD_TEXT_MAX_CHARS * 4;
/// The longest name of a medium kept: a longer one is no name a file may have
/// (`fvoci_model::MAX_SENT_FILENAME_BYTES`), and is left out of the field's media.
pub(crate) const MAX_MEDIUM_NAME_BYTES: usize = fvoci_model::MAX_SENT_FILENAME_BYTES;
/// The most bytes of an entity, `&` and `;` included (`&#x10FFFF;` is 10).
const MAX_ENTITY_BYTES: usize = 13;
/// The most bytes of a sound's name looked through for its `]`.
const MAX_SOUND_NAME_BYTES: usize = 512;
/// The names a template uses that are no field of the note.
const SPECIAL: [&str; 7] = [
    "FrontSide",
    "Tags",
    "Deck",
    "Subdeck",
    "Card",
    "Type",
    "CardFlag",
];

/// The two sides of the card of template `ord` of a note of `kind` whose fields read as
/// `fields` (`note_sides`), and for a cloze card its cloze field's text: the fields its
/// template shows ([`Template`]), so that a card costs what they do. A card whose
/// template shows none of the note's fields has its first two.
#[must_use]
pub fn card_sides(kind: &NoteType, fields: &[Side], ord: i64) -> (Side, Side) {
    let template = if kind.cloze {
        kind.templates.first()
    } else {
        usize::try_from(ord)
            .ok()
            .and_then(|ord| kind.templates.get(ord))
    };
    let shown = |places: &[usize]| -> Vec<&Side> {
        places
            .iter()
            .filter_map(|&place| fields.get(place))
            .collect()
    };
    let front = template.map(|template| shown(&template.front));
    let Some(front) = front.filter(|front| !front.is_empty()) else {
        return (side_of(fields.first()), side_of(fields.get(1)));
    };
    let back = template.map_or_default(|template| shown(&template.back));
    (joined(&front), joined(&back))
}

impl Template {
    /// The template whose question and answer formats are `question` and `answer`, of a
    /// note type whose fields are named `fields`: each format read once, in one pass,
    /// each name looked up among the fields as it comes, so that a name of no field
    /// costs nothing after it and the template keeps no more places than the fields.
    /// A question's `{{type:Name}}` is a box to type the answer in: Name is the back's.
    #[must_use]
    pub(crate) fn of(question: &str, answer: &str, fields: &[String]) -> Self {
        let mut places: HashMap<&str, usize> = HashMap::with_capacity(fields.len());
        for (place, name) in fields.iter().enumerate() {
            places.entry(name.as_str()).or_insert(place);
        }
        let front = shown_fields(question, &places, TypedAnswer::Hidden);
        let back = shown_fields(answer, &places, TypedAnswer::Shown)
            .into_iter()
            .filter(|place| !front.contains(place))
            .collect();
        Self { front, back }
    }
}

/// Each field of a note read as text once, for all of its cards: its first
/// [`MAX_FIELD_BYTES`] read, at most `max_chars` of the text kept (what a side keeps; past
/// that a card's side is cut anyway) and the first `max_media` media it names, each once
/// (one more than a card shows: a card shows the first of its fields' in order), so that
/// many cards of one large note cost what the note does.
#[must_use]
pub(crate) fn note_sides(fields: &[&str], max_chars: usize, max_media: usize) -> Vec<Side> {
    fields
        .iter()
        .map(|html| {
            let mut side = field_text(first_bytes(html, MAX_FIELD_BYTES), max_media);
            if let Some((cut, _)) = side.text.char_indices().nth(max_chars) {
                side.text.truncate(cut);
            }
            side
        })
        .collect()
}

/// The longest start of `text` of at most `most` bytes that ends on a character.
fn first_bytes(text: &str, most: usize) -> &str {
    if text.len() <= most {
        return text;
    }
    let mut end = most;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

fn side_of(field: Option<&Side>) -> Side {
    field.cloned().unwrap_or_default()
}

/// The fields of a side, one after another: their text, up to [`MAX_JOINED_BYTES`] (more
/// than a card's side keeps, which the caller cuts), and all their media.
fn joined(fields: &[&Side]) -> Side {
    let mut side = Side::default();
    for read in fields {
        if read.text.is_empty() {
            continue;
        }
        if side.text.len() < MAX_JOINED_BYTES {
            if !side.text.is_empty() {
                side.text.push('\n');
            }
            side.text.push_str(&read.text);
        }
        side.media.extend(read.media.iter().cloned());
    }
    side
}

/// What a template's `{{type:Name}}` shows of Name: nothing on a question (a box to type
/// the answer in), the field on an answer (the answer, beside what was typed).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TypedAnswer {
    Hidden,
    Shown,
}

/// The places among the fields (`places`, by name) of those a template shows, in order,
/// each once: `{{Name}}`, `{{text:Name}}`, `{{cloze:Name}}`, and `{{type:Name}}` as
/// `typed` says; a section (`{{#Name}}`, `{{^Name}}`, `{{/Name}}`), a comment, the
/// template's own names (`{{FrontSide}}`) and a name of no field are none. Its first
/// [`MAX_TEMPLATE_CHARS`] are read, once.
pub(crate) fn shown_fields(
    template: &str,
    places: &HashMap<&str, usize>,
    typed: TypedAnswer,
) -> Vec<usize> {
    let template = template
        .char_indices()
        .nth(MAX_TEMPLATE_CHARS)
        .map_or(template, |(cut, _)| &template[..cut]);
    let mut shown = Vec::new();
    let mut rest = template;
    while let Some(open) = rest.find("{{") {
        let after = &rest[open + 2..];
        let Some(close) = after.find("}}") else {
            break;
        };
        let inner = after[..close].trim();
        rest = &after[close + 2..];
        if inner.starts_with(['#', '^', '/', '!']) {
            continue;
        }
        let mut parts = inner.rsplit(':');
        let name = parts.next().unwrap_or(inner).trim();
        if typed == TypedAnswer::Hidden && parts.any(|filter| filter.trim() == "type") {
            continue;
        }
        if SPECIAL.contains(&name) {
            continue;
        }
        // A place is pushed once: there are no more of them than fields.
        if let Some(&place) = places.get(name)
            && !shown.contains(&place)
        {
            shown.push(place);
        }
    }
    shown
}

/// A field's HTML read as text, with the first `max_media` media it names, each once.
pub(crate) fn field_text(html: &str, max_media: usize) -> Side {
    let mut media = Media::new(max_media);
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    let mut hidden: Option<&'static str> = None;
    let mut next_close = NextClose::default();
    while !rest.is_empty() {
        let Some(open) = rest.find(['<', '&', '[']) else {
            if hidden.is_none() {
                out.push_str(rest);
            }
            break;
        };
        if hidden.is_none() {
            out.push_str(&rest[..open]);
        }
        rest = &rest[open..];
        // A tag begins `<` with a letter, `/`, `!` or `?`; `x < 5` is text.
        let tag_begins =
            rest[1..].starts_with(|c: char| c.is_ascii_alphabetic() || "/!?".contains(c));
        if rest.starts_with('<') && tag_begins {
            let end = rest.find('>').map_or(rest.len(), |at| at + 1);
            let tag = &rest[..end];
            rest = &rest[end..];
            hidden = read_tag(tag, hidden, &mut out, &mut media);
        } else if rest.starts_with('&') {
            let (text, used) = entity(rest);
            if hidden.is_none() {
                out.push_str(&text);
            }
            rest = &rest[used..];
        } else if let Some((name, after)) = sound(rest, &mut next_close) {
            if hidden.is_none() {
                let _ = write!(out, "[소리: {}]", name.trim());
                media.push(name.trim());
            }
            rest = after;
        } else {
            // A `<` that begins no tag, or a `[` that begins no sound: ASCII, one byte.
            if hidden.is_none() {
                out.push_str(&rest[..1]);
            }
            rest = &rest[1..];
        }
    }
    Side {
        text: tidy(&out),
        media: media.names,
    }
}

/// The media a field names, each once, the first so many of them.
struct Media {
    names: Vec<String>,
    seen: HashSet<String>,
    most: usize,
}

impl Media {
    fn new(most: usize) -> Self {
        Self {
            names: Vec::new(),
            seen: HashSet::new(),
            most,
        }
    }

    /// Keeps `name` if it is new, no longer than a file's name may be sent, and fewer
    /// than the most are kept.
    fn push(&mut self, name: &str) {
        if self.names.len() < self.most
            && name.len() <= MAX_MEDIUM_NAME_BYTES
            && self.seen.insert(name.to_owned())
        {
            self.names.push(name.to_owned());
        }
    }
}

/// The name of the `[sound:name]` `text` begins with and the text after it, its `]`
/// looked for within [`MAX_SOUND_NAME_BYTES`].
fn sound<'a>(text: &'a str, next_close: &mut NextClose) -> Option<(&'a str, &'a str)> {
    let after = text.strip_prefix("[sound:")?;
    let close = next_close.within(after, MAX_SOUND_NAME_BYTES)?;
    Some((&after[..close], &after[close + 1..]))
}

/// The next `]` of a field, by how many bytes are left after it: found once from where a
/// sound begins and kept while it lies ahead, so that no stretch of the field is looked
/// through twice, however many `[sound:` come before it.
#[derive(Debug, Default, Clone, Copy)]
enum NextClose {
    /// Not looked for yet.
    #[default]
    Unknown,
    /// This many bytes of the field are left after it.
    At(usize),
    /// No `]` is left in the field.
    Gone,
}

impl NextClose {
    /// Where in `text` (a suffix of the field) the next `]` is, if within `most` bytes.
    fn within(&mut self, text: &str, most: usize) -> Option<usize> {
        let ahead = |left: usize| text.len().checked_sub(left + 1);
        let stale = match *self {
            Self::Unknown => true,
            Self::At(left) => ahead(left).is_none(),
            Self::Gone => false,
        };
        if stale {
            *self = text
                .find(']')
                .map_or(Self::Gone, |at| Self::At(text.len() - at - 1));
        }
        let Self::At(left) = *self else {
            return None;
        };
        let at = ahead(left)?;
        (at <= most).then_some(at)
    }
}

/// Reads one tag: a line break where a block ends, an image's marker, and whether the
/// text that follows is hidden (in a script or a style) until its end tag.
fn read_tag(
    tag: &str,
    hidden: Option<&'static str>,
    out: &mut String,
    media: &mut Media,
) -> Option<&'static str> {
    let inner = tag.trim_start_matches('<').trim_end_matches('>').trim();
    let closing = inner.starts_with('/');
    let name: String = inner
        .trim_start_matches('/')
        .chars()
        .take_while(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect();
    if let Some(open) = hidden {
        return (!(closing && name == open)).then_some(open);
    }
    match name.as_str() {
        "script" if !closing => return Some("script"),
        "style" if !closing => return Some("style"),
        "br" => out.push('\n'),
        "div" | "p" | "li" | "tr" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
            if !out.is_empty() && !out.ends_with('\n') {
                out.push('\n');
            }
        }
        "img" if !closing => {
            if let Some(source) = attribute(inner, "src") {
                let _ = write!(out, "[이미지: {source}]");
                media.push(&source);
            }
        }
        _ => {}
    }
    None
}

/// The value of attribute `name` of a tag's inside, quoted or not.
fn attribute(inner: &str, name: &str) -> Option<String> {
    let lower = inner.to_ascii_lowercase();
    let mut from = 0;
    while let Some(found) = lower[from..].find(name) {
        let at = from + found;
        from = at + name.len();
        let before = lower[..at].chars().last();
        let rest = lower[from..].trim_start();
        if !before.is_some_and(char::is_whitespace) || !rest.starts_with('=') {
            continue;
        }
        let value = inner[inner.len() - rest.len() + 1..].trim_start();
        let value = match value.chars().next() {
            Some(quote @ ('"' | '\'')) => value[1..].split(quote).next().unwrap_or_default(),
            _ => value
                .split(|c: char| c.is_whitespace() || c == '/')
                .next()
                .unwrap_or_default(),
        };
        let (decoded, _) = entity_all(value);
        let decoded = decoded.trim().to_owned();
        return (!decoded.is_empty()).then_some(decoded);
    }
    None
}

/// The text of one entity at the start of `text` and the bytes it used; an `&` that
/// begins none is itself.
fn entity(text: &str) -> (String, usize) {
    let Some(end) = text
        .bytes()
        .take(MAX_ENTITY_BYTES)
        .position(|byte| byte == b';')
    else {
        return ("&".to_owned(), 1);
    };
    let name = &text[1..end];
    let resolved = match name {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" | "#39" => Some('\''),
        "nbsp" => Some(' '),
        _ => name.strip_prefix('#').and_then(|number| {
            let code = match number.strip_prefix(['x', 'X']) {
                Some(hex) => u32::from_str_radix(hex, 16).ok(),
                None => number.parse().ok(),
            };
            code.and_then(char::from_u32).filter(|c| *c != '\0')
        }),
    };
    resolved.map_or_else(|| ("&".to_owned(), 1), |c| (c.to_string(), end + 1))
}

fn entity_all(text: &str) -> (String, usize) {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        let (resolved, used) = entity(&rest[at..]);
        out.push_str(&resolved);
        rest = &rest[at + used..];
    }
    out.push_str(rest);
    (out, text.len())
}

/// Text with its lines trimmed, runs of spaces made one, and at most one empty line in a
/// row, without control characters but line breaks and tabs.
fn tidy(text: &str) -> String {
    let mut lines: Vec<String> = Vec::new();
    for line in text.lines() {
        let line: String = line
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .chars()
            .filter(|c| !c.is_control())
            .collect();
        if line.is_empty() && lines.last().is_none_or(String::is_empty) {
            continue;
        }
        lines.push(line);
    }
    while lines.last().is_some_and(String::is_empty) {
        lines.pop();
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests;
