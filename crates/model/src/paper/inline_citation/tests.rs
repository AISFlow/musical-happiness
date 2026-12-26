use std::fmt::Write as _;

use serde_json::{Value, json};

use super::{MAX_BODY_CITEKEYS, cited_keys, find_citations, rewrite_citations, text_segments};
use crate::paper::citekey::Citekey;
use crate::{Body, BodyDocument};

/// The cases of `contracts/citation-vectors.json`.
fn vectors() -> Value {
    let file = include_str!("../../../../../contracts/citation-vectors.json");
    serde_json::from_str(file).expect("the vectors are JSON")
}

#[test]
fn every_text_vector_reads_as_the_web_app_reads_it() {
    let vectors = vectors();
    for case in vectors["texts"].as_array().expect("texts") {
        let name = case["name"].as_str().unwrap_or_default();
        let text = case["text"].as_str().expect("text");
        let found: Vec<Value> = find_citations(text)
            .into_iter()
            .map(|group| {
                let items: Vec<Value> = group
                    .items
                    .iter()
                    .map(|item| match &item.locator {
                        Some(locator) => json!({"key": item.key.as_str(), "locator": locator}),
                        None => json!({"key": item.key.as_str()}),
                    })
                    .collect();
                json!({"raw": &text[group.start..group.end], "items": items})
            })
            .collect();
        assert_eq!(Value::Array(found), case["groups"], "{name}");
    }
}

#[test]
fn every_body_vector_cites_the_keys_the_web_app_finds() {
    let vectors = vectors();
    for case in vectors["bodies"].as_array().expect("bodies") {
        let name = case["name"].as_str().unwrap_or_default();
        let body = Body::from_stored(case["body"].clone());
        let cited = cited_keys(&body);
        let keys: Vec<&str> = cited.iter().map(Citekey::as_str).collect();
        let want: Vec<&str> = case["keys"]
            .as_array()
            .expect("keys")
            .iter()
            .filter_map(Value::as_str)
            .collect();
        assert_eq!(keys, want, "{name}");
    }
}

#[test]
fn a_body_cites_at_most_the_bound_of_keys() {
    let mut text = String::new();
    for i in 0..MAX_BODY_CITEKEYS + 30 {
        let _ = write!(text, "[@k{i}] ");
    }
    let body = Body::from_stored(json!({"type": "doc", "content": [
        {"type": "paragraph", "content": [{"type": "text", "text": text}]}
    ]}));
    assert_eq!(cited_keys(&body).len(), MAX_BODY_CITEKEYS);
}

#[test]
fn a_document_nested_far_past_the_allowlist_is_walked_without_recursion() {
    // Built by hand: `json!` serializes a value it is given, recursively.
    let wrap = |kind: &str, child: Value| {
        let mut node = serde_json::Map::new();
        node.insert("type".to_owned(), Value::String(kind.to_owned()));
        node.insert("content".to_owned(), Value::Array(vec![child]));
        Value::Object(node)
    };
    let mut node = json!({"type": "paragraph", "content": [{"type": "text", "text": "[@deep]"}]});
    for _ in 0..50_000 {
        node = wrap("blockquote", node);
    }
    let document = BodyDocument(wrap("doc", node));
    let segments = std::thread::Builder::new()
        .stack_size(256 * 1024)
        .spawn(move || {
            let found = text_segments(&document);
            // Dropping a value this deep recurses in serde_json: it is leaked instead.
            std::mem::forget(document);
            found
        })
        .expect("thread starts")
        .join()
        .expect("no stack overflow");
    assert_eq!(segments, ["[@deep]"]);
}

#[test]
fn a_rewrite_writes_each_group_once_where_it_begins_and_leaves_code_alone() {
    let mut document = BodyDocument(json!({"type": "doc", "content": [
        {"type": "paragraph", "content": [
            {"type": "text", "text": "See [@kim"},
            {"type": "text", "text": "2026", "marks": [{"type": "bold"}]},
            {"type": "text", "text": "attention; @lee2025, p. 3] and "},
            {"type": "text", "text": "[@code]", "marks": [{"type": "code"}]},
            {"type": "text", "text": " [@x]."}
        ]},
        {"type": "codeBlock", "content": [{"type": "text", "text": "[@block]"}]}
    ]}));
    let mut seen = Vec::new();
    rewrite_citations(&mut document, &mut |group| {
        let keys: Vec<&str> = group.items.iter().map(|item| item.key.as_str()).collect();
        seen.push(keys.join(","));
        format!("<{}>", keys.join(","))
    });
    assert_eq!(seen, ["kim2026attention,lee2025", "x"]);
    assert_eq!(
        document,
        json!({"type": "doc", "content": [
            {"type": "paragraph", "content": [
                {"type": "text", "text": "See <kim2026attention,lee2025>"},
                {"type": "text", "text": " and "},
                {"type": "text", "text": "[@code]", "marks": [{"type": "code"}]},
                {"type": "text", "text": " <x>."}
            ]},
            {"type": "codeBlock", "content": [{"type": "text", "text": "[@block]"}]}
        ]})
    );
}

#[test]
fn brackets_without_end_are_read_in_linear_time() {
    let text = format!("{}@a]", "[".repeat(100_000));
    let groups = find_citations(&text);
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].start, 99_999);
    let open = "[@a ".repeat(50_000);
    assert_eq!(find_citations(&open), []);
}
