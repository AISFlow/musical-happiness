//! Confluence's storage format (the XHTML of a page's body in an XML export, with its
//! `ac:` and `ri:` elements) made ready for the HTML parser that reads every page
//! (`reader::dom`): HTML reads `<![CDATA[…]]>` as a comment and
//! `<ri:page …/>` (or `<time …/>`) as a tag left open, so each CDATA section becomes
//! its text escaped, and each element written empty, but those HTML reads closed, an
//! element opened and closed. HTML's named
//! entities (`&nbsp;`, which storage format writes) the parser reads as they are.

/// `storage` with its CDATA sections and empty elements as HTML reads them.
pub(crate) fn prepare_storage(storage: &str) -> String {
    let mut out = String::with_capacity(storage.len() + storage.len() / 16);
    let mut rest = storage;
    while let Some(at) = rest.find('<') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        if let Some(inner) = rest.strip_prefix("<![CDATA[") {
            let (end, after) = cdata_end(inner);
            escape_into(&inner[..end], &mut out);
            rest = &inner[after..];
            continue;
        }
        if rest.starts_with("<!--") {
            let end = rest.find("-->").map_or(rest.len(), |end| end + 3);
            out.push_str(&rest[..end]);
            rest = &rest[end..];
            continue;
        }
        let Some(tag_end) = tag_end(rest) else {
            out.push_str(rest);
            return out;
        };
        let tag = &rest[..tag_end];
        if let Some(name) = written_empty(tag) {
            out.push_str(tag[..tag.len() - 2].trim_end());
            out.push_str("></");
            out.push_str(name);
            out.push('>');
        } else {
            out.push_str(tag);
        }
        rest = &rest[tag_end..];
    }
    out.push_str(rest);
    out
}

/// Where the text of a CDATA section (`inner`, after its `<![CDATA[`) ends, and where
/// what follows it begins. `]]>` ends it; so does `]] >` where an end tag follows, as
/// Confluence's XML export writes the end of a section held within its own CDATA. Code
/// such as `m[i[0]] > 1` goes on. Only the section itself is looked through, once: the
/// white space after one `]] >` ends before the next `]` begins.
fn cdata_end(inner: &str) -> (usize, usize) {
    for (at, _) in inner.match_indices(']') {
        let rest = &inner[at..];
        if rest.starts_with("]]>") {
            return (at, at + 3);
        }
        if rest.starts_with("]] >") && inner[at + 4..].trim_start().starts_with("</") {
            return (at, at + 4);
        }
    }
    (inner.len(), inner.len())
}

/// Where the tag that opens `text` ends, after its `>`, its quoted values passed over.
fn tag_end(text: &str) -> Option<usize> {
    let mut quote: Option<char> = None;
    for (at, letter) in text.char_indices().skip(1) {
        match quote {
            Some(open) => {
                if letter == open {
                    quote = None;
                }
            }
            None if matches!(letter, '"' | '\'') => quote = Some(letter),
            None if letter == '>' => return Some(at + 1),
            None => {}
        }
    }
    None
}

/// HTML's elements that hold nothing, which it reads closed however they are written.
const VOID: [&str; 14] = [
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source",
    "track", "wbr",
];

/// The name of an element written empty (`<…/>`) that HTML would read as left open:
/// any but [`VOID`]'s.
fn written_empty(tag: &str) -> Option<&str> {
    if !tag.ends_with("/>") || tag.starts_with("</") || tag.starts_with("<!") {
        return None;
    }
    let name = tag[1..]
        .split(|letter: char| letter.is_whitespace() || letter == '/' || letter == '>')
        .next()?;
    let known = !name.is_empty()
        && name.chars().all(|letter| {
            letter.is_ascii_alphanumeric() || matches!(letter, ':' | '-' | '_' | '.')
        });
    (known && !VOID.iter().any(|void| void.eq_ignore_ascii_case(name))).then_some(name)
}

fn escape_into(text: &str, out: &mut String) {
    for letter in text.chars() {
        match letter {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(letter),
        }
    }
}
