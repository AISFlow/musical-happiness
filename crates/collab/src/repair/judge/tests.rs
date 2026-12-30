use serde_json::json;

use super::*;

#[test]
fn wrapper_byte_constants_match_serde_json() {
    let len = |v: Value| serde_json::to_vec(&v).expect("json").len();
    assert_eq!(
        BLOCK_WRAPPER_BYTES,
        len(json!({"type": "doc", "content": []}))
    );
    assert_eq!(
        LINE_WRAPPER_BYTES,
        len(json!({"type": "doc", "content": [{"type": "paragraph", "content": []}]}))
    );
    assert_eq!(
        LIST_ENTRY_WRAPPER_BYTES,
        len(json!({"type": "doc", "content": [{"type": "bulletList", "content": []}]}))
    );
    assert_eq!(
        TASK_ENTRY_WRAPPER_BYTES,
        len(json!({"type": "doc", "content": [{"type": "taskList", "content": []}]}))
    );
    assert_eq!(
        TABLE_ROW_WRAPPER_BYTES,
        len(json!({"type": "doc", "content": [{"type": "table", "content": []}]}))
    );
    assert_eq!(
        TABLE_CELL_WRAPPER_BYTES,
        len(json!({
            "type": "doc",
            "content": [{"type": "table", "content": [{"type": "tableRow", "content": []}]}]
        }))
    );
    assert_eq!(
        DETAILS_PART_WRAPPER_BYTES,
        len(json!({"type": "doc", "content": [{"type": "details", "content": []}]}))
    );
    assert_eq!(TABLE_CELL_SHELL_BYTES, len(json!({"type": "tableCell"})));
    assert_eq!(
        TABLE_HEADER_SHELL_BYTES,
        len(json!({"type": "tableHeader"}))
    );
    assert_eq!(
        EMPTY_TABLE_CELL_BYTES,
        len(json!({"type": "tableCell", "content": [{"type": "paragraph"}]}))
    );
    let with = len(json!({"type": "heading", "attrs": {"level": 2}, "content": []}));
    let without = len(json!({"type": "heading", "attrs": {"level": 2}}));
    assert_eq!(with - without, CONTENT_FIELD_OVERHEAD);
}

#[test]
fn text_merge_byte_math_matches_serde_json_across_unicode_and_escapes() {
    let samples = ["a", "한글😀", "quote\"slash\\", "ctrl\n\t\x01end"];
    for a in samples {
        for b in samples {
            let first = json!({"type": "text", "text": a});
            let second = json!({"type": "text", "text": b});
            let merged = json!({"type": "text", "text": format!("{a}{b}")});
            let r1_full = json_size_of(&first);
            let r2_content = json_size_of(&second["text"]).saturating_sub(2);
            assert_eq!(r1_full + r2_content, json_size_of(&merged), "{a:?} + {b:?}");
        }
    }
}

#[test]
fn kind_spec_matches_schema_nodes_and_allowlist() {
    for (name, attrs) in crate::schema::NODES {
        if name == "text" {
            continue;
        }
        let spec = kind_spec(name).unwrap_or_else(|| panic!("missing kind_spec for {name}"));
        assert_eq!(spec.name, name);
        assert_eq!(
            spec.rule.has_attributes,
            !attrs.is_empty(),
            "has_attributes drift for schema node {name}"
        );
    }
    assert!(kind_spec("text").is_none());
    assert!(kind_spec("unknown-node").is_none());
}

/// What a shell judged by itself with no children below it gives.
fn judged_alone(shell: &Value) -> Result<Option<NodeSummary>, BodyError> {
    let tag = shell["type"].as_str().expect("a type").to_owned();
    judge_element(
        &tag,
        crate::schema::place(&tag),
        shell,
        ContentAccum::default(),
    )
}

#[test]
fn a_shell_with_a_value_past_its_rule_or_holding_nul_goes_and_refuses_nothing() {
    let long_alt = "a".repeat(BODY_MAX_BYTES / 4);
    for shell in [
        json!({"type": "image", "attrs": {"fileId": "a.png", "alt": long_alt}}),
        json!({"type": "image", "attrs": {"fileId": "a\u{0}.png"}}),
        json!({"type": "mention", "attrs": {"userId": "01930000-0000-7000-8000-00000000c001\u{0}"}}),
        json!({"type": "heading", "attrs": {"level": 9}}),
        json!({"type": "callout", "attrs": {"tone": "loud"}}),
        json!({"type": "boardView", "attrs": {"viewId": "not an id"}}),
        json!({"type": "codeBlock", "attrs": {"language": "two words"}}),
        json!({"type": "blockMath", "attrs": {"latex": ""}}),
        json!({"type": "file", "attrs": {}}),
    ] {
        assert!(
            matches!(judged_alone(&shell), Ok(None)),
            "{shell}: goes, and refuses nothing"
        );
    }
    let kept = judged_alone(&json!({"type": "image", "attrs": {"fileId": "a.png", "alt": "fine"}}))
        .expect("judged")
        .expect("kept");
    assert_eq!(kept.file_ids, ["a.png"]);
}

#[test]
fn a_text_goes_where_a_run_fails_and_a_run_past_the_limit_refuses_in_order() {
    let run = |text: &str| json!({"type": "text", "text": text});
    let bad = json!({"type": "text", "text": "x", "marks": [{"type": "sparkle"}]});
    let huge = run(&"a".repeat(BODY_MAX_BYTES));
    for dropped in [
        vec![run("a"), bad.clone()],
        vec![run("a\u{0}")],
        vec![run("")],
        vec![json!({"type": "text", "text": "x", "marks": [{"type": "bold"}, {"type": "bold"}]})],
        vec![
            json!({"type": "text", "text": "x", "marks": [{"type": "link", "attrs": {"href": "javascript:x"}}]}),
        ],
        vec![bad.clone(), huge.clone()],
    ] {
        assert!(matches!(judge_text_nodes(dropped), Ok(None)));
    }
    assert!(matches!(
        judge_text_nodes(vec![huge.clone()]),
        Err(BodyError::TooLarge)
    ));
    assert!(matches!(
        judge_text_nodes(vec![huge, bad]),
        Err(BodyError::TooLarge)
    ));
    let marked =
        json!({"type": "text", "text": "b", "marks": [{"type": "link", "attrs": {"href": "/x"}}]});
    let runs = judge_text_nodes(vec![run("a"), marked.clone()])
        .expect("judged")
        .expect("kept");
    assert_eq!(runs.len(), 2);
    assert_eq!(runs[0].marks, None);
    assert_eq!(runs[1].marks, marked.get("marks").cloned());
    assert_eq!(runs[1].full_json_bytes, json_size_of(&marked));
    assert_eq!(runs[1].text_content_bytes, 1);
}
