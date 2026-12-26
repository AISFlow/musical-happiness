//! The limits the rules of a board run within: the actions the rules run on each card
//! of a write, and what a card takes, as a write of it checks.

use fvoci_model::{
    AutomationDryRunRequest, AutomationRunOutcome, AutomationRunReason, BlockPatch,
    BlockPatchBatch, CardPropertyDefinition, ContainerPatch, DryRunVerdict, PropertyChanges,
    PropertyType,
};
use serde_json::{Value, json};

use crate::board_automations::{Scene, moves_bugs, scene, value};

#[tokio::test]
async fn a_write_runs_at_most_twenty_five_actions_of_its_rules_on_a_card() {
    let scene = scene().await;
    let comments: Vec<Value> = (0..10)
        .map(|n| json!({"type": "addComment", "text": format!("Note {n}.")}))
        .collect();
    let mut rules = Vec::new();
    for name in ["One", "Two", "Three"] {
        rules.push(
            scene
                .make(json!({
                    "name": name,
                    "trigger": {"type": "propertyChanged", "propertyId": "kind"},
                    "actions": comments,
                }))
                .await,
        );
    }
    let (card, _) = scene.card("Busy", json!({})).await;
    let (_, made) = scene.set(&card.id, json!({"kind": "bug"})).await;
    assert_eq!(made.len(), 20, "two rules of ten actions ran");
    assert_eq!(scene.runs(&rules[2]).await, [AutomationRunOutcome::Skipped]);
    assert_eq!(
        scene.reasons(&rules[2]).await,
        [Some(AutomationRunReason::ActionCap)]
    );
    scene.test.teardown().await;
}

/// The actions are counted for each card: a write of thirty cards runs a rule of one
/// action on every one of them (the rules ran on the first twenty-five, and skipped
/// the others, when one count held for the whole write).
#[tokio::test]
async fn a_write_of_many_cards_runs_the_rules_on_every_card() {
    let scene = scene().await;
    let rule = scene.make(moves_bugs()).await;
    let mut ids = Vec::new();
    for n in 0..30 {
        let (card, _) = scene.card(&format!("Crash {n}"), json!({})).await;
        ids.push(card.id);
    }
    let bug = BlockPatch {
        property_changes: PropertyChanges {
            updated: serde_json::from_value(json!({"kind": "bug"})).expect("values"),
            ..PropertyChanges::default()
        },
        ..BlockPatch::default()
    };
    let batch = BlockPatchBatch {
        block_ids: ids.clone(),
        block_patches: vec![bug; ids.len()],
    };
    scene
        .test
        .patch_blocks_renumbering(&batch, &scene.admin)
        .await
        .expect("the write");
    for id in &ids {
        let card = scene.test.get_block(id).await.expect("the card");
        assert_eq!(value(&card, "status"), Some(&json!("doing")), "{id}");
    }
    let runs = scene.runs(&rule).await;
    assert_eq!(runs, vec![AutomationRunOutcome::Applied; 30]);
    scene.test.teardown().await;
}

/// A rule that sets the text property `property_id` to `size` characters once the kind
/// changes.
fn writes_text(name: &str, property_id: &str, size: usize) -> Value {
    json!({
        "name": name,
        "trigger": {"type": "propertyChanged", "propertyId": "kind"},
        "actions": [{"type": "setProperty", "propertyId": property_id,
            "value": {"kind": "text", "text": "n".repeat(size)}}],
    })
}

impl Scene {
    /// Gives the board the text properties `t0` to `t{count - 1}`.
    async fn with_texts(&self, count: usize) {
        let texts = ContainerPatch {
            updated_card_properties: (0..count)
                .map(|n| {
                    CardPropertyDefinition::new(
                        format!("t{n}"),
                        format!("T{n}"),
                        PropertyType::Text,
                    )
                })
                .collect(),
            ..ContainerPatch::default()
        };
        self.test
            .patch_container(&self.board_id, &texts, &self.admin)
            .await
            .expect("the texts");
    }
}

/// A card holds at most 64,000 characters of values. Of two rules that each write
/// 2,000 more, on a card of about 60,700, the first runs, and the card would not take
/// the second's on top: it is skipped as `cardRefused`, the first's value is written,
/// and so is the write of the person that fired them (the rule's failure failed it,
/// and paused nothing). The dry run says the same.
#[tokio::test]
async fn a_rule_the_card_would_not_take_is_skipped_and_the_write_stands() {
    let scene = scene().await;
    scene.with_texts(20).await;
    let first = scene.make(writes_text("First", "t18", 2000)).await;
    let second = scene.make(writes_text("Second", "t19", 2000)).await;
    let mut values = serde_json::Map::new();
    for n in 0..18 {
        values.insert(format!("t{n}"), json!("x".repeat(3360)));
    }
    let (card, _) = scene.card("Full", Value::Object(values)).await;
    let request = AutomationDryRunRequest {
        card_id: card.id.clone(),
        properties: Some(serde_json::from_value(json!({"kind": "bug"})).expect("values")),
    };
    let dry = scene
        .test
        .dry_run_board_automations(&scene.board_id, &request)
        .await
        .expect("a dry run");
    let verdicts: Vec<DryRunVerdict> = dry.rules.iter().map(|rule| rule.verdict).collect();
    assert_eq!(verdicts, [DryRunVerdict::Fires, DryRunVerdict::CardRefused]);
    let (card, _) = scene.set(&card.id, json!({"kind": "bug"})).await;
    assert_eq!(
        value(&card, "kind"),
        Some(&json!("bug")),
        "the write stands"
    );
    assert_eq!(
        value(&card, "t18"),
        Some(&json!("n".repeat(2000))),
        "the first ran"
    );
    assert_eq!(value(&card, "t19"), None, "the second did not");
    assert_eq!(scene.runs(&first).await, [AutomationRunOutcome::Applied]);
    assert_eq!(scene.runs(&second).await, [AutomationRunOutcome::Skipped]);
    assert_eq!(
        scene.reasons(&second).await,
        [Some(AutomationRunReason::CardRefused)]
    );
    assert_eq!(scene.rule_now(&second).await.paused, None, "nothing paused");
    scene.test.teardown().await;
}
