use super::rules::{HREF_MAX, is_language};
use super::*;

/// A node without attributes.
const NO_ATTRS: Option<JsonMapRef<'_>> = None;

#[test]
fn links_are_judged_as_the_web_app_judges_them() {
    for allowed in [
        "https://example.com",
        "HTTP://example.com",
        "mailto:a@example.com",
        "/boards/1",
        "relative/path",
        "#anchor",
    ] {
        assert!(is_allowed_href(allowed), "{allowed}");
    }
    for refused in [
        "",
        " ",
        "javascript:alert(1)",
        "java\tscript:alert(1)",
        " javascript:x",
        "//host/path",
        "/\\host",
        "data:text/html,x",
        "ftp://example.com",
    ] {
        assert!(!is_allowed_href(refused), "{refused:?}");
    }
    assert!(is_allowed_href(&format!("/{}", "a".repeat(HREF_MAX - 1))));
    assert!(!is_allowed_href(&format!("/{}", "a".repeat(HREF_MAX))));
}

#[test]
fn lengths_are_utf16_code_units() {
    assert_eq!(utf16_len("abc"), 3);
    assert_eq!(utf16_len("한글"), 2);
    assert_eq!(utf16_len("😀"), 2);
}

#[test]
fn languages() {
    for language in ["rust", "c++", "objective-c", "c#", "mermaid", "a.b_c"] {
        assert!(is_language(language), "{language}");
    }
    for language in ["", "two words", "é", &"a".repeat(41)] {
        assert!(!is_language(language), "{language:?}");
    }
}

#[test]
fn file_ids_allow_stored_names_and_refuse_paths_or_dots() {
    for allowed in [
        "7abc.png",
        "x.png",
        "Ab-_9.jpg",
        "agenda.en.docx",
        "viewer-sample.ko.docx",
        "noext",
        "f0",
        &"f".repeat(100),
    ] {
        assert!(is_file_id(allowed), "{allowed}");
    }
    for refused in [
        "",
        ".",
        "..",
        "../x.png",
        "a/b.png",
        "a\\b.png",
        "a..b",
        ".hidden",
        "trailing.",
        "a b.png",
        "x\0.png",
        "한글.png",
        &"f".repeat(101),
    ] {
        assert!(!is_file_id(refused), "{refused:?}");
    }
}

/// What `Body::parse` says of a document holding `node` alone where a node of its
/// kind stands.
fn parses(node: &Value) -> bool {
    let line = node["type"] == "text" || INLINE.contains(&node["type"].as_str().unwrap_or(""));
    let block = if line {
        serde_json::json!({"type": "paragraph", "content": [node]})
    } else {
        node.clone()
    };
    crate::Body::parse(serde_json::json!({"type": "doc", "content": [block]})).is_ok()
}

#[test]
fn a_node_alone_passes_as_it_passes_in_a_document() {
    let nodes = [
        serde_json::json!({"type": "text", "text": "a"}),
        serde_json::json!({"type": "text", "text": ""}),
        serde_json::json!({"type": "text", "text": "a\u{0}"}),
        serde_json::json!({"type": "text", "text": "a", "marks": [{"type": "bold"}, {"type": "bold"}]}),
        serde_json::json!({"type": "text", "text": "a", "marks": [{"type": "link", "attrs": {"href": "/x"}}]}),
        serde_json::json!({"type": "text", "text": "a", "marks": [{"type": "link", "attrs": {"href": "javascript:x"}}]}),
        serde_json::json!({"type": "text", "text": "a", "attrs": {}}),
        serde_json::json!({"type": "text", "text": "a", "content": []}),
        serde_json::json!({"type": "text", "text": "a", "extra": 1}),
        serde_json::json!({"type": "image", "attrs": {"fileId": "a.png", "alt": "fine"}}),
        serde_json::json!({"type": "image", "attrs": {"fileId": "a.png", "alt": "a".repeat(1001)}}),
        serde_json::json!({"type": "image", "attrs": {"fileId": "a\u{0}.png"}}),
        serde_json::json!({"type": "image", "attrs": {"fileId": "a.png", "width": 3}}),
        serde_json::json!({"type": "image", "attrs": []}),
        serde_json::json!({"type": "image"}),
        serde_json::json!({"type": "mention", "attrs": {"userId": "01930000-0000-7000-8000-00000000c001"}}),
        serde_json::json!({"type": "inlineMath", "attrs": {"latex": ""}}),
        serde_json::json!({"type": "blockMath", "attrs": {"latex": "x"}}),
        serde_json::json!({"type": "callout", "attrs": {"tone": "loud"}, "content": [{"type": "paragraph"}]}),
        serde_json::json!({"type": "heading", "attrs": {"level": 2}}),
        serde_json::json!({"type": "heading", "attrs": {"level": 2.5}}),
    ];
    for node in nodes {
        let name = node["type"].as_str().expect("a type");
        let alone = if name == "text" {
            check_text_node(&BodyNode(node.clone())).is_ok()
        } else {
            match node.get("attrs") {
                None => check_node_attributes(name, NO_ATTRS).is_ok(),
                Some(Value::Object(attrs)) => check_node_attributes(name, Some(attrs)).is_ok(),
                Some(_) => false,
            }
        };
        assert_eq!(alone, parses(&node), "{node}");
    }
    assert!(check_text_node(&BodyNode(serde_json::json!({"type": "hardBreak"}))).is_err());
    assert!(check_node_attributes("sparkle", NO_ATTRS).is_err());
}

#[test]
fn the_rule_of_a_kind_is_what_the_check_of_a_document_holds_it_to() {
    for name in body_node_types().chain(["doc", "listItem", "taskItem"]) {
        let spec = node_spec(name).unwrap_or_else(|| panic!("{name} has a rule"));
        let rule = node_rule(name).unwrap_or_else(|| panic!("{name} has a rule"));
        assert_eq!(rule.children, spec.children, "{name}");
        assert_eq!(rule.min_children, spec.min_children, "{name}");
        assert_eq!(rule.has_attributes, !spec.attrs.is_empty(), "{name}");
    }
    assert_eq!(node_rule("sparkle"), None);
}
