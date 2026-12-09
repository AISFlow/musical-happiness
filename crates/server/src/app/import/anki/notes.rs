//! An Anki card's two sides as FSRS keeps them: plain text, from the fields its note
//! type's template names (a cloze card's own field, `{{c1::…}}` kept), the field's HTML
//! read as text (a line break where a block ends, entities resolved, scripts and styles
//! left out), and each picture or sound it names written as a marker with its media's
//! name. Every walk here is a single pass over its text, never a recursion.

use std::fmt::Write as _;

use super::collection::NoteType;

/// The most characters of a template read.
const MAX_TEMPLATE_CHARS: usize = 64 * 1024;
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
    let front_names = field_names(question);
    let front: Vec<&Side> = front_names.iter().filter_map(|name| field(name)).collect();
    let back: Vec<&Side> = field_names(answer)
        .iter()
        .filter(|name| !front_names.contains(name))
        .filter_map(|name| field(name))
        .collect();
    if front.is_empty() {
        return (side_of(fields.first()), side_of(fields.get(1)));
    }
    (joined(&front), joined(&back))
}

/// Each field of a note read as text once, for all of its cards: at most `max_chars` of
/// it (what a side keeps; past that a card's side is cut anyway) and its first medium,
/// so that many cards of one large note cost what the note does.
pub(crate) fn note_sides(fields: &[String], max_chars: usize) -> Vec<Side> {
    fields
        .iter()
        .map(|html| {
            let mut side = field_text(html);
            if let Some((cut, _)) = side.text.char_indices().nth(max_chars) {
                side.text.truncate(cut);
            }
            side.media.truncate(1);
            side
        })
        .collect()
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

/// The names of the fields a template shows, in order, each once: `{{Name}}`,
/// `{{text:Name}}`, `{{cloze:Name}}`; a section (`{{#Name}}`, `{{^Name}}`, `{{/Name}}`),
/// a comment and the template's own names (`{{FrontSide}}`) are none.
pub(crate) fn field_names(template: &str) -> Vec<String> {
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
        let name = inner.rsplit(':').next().unwrap_or(inner).trim();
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
        if rest.starts_with('<') {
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
        } else if let Some(sound) = rest.strip_prefix("[sound:").and_then(|s| s.split_once(']')) {
            if hidden.is_none() {
                let _ = write!(out, "[소리: {}]", sound.0.trim());
                side.media.push(sound.0.trim().to_owned());
            }
            rest = sound.1;
        } else {
            if hidden.is_none() {
                out.push('[');
            }
            rest = &rest[1..];
        }
    }
    side.text = tidy(&out);
    side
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
    let Some(end) = text.find(';').filter(|&end| end <= 12) else {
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
            field_names("{{#A}}{{text:A}}{{/A}} {{FrontSide}} {{ B }} {{!c}}"),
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
