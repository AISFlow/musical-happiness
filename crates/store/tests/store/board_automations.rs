//! The automations of boards in the store: a rule is checked against its board, kept off
//! what has none, and runs in the transaction of the write that fires it, as its own
//! doing, its changes answered with the write's.

use std::num::NonZeroU32;

use fvoci_model::{
    Automation, AutomationRunOutcome, AutomationRunReason, AutomationSettings, Block,
    BlockFields as _, BlockPatch, BlockType, CardPropertyDefinition, Container, ContainerRole,
    ContainerVisibility, PropertyChanges, PropertyType, new_id,
};
use fvoci_store::{AutomationGate, Paging, Store, StoreError};
use serde_json::{Value, json};

use crate::board_forms::select;
use crate::common::{self, TestStore};

/// The gate of the tests: a rule runs while its owner administers its board, and tells
/// the people of the board's workspace (whose boards here are open).
pub(crate) const BOARD_ADMINS: AutomationGate = AutomationGate {
    may_run: |standing| {
        standing.workspace_role.is_some() && standing.board_role == Some(ContainerRole::Admin)
    },
    reads: |standing| standing.workspace_role.is_some(),
};

/// A board with rules, and the admin who sets them.
pub(crate) struct Scene {
    pub(crate) test: TestStore,
    pub(crate) admin: String,
    pub(crate) board_id: String,
}

/// A board of the test's organization, administered by `admin`, whose cards have a
/// status, a kind, an owner and a due date, with the store running its rules.
pub(crate) async fn scene() -> Scene {
    let test = common::setup().await;
    assert!(test.run_automations(BOARD_ADMINS), "the gate is set once");
    let admin = common::user(&test, "admin").await;
    common::works_in(&test, &test.workspace_id, &admin).await;
    let mut board = Container {
        id: new_id(),
        workspace_id: test.workspace_id.clone(),
        visibility: ContainerVisibility::Open,
        created_by: admin.clone(),
        title: "Work".to_owned(),
        card_properties: vec![
            select("status", &["todo", "doing", "done"]),
            select("kind", &["bug", "idea"]),
            CardPropertyDefinition::new("owner", "Owner", PropertyType::Person),
            CardPropertyDefinition::new("due", "Due", PropertyType::Date),
        ],
        due_date_property_id: Some("due".to_owned()),
        ..Container::default()
    };
    test.insert_container_with_admin(&mut board, &admin)
        .await
        .expect("the board is stored");
    Scene {
        test,
        admin,
        board_id: board.id,
    }
}

/// A rule that moves a card to `doing` once its kind is set to `bug`.
pub(crate) fn moves_bugs() -> Value {
    json!({
        "name": "Bugs to doing",
        "trigger": {"type": "propertyChanged", "propertyId": "kind", "to": "bug"},
        "actions": [{"type": "moveToColumn", "propertyId": "status", "optionId": "doing"}],
    })
}

/// The time of the clock, in milliseconds since the Unix epoch.
pub(crate) fn now() -> i64 {
    i64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("after the epoch")
            .as_millis(),
    )
    .expect("a time")
}

/// Settings as a request sends them.
pub(crate) fn rule(settings: Value) -> AutomationSettings {
    serde_json::from_value(settings).expect("settings")
}

impl Scene {
    pub(crate) async fn make(&self, settings: Value) -> Automation {
        self.test
            .create_board_automation(&self.board_id, &new_id(), &rule(settings), &self.admin)
            .await
            .expect("the rule is made")
    }

    /// A card of the board, as a person writes it; with what the rules made of it.
    pub(crate) async fn card(&self, title: &str, values: Value) -> (Block, Vec<Block>) {
        let mut card = Block {
            id: new_id(),
            container_id: self.board_id.clone(),
            block_type: BlockType::Card,
            title: title.to_owned(),
            ..Block::default()
        };
        card.fields.insert("properties".to_owned(), values);
        let made = self
            .test
            .insert_block_renumbering(&mut card, &self.admin)
            .await
            .expect("the card is stored");
        (card, made)
    }

    /// Sets `values` on the card as a person does; the card and what else the rules
    /// wrote.
    pub(crate) async fn set(&self, card_id: &str, values: Value) -> (Block, Vec<Block>) {
        self.try_set(card_id, values)
            .await
            .expect("the card is set")
    }

    pub(crate) async fn try_set(
        &self,
        card_id: &str,
        values: Value,
    ) -> Result<(Block, Vec<Block>), StoreError> {
        let patch = BlockPatch {
            property_changes: PropertyChanges {
                updated: values.as_object().cloned().unwrap_or_default(),
                ..PropertyChanges::default()
            },
            ..BlockPatch::default()
        };
        self.test
            .patch_block_renumbering(card_id, &patch, &self.admin, None)
            .await
    }

    pub(crate) async fn runs(&self, rule: &Automation) -> Vec<AutomationRunOutcome> {
        self.test
            .board_automation_runs(&self.board_id, &rule.id, 100)
            .await
            .expect("the runs")
            .into_iter()
            .map(|run| run.outcome)
            .collect()
    }

    /// The identifiers of the comments on the card `card_id`.
    pub(crate) async fn comments_on(&self, card_id: &str) -> Vec<String> {
        self.test
            .texts_unchecked(&format!(
                "SELECT id::text FROM blocks WHERE parent_id = '{card_id}' AND type = 'comment'"
            ))
            .await
            .expect("the comments")
    }

    /// Why each run of `rule` did nothing, the newest first: none where it applied.
    pub(crate) async fn reasons(&self, rule: &Automation) -> Vec<Option<AutomationRunReason>> {
        self.test
            .board_automation_runs(&self.board_id, &rule.id, 100)
            .await
            .expect("the runs")
            .into_iter()
            .map(|run| run.reason)
            .collect()
    }

    pub(crate) async fn rule_now(&self, rule: &Automation) -> Automation {
        self.test
            .board_automation(&self.board_id, &rule.id)
            .await
            .expect("read")
            .expect("the rule")
    }
}

/// The value of `property` the card holds.
pub(crate) fn value<'b>(card: &'b Block, property: &str) -> Option<&'b Value> {
    card.fields
        .card_values()
        .and_then(|values| values.0.get(property))
}

/// A rule of the board, a run of it and a deadline it took, for the tests that look
/// at every table.
pub(crate) async fn a_rule_of(store: &Store, board_id: &str, card_id: &str, user_id: &str) {
    let rule_id = new_id();
    store
        .execute_unchecked(&format!(
            "INSERT INTO board_automations (id, container_id, name, trigger, actions, \
             owner_id, created_by, created_at, updated_at) VALUES ('{rule_id}', '{board_id}', \
             'Seen', '{{\"type\":\"commentAdded\"}}', \
             '[{{\"type\":\"addComment\",\"text\":\"Seen.\"}}]', '{user_id}', '{user_id}', \
             now(), now())"
        ))
        .await
        .expect("a rule");
    store
        .execute_unchecked(&format!(
            "INSERT INTO board_automation_runs (id, automation_id, card_id, outcome, \
             created_at) VALUES ('{}', '{rule_id}', '{card_id}', 'applied', now())",
            new_id()
        ))
        .await
        .expect("a run");
    store
        .execute_unchecked(&format!(
            "INSERT INTO board_automation_due_fired (automation_id, card_id, due_key, \
             fired_at) VALUES ('{rule_id}', '{card_id}', '2026-01-01', now())"
        ))
        .await
        .expect("a deadline taken");
}

pub(crate) async fn events(store: &Store, card_id: &str) -> Vec<fvoci_model::CardEvent> {
    let paging = Paging {
        page: 0,
        per_page: NonZeroU32::new(50).expect("not zero"),
    };
    store.card_events(card_id, paging).await.expect("events")
}

#[tokio::test]
async fn a_rule_runs_in_the_write_as_its_own_doing_and_is_answered_with_it() {
    let scene = scene().await;
    let rule = scene
        .make(json!({
            "name": "Triage bugs",
            "trigger": {"type": "propertyChanged", "propertyId": "kind", "to": "bug"},
            "conditions": [{"type": "isTopLevel"}],
            "actions": [
                {"type": "moveToColumn", "propertyId": "status", "optionId": "doing"},
                {"type": "addAssignee", "propertyId": "owner", "userId": scene.admin},
                {"type": "addComment", "text": "Triaged."},
                {"type": "notifyUsers", "userIds": [scene.admin]},
            ],
        }))
        .await;
    let (card, made) = scene.card("Crash", json!({"status": "todo"})).await;
    assert!(made.is_empty(), "a card made fires no rule of a change");
    let (card, made) = scene.set(&card.id, json!({"kind": "bug"})).await;
    assert_eq!(
        value(&card, "status"),
        Some(&json!("doing")),
        "answered moved"
    );
    assert_eq!(
        value(&card, "owner"),
        Some(&json!(scene.admin)),
        "and given"
    );
    let [comment] = made.as_slice() else {
        panic!("the comment the rule made is answered: {made:?}");
    };
    assert_eq!(comment.block_type, BlockType::Comment);
    assert_eq!(comment.parent_id, card.id);
    assert_eq!(
        comment.fields.get("automation"),
        Some(&json!({"id": rule.id, "name": "Triage bugs"})),
        "signed by the rule"
    );
    let by_rule: Vec<_> = events(&scene.test, &card.id)
        .await
        .into_iter()
        .filter(|event| event.automation.is_some())
        .collect();
    assert!(
        !by_rule.is_empty(),
        "the rule's changes are in the activity"
    );
    for event in &by_rule {
        assert_eq!(event.actor_id, None, "nobody's but the rule's: {event:?}");
        assert_eq!(
            event.automation.as_ref().map(|rule| rule.name.as_str()),
            Some("Triage bugs")
        );
    }
    let told = scene
        .test
        .texts_unchecked(&format!(
            "SELECT kind || '|' || COALESCE(automation_name, '') FROM notification_outbox \
             WHERE recipient_id = '{}' AND kind = 'automation'",
            scene.admin
        ))
        .await
        .expect("the outbox");
    assert_eq!(told, ["automation|Triage bugs"], "the admin is to be told");
    assert_eq!(scene.runs(&rule).await, [AutomationRunOutcome::Applied]);
    assert_eq!(
        scene.reasons(&rule).await,
        [None],
        "an applied run says no why"
    );
    scene.test.teardown().await;
}

#[tokio::test]
async fn what_a_rule_writes_fires_no_rule_a_ping_pong_stops_at_one_step() {
    let scene = scene().await;
    let ping = scene
        .make(json!({
            "name": "Ping",
            "trigger": {"type": "propertyChanged", "propertyId": "kind"},
            "actions": [{"type": "setProperty", "propertyId": "status",
                         "value": {"kind": "option", "optionId": "doing"}}],
        }))
        .await;
    let answer = scene
        .make(json!({
            "name": "Pong",
            "trigger": {"type": "propertyChanged", "propertyId": "status"},
            "actions": [{"type": "setProperty", "propertyId": "kind",
                         "value": {"kind": "option", "optionId": "idea"}}],
        }))
        .await;
    let (card, _) = scene.card("Ball", json!({})).await;
    let (card, _) = scene.set(&card.id, json!({"kind": "bug"})).await;
    assert_eq!(value(&card, "status"), Some(&json!("doing")), "ping ran");
    assert_eq!(value(&card, "kind"), Some(&json!("bug")), "pong did not");
    assert_eq!(scene.runs(&ping).await, [AutomationRunOutcome::Applied]);
    assert!(
        scene.runs(&answer).await.is_empty(),
        "the rule's write fired nothing"
    );
    let (card, _) = scene.set(&card.id, json!({"status": "done"})).await;
    assert_eq!(
        value(&card, "kind"),
        Some(&json!("idea")),
        "pong ran on a person's write"
    );
    assert_eq!(
        value(&card, "status"),
        Some(&json!("done")),
        "and ping not on pong's"
    );
    assert_eq!(scene.runs(&ping).await.len(), 1);
    assert_eq!(scene.runs(&answer).await, [AutomationRunOutcome::Applied]);
    scene.test.teardown().await;
}

#[tokio::test]
async fn a_rule_is_checked_against_its_board_and_kept_off_templates() {
    let scene = scene().await;
    let wrong = rule(json!({
        "name": "Wrong",
        "trigger": {"type": "propertyChanged", "propertyId": "nothing"},
        "actions": [{"type": "moveToColumn", "propertyId": "kind", "optionId": "nope"}],
    }));
    let refused = scene
        .test
        .create_board_automation(&scene.board_id, &new_id(), &wrong, &scene.admin)
        .await
        .expect_err("refused");
    let at = crate::board_forms::refused_at(&refused);
    assert!(at.contains(&"/trigger/propertyId".to_owned()), "{at:?}");
    assert!(at.contains(&"/actions/0/optionId".to_owned()), "{at:?}");
    let mut template = Container {
        id: new_id(),
        workspace_id: scene.test.workspace_id.clone(),
        is_template: true,
        created_by: scene.admin.clone(),
        ..Container::default()
    };
    scene
        .test
        .insert_container(&mut template, &scene.admin)
        .await
        .expect("a template");
    let fine = rule(json!({
        "name": "Fine",
        "trigger": {"type": "commentAdded"},
        "actions": [{"type": "addComment", "text": "Seen."}],
    }));
    let none = scene
        .test
        .create_board_automation(&template.id, &new_id(), &fine, &scene.admin)
        .await
        .expect_err("a template has none");
    assert!(matches!(none, StoreError::NotFound(_)), "{none:?}");
    let refused_by_the_database = scene
        .test
        .execute_unchecked(&format!(
            "INSERT INTO board_automations (id, container_id, name, trigger, actions, \
             created_at, updated_at) VALUES ('{}', '{}', 'Sneaky', \
             '{{\"type\":\"commentAdded\"}}', '[]', now(), now())",
            new_id(),
            template.id
        ))
        .await
        .expect_err("refused");
    assert!(
        refused_by_the_database
            .to_string()
            .contains("an automation is of a board of a shared organization"),
        "the trigger keeps it off a template: {refused_by_the_database}"
    );
    let (own, own_workspace) = common::in_own_space(&scene.test, &scene.admin).await;
    let mut personal = Container {
        id: new_id(),
        workspace_id: own_workspace,
        created_by: scene.admin.clone(),
        ..Container::default()
    };
    own.insert_container_with_admin(&mut personal, &scene.admin)
        .await
        .expect("a board of the admin's own space");
    let refused = own
        .create_board_automation(&personal.id, &new_id(), &fine, &scene.admin)
        .await
        .expect_err("a board of a person's own space has none");
    assert!(
        refused
            .to_string()
            .contains("an automation is of a board of a shared organization"),
        "{refused}"
    );
    scene.test.teardown().await;
}

#[tokio::test]
async fn a_board_has_at_most_fifty_rules() {
    let scene = scene().await;
    let settings = json!({
        "name": "Again",
        "trigger": {"type": "commentAdded"},
        "actions": [{"type": "addComment", "text": "Seen."}],
    });
    for _ in 0..fvoci_model::AUTOMATIONS_PER_BOARD {
        scene.make(settings.clone()).await;
    }
    let refused = scene
        .test
        .create_board_automation(&scene.board_id, &new_id(), &rule(settings), &scene.admin)
        .await
        .expect_err("one more is refused");
    assert!(matches!(refused, StoreError::Refused(_)), "{refused:?}");
    scene.test.teardown().await;
}
