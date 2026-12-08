//! Reconstructs sanitized HTML fragments from Atom `type="xhtml"` elements for html5ever.

use quick_xml::XmlVersion;
use quick_xml::events::BytesStart;

/// HTML void elements that must not emit a closing tag.
const VOID_HTML: [&str; 14] = [
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source",
    "track", "wbr",
];

/// Local name (after any XML namespace prefix), lowercased if ASCII-identifier-safe.
fn xhtml_name(raw: &[u8]) -> Option<String> {
    let raw = raw
        .iter()
        .rposition(|&byte| byte == b':')
        .map_or(raw, |colon| &raw[colon + 1..]);
    let name = String::from_utf8_lossy(raw).to_ascii_lowercase();
    (!name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')))
    .then_some(name)
}

pub(super) fn push_open(out: &mut String, start: &BytesStart<'_>) {
    let _ = write_open(out, start);
}

pub(super) fn push_empty(out: &mut String, start: &BytesStart<'_>) {
    if let Some(tag) = write_open(out, start)
        && !VOID_HTML.contains(&tag.as_str())
    {
        out.push_str("</");
        out.push_str(&tag);
        out.push('>');
    }
}

fn write_open(out: &mut String, start: &BytesStart<'_>) -> Option<String> {
    let tag = xhtml_name(start.name().as_ref())?;
    out.push('<');
    out.push_str(&tag);
    for attr in start.attributes().flatten() {
        let key = String::from_utf8_lossy(attr.key.as_ref()).to_ascii_lowercase();
        if key == "xmlns" || key.starts_with("xmlns:") {
            continue;
        }
        let Some(attr_name) = xhtml_name(attr.key.as_ref()) else {
            continue;
        };
        if let Ok(value) = attr.normalized_value(XmlVersion::Implicit1_0) {
            out.push(' ');
            out.push_str(&attr_name);
            out.push_str("=\"");
            push_escaped(out, &value);
            out.push('"');
        }
    }
    out.push('>');
    Some(tag)
}

pub(super) fn push_end(out: &mut String, raw_name: &[u8]) {
    if let Some(tag) = xhtml_name(raw_name)
        && !VOID_HTML.contains(&tag.as_str())
    {
        out.push_str("</");
        out.push_str(&tag);
        out.push('>');
    }
}

pub(super) fn push_escaped(out: &mut String, text: &str) {
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(c),
        }
    }
}
