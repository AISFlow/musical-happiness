//! Unit tests for Trello import amplification defenses, native view keys, and streaming bounds.

use fvoci_model::{Block, BlockType};

use super::super::markdown::{
    BodyContext, ExternalOnlyResolver, blocks_to_body, markdown_to_blocks,
};
use super::super::summary::{BundleLimits, ImportWarningCode};
use crate::error::ErrorKind;

#[test]
fn security_review_trello_amplification_and_data_uri_degradation() {
    // 1. Trello checklist reference amplification blocked (each checklist attaches once) &
    //    inline card labels enforced against max_trello_labels.
    let shared_checklist = serde_json::json!({
        "name": "Checklist Test",
        "lists": [{"id": "l1", "name": "Todo"}],
        "cards": [
            {"id": "c1", "name": "Card 1", "idList": "l1", "idChecklists": ["chk1"]},
            {"id": "c2", "name": "Card 2", "idList": "l1", "idChecklists": ["chk1"]}
        ],
        "checklists": [
            {"id": "chk1", "name": "Shared", "idCard": "", "checkItems": [{"id": "i1", "name": "Task"}]}
        ]
    });
    let staged = super::super::trello::convert_trello_bytes(
        shared_checklist.to_string().as_bytes(),
        &BundleLimits::default(),
    )
    .expect("shared checklist converts safely");
    let cards_with_body = staged.containers[0]
        .blocks
        .iter()
        .filter(|b| b.block_type == BlockType::Card && b.body.is_some())
        .count();
    assert_eq!(
        cards_with_body, 1,
        "checklist attaches to at most one card (blocks Billion Laughs amplification)"
    );

    let many_inline_labels = serde_json::json!({
        "name": "Label Bomb",
        "lists": [{"id": "l1", "name": "Todo"}],
        "cards": [{
            "id": "c1",
            "name": "Card 1",
            "idList": "l1",
            "labels": [
                {"id": "a", "name": "A"},
                {"id": "b", "name": "B"},
                {"id": "c", "name": "C"}
            ]
        }]
    });
    let label_err = super::super::trello::convert_trello_bytes(
        many_inline_labels.to_string().as_bytes(),
        &BundleLimits {
            max_trello_labels: 2,
            ..BundleLimits::default()
        },
    )
    .expect_err("inline card labels past limit must fail");
    assert_eq!(
        label_err.kind(),
        ErrorKind::PayloadTooLarge,
        "inline label overflow is 413"
    );

    // 2. Disallowed `data:` image URI degrades to `[image]` with MarkdownDegraded (not huge URI text).
    let mut resolver = ExternalOnlyResolver;
    let huge_data = format!("![](data:image/png;base64,{})", "A".repeat(4096));
    let converted = markdown_to_blocks(&huge_data, BodyContext::Document, 50, &mut resolver)
        .expect("data URI image degrades cleanly");
    let body = blocks_to_body(converted.nodes)
        .expect("degraded data URI validates")
        .expect("non-empty body");
    let serialized = serde_json::to_string(body.document()).expect("serialize");
    assert!(
        serialized.contains("[image]") && !serialized.contains("data:image"),
        "disallowed data: URI replaced by [image] placeholder"
    );
    assert!(
        converted
            .notices
            .iter()
            .any(|n| n.code == ImportWarningCode::MarkdownDegraded)
            && converted
                .notices
                .iter()
                .all(|n| n.code != ImportWarningCode::ExternalImageLinked),
        "disallowed image scheme emits MarkdownDegraded, not ExternalImageLinked"
    );
}

#[test]
fn trello_importer_emits_native_view_field_keys() {
    let trello_json = serde_json::json!({
        "name": "Sprint Board",
        "lists": [{"id": "l1", "name": "Todo"}, {"id": "l2", "name": "Done"}],
        "cards": [
            {"id": "c1", "name": "Task 1", "idList": "l1", "due": "2026-06-01T00:00:00Z"}
        ]
    });
    let trello_staged = super::super::trello::convert_trello_bytes(
        trello_json.to_string().as_bytes(),
        &BundleLimits::default(),
    )
    .expect("trello export converts");
    let trello_views: Vec<&Block> = trello_staged.containers[0]
        .blocks
        .iter()
        .filter(|block| block.block_type == BlockType::View)
        .collect();
    assert_eq!(trello_views.len(), 1, "one board view emitted for Trello");
    assert_eq!(
        trello_views[0].fields.len(),
        12,
        "exact native Trello view key set"
    );
    for key in [
        "groupBy",
        "visibleGroups",
        "hiddenGroups",
        "collapsedGroups",
        "shownProperties",
        "sort",
        "groupCalculations",
    ] {
        assert!(
            trello_views[0].fields.contains_key(key),
            "Trello view fields must contain native key {key}"
        );
    }
}

#[test]
fn trello_streaming_bounds_and_body_budget() {
    let trello_actions = serde_json::json!({
        "name": "Bounded", "lists": [{"id": "l1", "name": "Todo"}],
        "cards": [{"id": "c1", "name": "One", "idList": "l1"}],
        "actions": [
            {"type": "updateCard", "data": {"card": {"id": "c1"}, "text": "ignored"}},
            {"type": "commentCard", "idMemberCreator": "m1", "data": {"card": {"id": "c1"}, "text": "kept"}}
        ]
    });
    let limits = BundleLimits {
        max_trello_comments: 1,
        ..BundleLimits::default()
    };
    let staged =
        super::super::trello::convert_trello_bytes(trello_actions.to_string().as_bytes(), &limits)
            .expect("non-comment actions skipped");
    assert_eq!(staged.containers[0].blocks.len(), 3, "3 blocks");

    let overflow = serde_json::json!({
        "name": "Overflow", "lists": [{"id": "l1", "name": "Todo"}],
        "cards": [{"id": "c1", "name": "A", "idList": "l1"}, {"id": "c2", "name": "B", "idList": "l1"}]
    });
    let card_limits = BundleLimits {
        max_trello_cards: 1,
        ..BundleLimits::default()
    };
    let err =
        super::super::trello::convert_trello_bytes(overflow.to_string().as_bytes(), &card_limits)
            .expect_err("N+1st Trello card rejected");
    assert_eq!(err.kind(), ErrorKind::PayloadTooLarge, "card cap 413");

    let mut resolver = ExternalOnlyResolver;
    let nodes = markdown_to_blocks("a\n\nb\n\nc", BodyContext::Document, 50, &mut resolver)
        .expect("markdown")
        .nodes;
    let body = blocks_to_body(nodes).expect("valid").expect("body");
    let mut budget = super::super::markdown_nodes::BodyBudget::new(2);
    let cap_err = budget.charge(Some(&body)).expect_err("cap");
    assert_eq!(cap_err.kind(), ErrorKind::PayloadTooLarge, "budget 413");
}
