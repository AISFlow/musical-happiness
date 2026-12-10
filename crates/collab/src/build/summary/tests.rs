use super::*;

#[test]
fn json_byte_constants_match_serde_json() {
    use serde_json::json;

    assert_eq!(
        EMPTY_PARAGRAPH_BYTES,
        serde_json::to_vec(&json!({"type": "paragraph"}))
            .expect("json")
            .len(),
        "empty paragraph bytes"
    );
    assert_eq!(
        ELEMENT_SHELL_BYTES + "heading".len(),
        serde_json::to_vec(&json!({"type": "heading"}))
            .expect("json")
            .len(),
        "element shell bytes"
    );
    assert_eq!(
        ELEMENT_SHELL_BYTES + "heading".len() + ATTRS_FIELD_OVERHEAD + r#""level":2"#.len(),
        serde_json::to_vec(&json!({"type": "heading", "attrs": {"level": 2}}))
            .expect("json")
            .len(),
        "attrs field overhead"
    );
    assert_eq!(
        ELEMENT_SHELL_BYTES + "paragraph".len() + CONTENT_FIELD_OVERHEAD,
        serde_json::to_vec(&json!({"type": "paragraph", "content": []}))
            .expect("json")
            .len(),
        "content field overhead"
    );
    assert_eq!(
        TEXT_SHELL_BYTES + "hello".len(),
        serde_json::to_vec(&json!({"type": "text", "text": "hello"}))
            .expect("json")
            .len(),
        "text shell bytes"
    );
    let plain_mark = serde_json::to_vec(&json!({"type": "bold"})).expect("json");
    assert_eq!(
        PLAIN_MARK_SHELL_BYTES + "bold".len(),
        plain_mark.len(),
        "plain mark shell bytes"
    );
    let href = "https://example.com/a?b=1&c=\"d\"";
    let link_mark =
        serde_json::to_vec(&json!({"type": "link", "attrs": {"href": href}})).expect("json");
    assert_eq!(
        canonical_mark_bytes(&CanonicalMark {
            rank: 0,
            name: "link",
            attrs: vec![("href", href)],
        }),
        link_mark.len(),
        "link mark shell bytes"
    );
    let meta = "01930000-0000-7000-8000-00000000d001|01930000-0000-7000-8000-00000000c001|2026-12-09T00:00:00Z";
    let suggestion_mark = serde_json::to_vec(&json!({
        "type": "suggestionInsert",
        "attrs": { "meta": meta }
    }))
    .expect("json");
    assert_eq!(
        canonical_mark_bytes(&CanonicalMark {
            rank: 6,
            name: "suggestionInsert",
            attrs: vec![("meta", meta)],
        }),
        suggestion_mark.len(),
        "suggestion mark bytes"
    );
    let marked_text = serde_json::to_vec(&json!({
        "type": "text",
        "text": "hi",
        "marks": [{"type": "link", "attrs": {"href": href}}, {"type": "bold"}]
    }))
    .expect("json");
    assert_eq!(
        TEXT_SHELL_BYTES
            + "hi".len()
            + MARKS_FIELD_OVERHEAD
            + 1
            + link_mark.len()
            + plain_mark.len(),
        marked_text.len(),
        "marked text byte sum"
    );
}

#[test]
fn json_str_len_matches_serde_json_for_all_ascii_and_unicode() {
    for byte in 0_u8..=0x7f {
        let s = String::from(char::from(byte));
        let expected = serde_json::to_string(&s).expect("json").len();
        assert_eq!(json_str_len(&s), expected, "byte 0x{byte:02x}");
    }
    for sample in [
        "",
        "plain",
        "한글😀",
        "line\n\t\"\\break\x00\x1f",
        "\u{2028}\u{2029}",
    ] {
        let expected = serde_json::to_string(sample).expect("json").len();
        assert_eq!(json_str_len(sample), expected, "sample {sample:?}");
    }
}

#[test]
fn int_json_len_matches_display_len() {
    for n in [
        i64::MIN,
        -1_000_000,
        -10,
        -1,
        0,
        1,
        9,
        10,
        99,
        100,
        i64::MAX,
    ] {
        assert_eq!(int_json_len(n), n.to_string().len(), "n={n}");
    }
}

/// Whether the prefill takes each body vector of the kind `expect` that has its
/// document under `field`, by name.
fn prefilled_body_vectors(expect: &str, field: &str) -> Vec<(String, bool)> {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../contracts/body-vectors.json");
    let text = std::fs::read_to_string(&path).expect("read body vectors");
    let file: Value = serde_json::from_str(&text).expect("parse body vectors");
    let cases = file["cases"].as_array().expect("cases array");
    cases
        .iter()
        .filter(|case| case["expect"] == expect)
        .filter_map(|case| {
            let doc = case.get(field)?;
            let block_count = doc
                .get("content")
                .and_then(Value::as_array)
                .map_or(0, Vec::len);
            let fake_ids: Vec<ID> = (0..block_count)
                .map(|i| ID::new(yrs::ClientID::new(1), u32::try_from(i).expect("idx")))
                .collect();
            let name = case["name"].as_str().expect("case name").to_owned();
            Some((name, prefill_block_cache(doc, &fake_ids).is_some()))
        })
        .collect()
}

#[test]
fn prefill_rejects_every_rejected_body_vector() {
    // An empty document is refused as a body, but the prefill only ever reads the document
    // of a parsed `Body`, and an empty Y document (a new body's) has an empty cache.
    let empty = [
        "a document without content",
        "a document with empty content",
    ];
    let rejected = prefilled_body_vectors("reject", "body");
    let taken: Vec<_> = rejected
        .iter()
        .filter(|(name, prefilled)| *prefilled && !empty.contains(&name.as_str()))
        .map(|(name, _)| name)
        .collect();
    assert!(taken.is_empty(), "reject vectors prefilled: {taken:#?}");
    assert!(!rejected.is_empty(), "checked rejected body vectors");
}

/// The prefill's allowlist (`spec.rs`) is a copy of the model's: a body the model
/// accepts that it refuses is opened without its caches, and its first edit is read
/// whole (a row of one column or of four, when the copy still held rows to 2–3).
#[test]
fn prefill_takes_every_accepted_body_vector() {
    let accepted = prefilled_body_vectors("accept", "body");
    for (name, prefilled) in &accepted {
        assert!(prefilled, "accept vector {name:?} must prefill BlockCache");
    }
    assert!(!accepted.is_empty(), "checked accepted body vectors");
}
