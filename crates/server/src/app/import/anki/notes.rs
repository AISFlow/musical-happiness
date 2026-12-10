//! An Anki card's two sides as FSRS keeps them: plain text, from the fields its note
//! type's template names (a cloze card's own field, `{{c1::…}}` kept), the field's HTML
//! read as text (a line break where a block ends, entities resolved, scripts and styles
//! left out), and each picture or sound it names written as a marker with its media's
//! name. Every walk here is a single pass over its text, never a recursion, and looks
//! ahead a bounded window only: an entity's `;` within [`MAX_ENTITY_BYTES`], a sound's `]`
//! within [`MAX_SOUND_NAME_BYTES`]; a field is cut to [`MAX_FIELD_BYTES`] before it is
//! read, so that reading a note costs at most what the cut field does.

use std::fmt::Write as _;

use super::collection::{MAX_NOTE_BYTES, NoteType};

/// The most characters of a template read.
const MAX_TEMPLATE_CHARS: usize = 64 * 1024;
/// The most bytes of a field's HTML read: what a note's fields and tags may have.
const MAX_FIELD_BYTES: usize = MAX_NOTE_BYTES;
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

/// A side of a card: its text and the media files it names.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Side {
    pub(crate) text: String,
    pub(crate) media: Vec<String>,
}

/// The two sides of the card of template `ord` of a note of `kind` whose fields read as
/// `fields` ([`note_sides`]), and for a cloze card its cloze field's text.
pub(crate) fn card_sides(kind: &NoteType, fields: &[Side], ord: i64) -> (Side, Side) {
    let field = |name: &str| {
        kind.fields
            .iter()
            .position(|known| known == name)
            .and_then(|index| fields.get(index))
    };
    let template = if kind.cloze {
        kind.templates.first()
    } else {
        usize::try_from(ord)
            .ok()
            .and_then(|ord| kind.templates.get(ord))
    };
    let Some((question, answer)) = template else {
        return (side_of(fields.first()), side_of(fields.get(1)));
    };
    // A question's `{{type:Name}}` is a box to type the answer in: Name is the back's.
    let front_names = field_names(question, TypedAnswer::Hidden);
    let front: Vec<&Side> = front_names.iter().filter_map(|name| field(name)).collect();
    let back: Vec<&Side> = field_names(answer, TypedAnswer::Shown)
        .iter()
        .filter(|name| !front_names.contains(name))
        .filter_map(|name| field(name))
        .collect();
    if front.is_empty() {
        return (side_of(fields.first()), side_of(fields.get(1)));
    }
    (joined(&front), joined(&back))
}

/// Each field of a note read as text once, for all of its cards: its first
/// [`MAX_FIELD_BYTES`] read, at most `max_chars` of the text kept (what a side keeps; past
/// that a card's side is cut anyway) and the media it names, so that many cards of one
/// large note cost what the note does.
pub(crate) fn note_sides(fields: &[String], max_chars: usize) -> Vec<Side> {
    fields
        .iter()
        .map(|html| {
            let mut side = field_text(first_bytes(html, MAX_FIELD_BYTES));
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

fn joined(fields: &[&Side]) -> Side {
    let mut side = Side::default();
    for read in fields {
        if read.text.is_empty() {
            continue;
        }
        if !side.text.is_empty() {
            side.text.push('\n');
        }
        side.text.push_str(&read.text);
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

/// The names of the fields a template shows, in order, each once: `{{Name}}`,
/// `{{text:Name}}`, `{{cloze:Name}}`, and `{{type:Name}}` as `typed` says; a section
/// (`{{#Name}}`, `{{^Name}}`, `{{/Name}}`), a comment and the template's own names
/// (`{{FrontSide}}`) are none.
pub(crate) fn field_names(template: &str, typed: TypedAnswer) -> Vec<String> {
    let template: String = template.chars().take(MAX_TEMPLATE_CHARS).collect();
    let mut names = Vec::new();
    let mut rest = template.as_str();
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
        if name.is_empty() || SPECIAL.contains(&name) || names.iter().any(|n| n == name) {
            continue;
        }
        names.push(name.to_owned());
    }
    names
}

/// A field's HTML read as text, with the media it names.
pub(crate) fn field_text(html: &str) -> Side {
    let mut side = Side::default();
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
            hidden = read_tag(tag, hidden, &mut out, &mut side.media);
        } else if rest.starts_with('&') {
            let (text, used) = entity(rest);
            if hidden.is_none() {
                out.push_str(&text);
            }
            rest = &rest[used..];
        } else if let Some((name, after)) = sound(rest, &mut next_close) {
            if hidden.is_none() {
                let _ = write!(out, "[소리: {}]", name.trim());
                side.media.push(name.trim().to_owned());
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
    side.text = tidy(&out);
    side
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
    media: &mut Vec<String>,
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
                media.push(source);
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
mod tests {
    use super::*;

    fn basic() -> NoteType {
        NoteType {
            cloze: false,
            fields: vec!["Front".into(), "Back".into(), "Extra".into()],
            templates: vec![
                (
                    "{{Front}}".into(),
                    "{{FrontSide}}<hr id=answer>{{Back}}<br>{{#Extra}}{{Extra}}{{/Extra}}".into(),
                ),
                ("{{Back}}".into(), "{{FrontSide}}<hr>{{Front}}".into()),
            ],
        }
    }

    #[test]
    fn a_template_names_its_fields_and_a_reversed_card_swaps_the_sides() {
        assert_eq!(
            field_names(
                "{{#A}}{{text:A}}{{/A}} {{FrontSide}} {{ B }} {{!c}}",
                TypedAnswer::Shown
            ),
            ["A", "B"]
        );
        let fields = note_sides(&["犬".into(), "dog".into(), String::new()], 100);
        let (front, back) = card_sides(&basic(), &fields, 0);
        assert_eq!((front.text.as_str(), back.text.as_str()), ("犬", "dog"));
        let (front, back) = card_sides(&basic(), &fields, 1);
        assert_eq!((front.text.as_str(), back.text.as_str()), ("dog", "犬"));
    }

    #[test]
    fn a_cloze_card_keeps_its_deletions_in_the_text() {
        let cloze = NoteType {
            cloze: true,
            fields: vec!["Text".into(), "Back Extra".into()],
            templates: vec![(
                "{{cloze:Text}}".into(),
                "{{cloze:Text}}<br>{{Back Extra}}".into(),
            )],
        };
        let fields = note_sides(
            &[
                "{{c1::Seoul}} is the capital of {{c2::Korea::country}}".into(),
                "Asia".into(),
            ],
            100,
        );
        let (front, back) = card_sides(&cloze, &fields, 1);
        assert_eq!(
            front.text,
            "{{c1::Seoul}} is the capital of {{c2::Korea::country}}"
        );
        assert_eq!(back.text, "Asia");
    }

    #[test]
    fn a_typed_answer_is_the_backs_and_shows_nothing_on_the_question() {
        let typed = NoteType {
            cloze: false,
            fields: vec!["Front".into(), "Back".into()],
            templates: vec![(
                "{{Front}}\n\n{{type:Back}}".into(),
                "{{Front}}\n\n<hr id=answer>\n\n{{type:Back}}".into(),
            )],
        };
        let fields = note_sides(&["犬".into(), "dog".into()], 100);
        let (front, back) = card_sides(&typed, &fields, 0);
        assert_eq!((front.text.as_str(), back.text.as_str()), ("犬", "dog"));
        assert_eq!(
            field_names("{{type:cloze:Text}}{{cloze:Text}}", TypedAnswer::Hidden),
            ["Text"]
        );
    }

    #[test]
    fn a_field_without_its_ends_reads_in_linear_time() {
        // Quadratic, either would take a minute or more; linear, well under a second.
        for field in ["&".repeat(1 << 20), "[sound:".repeat(300_000)] {
            let started = std::time::Instant::now();
            let side = field_text(&field);
            let took = started.elapsed();
            assert!(
                took < std::time::Duration::from_secs(5),
                "{took:?} for {} bytes",
                field.len()
            );
            assert_eq!(side.text.len(), field.len());
        }
        assert_eq!(field_text("<div>x < 5 <b>y</b></div>").text, "x < 5 y");
        let side = field_text("[sound:a.mp3][sound:b.mp3 &x &#65; &#x1F600;");
        assert_eq!(side.text, "[소리: a.mp3][sound:b.mp3 &x A 😀");
        assert_eq!(side.media, ["a.mp3"]);
    }

    #[test]
    fn a_field_is_cut_before_it_is_read() {
        let long = format!("{}TAIL", "x".repeat(MAX_FIELD_BYTES));
        let sides = note_sides(&[long], usize::MAX);
        assert_eq!(
            sides[0].text.len(),
            MAX_FIELD_BYTES,
            "cut before it is read"
        );
    }

    #[test]
    fn html_reads_as_text_with_media_markers_and_no_script() {
        let side = field_text(
            "<div>Hello&nbsp;&amp; <b>world</b></div><div><img src=\"cat&#46;jpg\"></div>[sound:meow.mp3]<script>alert(1)</script>&#0;&unknown; x",
        );
        assert_eq!(
            side.text,
            "Hello & world\n[이미지: cat.jpg]\n[소리: meow.mp3]&#0;&unknown; x"
        );
        assert_eq!(side.media, ["cat.jpg", "meow.mp3"]);
    }
}
