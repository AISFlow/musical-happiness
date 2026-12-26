use serde_json::{Value, json};

use super::*;
use crate::refusal::RefusalReason::{InvalidCharacters, InvalidFormat, Reserved, TooLong};

fn read(value: Value) -> PageFrontmatter {
    serde_json::from_value(value).expect("front matter of the form")
}

#[test]
fn normalizing_keeps_the_first_of_each_name() {
    let written = read(json!({
        "aliases": [" Ledger ", "ledger", "", "Books"],
        "tags": ["#Research/ Accounting/", "research/accounting", "#", "plan"],
        "properties": [
            {"key": " status ", "type": "select", "value": " done "},
            {"key": "Status", "type": "text", "value": "again"},
        ],
    }))
    .normalized();
    assert_eq!(written.aliases, ["Ledger", "Books"]);
    assert_eq!(written.tags, ["Research/Accounting", "plan"]);
    assert_eq!(written.properties.len(), 1);
    assert_eq!(
        written.properties[0].value,
        PropertyScalar::Text("done".into())
    );
    assert_eq!(written.check(), Ok(()));
}

#[test]
fn values_are_held_to_their_kinds() {
    for (kind, value, ok) in [
        ("number", json!(3.5), true),
        ("number", json!("3"), false),
        ("checkbox", json!(true), true),
        ("checkbox", json!("true"), false),
        ("date", json!("2026-12-08"), true),
        ("date", json!("2026-02-30"), false),
        ("url", json!("https://example.com/a"), true),
        ("url", json!("javascript:alert(1)"), false),
        ("url", json!("https://a b"), false),
        ("select", json!("a".repeat(501)), false),
        ("text", json!("회계"), true),
    ] {
        let frontmatter = read(json!({"properties": [{"key": "k", "type": kind, "value": value}]}));
        assert_eq!(frontmatter.check().is_ok(), ok, "{kind} {value}");
    }
}

#[test]
fn names_tags_and_keys_are_refused_where_they_break_the_form() {
    let cases = [
        (json!({"aliases": ["a|b"]}), "/aliases/0", InvalidCharacters),
        (json!({"aliases": ["A", "a"]}), "/aliases/1", Duplicate),
        (json!({"tags": ["two words"]}), "/tags/0", InvalidFormat),
        (json!({"tags": ["a//b"]}), "/tags/0", InvalidFormat),
        (json!({"tags": ["Plan", "plan"]}), "/tags/1", Duplicate),
        (json!({"tags": ["İ".repeat(60)]}), "/tags/0", TooLong),
        (
            json!({"properties": [{"key": "Tags", "type": "text", "value": ""}]}),
            "/properties/0/key",
            Reserved,
        ),
        (
            json!({"properties": [
                {"key": "Owner", "type": "text", "value": "a"},
                {"key": "owner", "type": "text", "value": "b"},
            ]}),
            "/properties/1/key",
            Duplicate,
        ),
        (
            json!({"aliases": (0..21).map(|i| format!("n{i}")).collect::<Vec<_>>()}),
            "/aliases",
            TooLong,
        ),
    ];
    for (value, pointer, reason) in cases {
        let refused = read(value.clone()).check().expect_err("refused");
        assert_eq!(
            (refused.pointer.as_str(), refused.reason),
            (pointer, reason),
            "{value}"
        );
    }
}

#[test]
fn a_page_keeps_no_empty_front_matter_and_nothing_unknown() {
    assert!(PageFrontmatter::default().to_field().is_none());
    let kept = |value: Value| {
        let fields = JsonMap::from_iter([(PAGE_FRONTMATTER_FIELD.to_owned(), value)]);
        is_frontmatter_field(&fields, PAGE_FRONTMATTER_FIELD)
    };
    assert!(!kept(json!({})));
    assert!(!kept(json!({"tags": ["a"], "other": 1})));
    assert!(!kept(
        json!({"properties": [{"key": "k", "type": "text", "value": "v", "x": 1}]})
    ));
    assert!(kept(json!({"tags": ["a/b"]})));
    assert!(
        !kept(json!({"tags": ["a", "A"]})),
        "of the form, but one tag twice"
    );
    let mut fields = JsonMap::new();
    fields.insert(PAGE_FRONTMATTER_FIELD.to_owned(), json!({"aliases": ["X"]}));
    assert_eq!(frontmatter_of(&fields).aliases, ["X"]);
}

#[test]
fn normalize_checked_keeps_original_submitted_indices_and_fine_reasons() {
    let shifted = read(json!({
        "properties": [
            {"key": "Owner", "type": "text", "value": "a"},
            {"key": "owner", "type": "text", "value": "b"},
            {"key": "Created", "type": "text", "value": "c"},
        ]
    }))
    .normalize_checked()
    .expect_err("reserved after dropped duplicate");
    assert_eq!(
        (shifted.pointer.as_str(), shifted.reason),
        ("/properties/2/key", Reserved)
    );
    let nul_value = read(json!({
        "properties": [{"key": "Note", "type": "text", "value": "a\u{0000}b"}]
    }))
    .check()
    .expect_err("nul in text value");
    assert_eq!(
        (nul_value.pointer.as_str(), nul_value.reason),
        ("/properties/0/value", InvalidCharacters)
    );
    let spaced_key = read(json!({
        "properties": [{"key": " Owner", "type": "text", "value": "a"}]
    }))
    .check()
    .expect_err("edge space in key");
    assert_eq!(
        (spaced_key.pointer.as_str(), spaced_key.reason),
        ("/properties/0/key", InvalidFormat)
    );
    let long_url = read(json!({
        "properties": [{"key": "Site", "type": "url", "value": format!("https://example.com/{}", "a".repeat(500))}]
    }))
    .check()
    .expect_err("overlong url");
    assert_eq!(
        (long_url.pointer.as_str(), long_url.reason),
        ("/properties/0/value", TooLong)
    );
}
