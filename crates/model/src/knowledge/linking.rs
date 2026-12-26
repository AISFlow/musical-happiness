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
    each_textblock(&body.document().0, &mut |content| {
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
/// the case of its letters) outside code and links; `None` where it has none.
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

/// The first mention of `term` in the body that [`link_mention`] can replace (outside
/// code blocks, inline code, links, formulas and `[[…]]`), returning the contiguous run
/// holding it and the byte span of the mention within that run.
#[must_use]
pub fn find_body_mention(body: &Body, term: &str) -> Option<(String, (usize, usize))> {
    let term = term.trim();
    if term.is_empty() {
        return None;
    }
    let mut found = None;
    each_textblock(&body.document().0, &mut |content| {
        if found.is_some() {
            return;
        }
        for run in runs(content) {
            if let Some(span) = find_mention(&run, term) {
                found = Some((run, span));
                return;
            }
        }
    });
    found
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
    rewrite_node(&mut document.0, target_id, find, &mut changed);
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
    let mut run: Vec<Value> = Vec::new();
    for child in children.drain(..) {
        if is_text(&child) && !is_held(&child) {
            run.push(child);
        } else {
            flush_run(&mut run, target_id, find, changed, &mut written);
            written.push(child);
        }
    }
    flush_run(&mut run, target_id, find, changed, &mut written);
    *children = written;
}

/// Rewrites one contiguous run of non-held text nodes, preserving each node's marks on
/// every slice that stays outside a replaced span.
fn flush_run(
    run: &mut Vec<Value>,
    target_id: &str,
    find: &mut impl FnMut(&str) -> Vec<(usize, usize)>,
    changed: &mut bool,
    written: &mut Vec<Value>,
) {
    if run.is_empty() {
        return;
    }
    let mut combined = String::new();
    let mut ranges = Vec::with_capacity(run.len());
    for node in run.iter() {
        let start = combined.len();
        if let Some(text) = node.get("text").and_then(Value::as_str) {
            combined.push_str(text);
        }
        ranges.push((start, combined.len()));
    }
    let spans = find(&combined);
    if spans.is_empty() {
        written.append(run);
        return;
    }
    *changed = true;
    let mut cursor = 0;
    for (start, end) in spans {
        if start < cursor || end < start || end > combined.len() {
            continue;
        }
        emit_run_slice(written, run, &ranges, cursor, start);
        written.push(json!({"type": "reference", "attrs": {"id": target_id}}));
        cursor = end;
    }
    emit_run_slice(written, run, &ranges, cursor, combined.len());
    run.clear();
}

/// Emits every text slice of `run` overlapping `[from, to)`, keeping each node's marks.
fn emit_run_slice(
    into: &mut Vec<Value>,
    run: &[Value],
    ranges: &[(usize, usize)],
    from: usize,
    to: usize,
) {
    if from >= to {
        return;
    }
    for (node, &(node_start, node_end)) in run.iter().zip(ranges) {
        let start = from.max(node_start);
        let end = to.min(node_end);
        if start < end
            && let Some(text) = node.get("text").and_then(Value::as_str)
        {
            push_text(
                into,
                &text[start - node_start..end - node_start],
                node.get("marks"),
            );
        }
    }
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

    #[test]
    fn formatted_multi_run_stubs_and_mentions_rewrite_and_skip_code() {
        let stub = body(&json!([{"type": "paragraph", "content": [
            {"type": "text", "text": "See [["},
            {"type": "text", "text": "Road", "marks": [{"type": "bold"}]},
            {"type": "text", "text": "map]] now"},
        ]}]));
        assert_eq!(wiki_link_titles(&stub), ["Roadmap"]);
        let linked = link_titled(&stub, "Roadmap", TARGET).expect("linked across runs");
        let content = &linked.document()["content"][0]["content"];
        assert_eq!(content.as_array().map(Vec::len), Some(3), "{content}");
        assert_eq!(content[0]["text"], "See ");
        assert_eq!(content[1]["attrs"]["id"], TARGET);
        assert_eq!(content[2]["text"], " now");

        let mention = body(&json!([{"type": "paragraph", "content": [
            {"type": "text", "text": "The Road", "marks": [{"type": "bold"}]},
            {"type": "text", "text": "map!", "marks": [{"type": "italic"}]},
        ]}]));
        assert_eq!(
            find_body_mention(&mention, "Roadmap"),
            Some(("The Roadmap!".to_owned(), (4, 11)))
        );
        let linked = link_mention(&mention, "Roadmap", TARGET).expect("mention across runs");
        let content = &linked.document()["content"][0]["content"];
        assert_eq!(content[0]["text"], "The ");
        assert_eq!(content[0]["marks"], json!([{"type": "bold"}]));
        assert_eq!(content[1]["attrs"]["id"], TARGET);
        assert_eq!(content[2]["text"], "!");
        assert_eq!(content[2]["marks"], json!([{"type": "italic"}]));

        let held = body(&json!([
            {"type": "codeBlock", "content": [{"type": "text", "text": "Ledger"}]},
            {"type": "paragraph", "content": [
                {"type": "text", "text": "Ledger", "marks": [{"type": "code"}]},
                {"type": "text", "text": " "},
                {"type": "text", "text": "Ledger", "marks": [{"type": "link", "attrs": {"href": "https://example.com"}}]},
                {"type": "inlineMath", "attrs": {"latex": "Ledger"}},
            ]},
        ]));
        assert_eq!(find_body_mention(&held, "Ledger"), None);
    }
}
