//! Links of a body by title, and the text a link takes the place of.
//!
//! A body names a note by its identifier (the node `reference`). Before the note is
//! there, a body names it by its title in its text, as a vault of notes does:
//! `[[Title]]`, `[[Title|shown]]`, `[[Title#heading]]`. Such a link is text and nothing
//! else; [`wiki_link_titles`] reads the titles of a body's, and [`link_titled`] puts a
//! reference in its place once the note is there. `![[…]]`, which shows a note in
//! another, is not a link here. What is code, or already a link, is never read.

use std::collections::HashSet;

use serde_json::{Map, Value, json};

use super::frontmatter::name_key;
use crate::body::Body;
use crate::id::is_id;

/// The most titles of one body that are kept as links waiting for their note.
pub const WIKI_LINKS_MAX: usize = 200;

/// The longest title a link by title names, in characters.
pub const WIKI_LINK_TITLE_MAX_CHARS: usize = 200;

/// The titles the body links to by title, each once whatever the case of its letters,
/// in the order they come, at most [`WIKI_LINKS_MAX`].
#[must_use]
pub fn wiki_link_titles(body: &Body) -> Vec<String> {
    let mut titles = Vec::new();
    let mut seen = HashSet::new();
    each_textblock(body.document(), &mut |content| {
        for run in runs(content) {
            for link in links_in(&run) {
                if titles.len() < WIKI_LINKS_MAX && seen.insert(name_key(&link.title)) {
                    titles.push(link.title);
                }
            }
        }
    });
    titles
}

/// The body with a reference to `target_id` in the place of each link by `title` (whatever
/// the case of its letters) that one text holds whole; `None` where it has none.
#[must_use]
pub fn link_titled(body: &Body, title: &str, target_id: &str) -> Option<Body> {
    let wanted = name_key(title.trim());
    rewrite(body, target_id, &mut |text| {
        links_in(text)
            .into_iter()
            .filter(|link| name_key(&link.title) == wanted)
            .map(|link| link.span)
            .collect()
    })
}

/// The body with a reference to `target_id` in the place of the first mention of `term`
/// that no link holds: a link by title of it if there is one ([`link_titled`]), else the
/// first text that is `term`, its ASCII letters of either case and, where `term` begins
/// or ends with an ASCII letter or digit, not part of a longer word there. `None` where
/// the body has no such text.
#[must_use]
pub fn link_mention(body: &Body, term: &str, target_id: &str) -> Option<Body> {
    let term = term.trim();
    if term.is_empty() {
        return None;
    }
    if let Some(linked) = link_titled(body, term, target_id) {
        return Some(linked);
    }
    let mut done = false;
    rewrite(body, target_id, &mut |text| {
        if done {
            return Vec::new();
        }
        let found = find_mention(text, term);
        done = found.is_some();
        found.into_iter().collect()
    })
}

/// Where `term` first stands in `text` outside a link by title, by bytes.
pub fn find_mention(text: &str, term: &str) -> Option<(usize, usize)> {
    let folded = text.to_ascii_lowercase();
    let wanted = term.to_ascii_lowercase();
    let held: Vec<(usize, usize)> = brackets_in(text);
    let word = |c: Option<char>| c.is_some_and(|c| c.is_ascii_alphanumeric());
    let mut from = 0;
    while let Some(found) = folded.get(from..)?.find(&wanted) {
        let start = from + found;
        let end = start + wanted.len();
        let bounded = (!word(term.chars().next()) || !word(text[..start].chars().next_back()))
            && (!word(term.chars().next_back()) || !word(text[end..].chars().next()));
        if bounded && !held.iter().any(|(s, e)| start < *e && end > *s) {
            return Some((start, end));
        }
        from = start + text[start..].chars().next().map_or(1, char::len_utf8);
    }
    None
}

/// A link by title in a text: what it names, and where it stands, by bytes.
struct TitleLink {
    title: String,
    span: (usize, usize),
}

/// The links by title of a text, in order.
fn links_in(text: &str) -> Vec<TitleLink> {
    let mut links = Vec::new();
    for (start, end) in brackets_in(text) {
        if text[..start].ends_with('!') {
            continue;
        }
        let inner = &text[start + 2..end - 2];
        let named = inner.split('|').next().unwrap_or_default();
        let title = named.split(['#', '^']).next().unwrap_or_default().trim();
        if !title.is_empty() && title.chars().count() <= WIKI_LINK_TITLE_MAX_CHARS && !is_id(title)
        {
            links.push(TitleLink {
                title: title.to_owned(),
                span: (start, end),
            });
        }
    }
    links
}

/// Every `[[…]]` of a text whose inside holds no bracket and no line break, by bytes,
/// the brackets included.
fn brackets_in(text: &str) -> Vec<(usize, usize)> {
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(open) = text[from..].find("[[") {
        let start = from + open;
        let inside = start + 2;
        match text[inside..].find(['[', ']', '\n']) {
            Some(close) if close > 0 && text[inside + close..].starts_with("]]") => {
                found.push((start, inside + close + 2));
                from = inside + close + 2;
            }
            // A `[` is one byte: the next `[[` may start at the second.
            Some(_) => from = start + 1,
            None => break,
        }
    }
    found
}

/// Calls `f` with the inline content of each block of text of the document, but not of
/// code.
fn each_textblock(node: &Value, f: &mut impl FnMut(&[Value])) {
    if node.get("type").and_then(Value::as_str) == Some("codeBlock") {
        return;
    }
    let Some(children) = node.get("content").and_then(Value::as_array) else {
        return;
    };
    if children.iter().any(is_text) {
        f(children);
        return;
    }
    for child in children {
        each_textblock(child, f);
    }
}

fn is_text(node: &Value) -> bool {
    node.get("type").and_then(Value::as_str) == Some("text")
}

/// Whether a text node is code or a link already, which no link by title is read in.
fn is_held(node: &Value) -> bool {
    node.get("marks")
        .and_then(Value::as_array)
        .is_some_and(|marks| {
            marks.iter().any(|mark| {
                matches!(
                    mark.get("type").and_then(Value::as_str),
                    Some("code" | "link")
                )
            })
        })
}

/// The texts of an inline content as a reader reads them on: the text of the nodes
/// next to each other that are neither code nor a link, each run ending at anything
/// else.
fn runs(content: &[Value]) -> Vec<String> {
    let mut runs = vec![String::new()];
    for node in content {
        match node.get("text").and_then(Value::as_str) {
            Some(text) if is_text(node) && !is_held(node) => {
                runs.last_mut()
                    .unwrap_or_else(|| unreachable!("runs starts with one"))
                    .push_str(text);
            }
            _ => runs.push(String::new()),
        }
    }
    runs.retain(|run| !run.is_empty());
    runs
}

/// The body with each span `find` gives of a text node (neither code nor a link) put
/// in the place of by a reference to `target_id`; `None` where it gave none.
fn rewrite(
    body: &Body,
    target_id: &str,
    find: &mut impl FnMut(&str) -> Vec<(usize, usize)>,
) -> Option<Body> {
    let mut document = body.document().clone();
    let mut changed = false;
    rewrite_node(&mut document, target_id, find, &mut changed);
    if !changed {
        return None;
    }
    Body::parse(document).ok().flatten()
}

fn rewrite_node(
    node: &mut Value,
    target_id: &str,
    find: &mut impl FnMut(&str) -> Vec<(usize, usize)>,
    changed: &mut bool,
) {
    if node.get("type").and_then(Value::as_str) == Some("codeBlock") {
        return;
    }
    let Some(children) = node.get_mut("content").and_then(Value::as_array_mut) else {
        return;
    };
    if !children.iter().any(is_text) {
        for child in children.iter_mut() {
            rewrite_node(child, target_id, find, changed);
        }
        return;
    }
    let mut written = Vec::with_capacity(children.len());
    for child in children.drain(..) {
        let spans = match child.get("text").and_then(Value::as_str) {
            Some(text) if is_text(&child) && !is_held(&child) => find(text),
            _ => Vec::new(),
        };
        if spans.is_empty() {
            written.push(child);
            continue;
        }
        *changed = true;
        let text = child
            .get("text")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let marks = child.get("marks").cloned();
        let mut at = 0;
        for (start, end) in spans {
            push_text(&mut written, &text[at..start], marks.as_ref());
            written.push(json!({"type": "reference", "attrs": {"id": target_id}}));
            at = end;
        }
        push_text(&mut written, &text[at..], marks.as_ref());
    }
    *children = written;
}

fn push_text(into: &mut Vec<Value>, text: &str, marks: Option<&Value>) {
    if text.is_empty() {
        return;
    }
    let mut node = Map::new();
    node.insert("type".into(), "text".into());
    node.insert("text".into(), text.into());
    if let Some(marks) = marks {
        node.insert("marks".into(), marks.clone());
    }
    into.push(Value::Object(node));
}

#[cfg(test)]
mod tests {
    use super::*;

    const TARGET: &str = "01900000-0000-7000-8000-000000000001";

    fn body(content: &Value) -> Body {
        Body::parse(json!({"type": "doc", "content": content}))
            .expect("a body")
            .expect("not empty")
    }

    fn paragraph(text: &str) -> Value {
        json!({"type": "paragraph", "content": [{"type": "text", "text": text}]})
    }

    #[test]
    fn titles_are_read_outside_code_and_embeds() {
        let read = body(&json!([
            paragraph("See [[Ledger]], [[ledger|the books]] and [[Plan#Goals]]; ![[Shown]]."),
            {"type": "paragraph", "content": [
                {"type": "text", "text": "[[Coded]]", "marks": [{"type": "code"}]},
                {"type": "text", "text": " [[Broken [x]]] [[]] [[ Spaced ]]"},
            ]},
            {"type": "codeBlock", "content": [{"type": "text", "text": "[[Fenced]]"}]},
        ]));
        assert_eq!(wiki_link_titles(&read), ["Ledger", "Plan", "Spaced"]);
    }

    #[test]
    fn a_title_link_becomes_a_reference_with_the_text_around_it() {
        let read = body(&json!([paragraph(
            "a [[LEDGER|x]] b [[Other]] c [[ledger]]"
        )]));
        let linked = link_titled(&read, "Ledger", TARGET).expect("linked");
        let content = &linked.document()["content"][0]["content"];
        assert_eq!(content.as_array().map(Vec::len), Some(4), "{content}");
        assert_eq!(content[1]["attrs"]["id"], TARGET);
        assert_eq!(content[2]["text"], " b [[Other]] c ");
        assert_eq!(content[3]["type"], "reference");
        assert_eq!(wiki_link_titles(&linked), ["Other"]);
        assert!(link_titled(&read, "Nothing", TARGET).is_none());
    }

    #[test]
    fn a_mention_is_the_first_whole_word_outside_links() {
        let read = body(&json!([paragraph("Planet [[Plan B]] the plan, Plan")]));
        let linked = link_mention(&read, "Plan", TARGET).expect("linked");
        let content = &linked.document()["content"][0]["content"];
        assert_eq!(content[0]["text"], "Planet [[Plan B]] the ");
        assert_eq!(content[1]["type"], "reference");
        assert_eq!(content[2]["text"], ", Plan");
        assert_eq!(find_mention("회계는 끝", "회계"), Some((0, 6)));
        assert!(link_mention(&read, "absent", TARGET).is_none());
    }
}
