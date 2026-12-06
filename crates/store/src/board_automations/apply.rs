//! What the rules that run write: the values of the card (those of every rule that fired
//! on it, in one write of it), the comments each makes and the rows of the notification
//! list for whom it tells, each as a rule's doing and no person's ([`ActingRule`] on the
//! scope while it writes).

use fvoci_model::{
    Block, BlockPatch, BlockType, Body, JsonMap, NotificationKind, OrgKind, PropertyChanges, new_id,
};
use serde_json::{Value, json};

use super::ActingRule;
use crate::blocks;
use crate::body_versions::BodyWrite;
use crate::db::{Id, Param, Scope, Time};
use crate::error::StoreError;
use crate::notification_noting::Telling;

/// Writes `values`, which the rules that fired on the card `card_id` set, in one write
/// of the card: the change of each property as the doing of the rule `rules` names for
/// it, the last to set it (its card event, and the notice of whom it gives the card
/// to), and of no person's.
///
/// # Errors
///
/// Returns the store's error; the write it is part of fails with it.
pub(super) async fn write_values(
    scope: &mut Scope<'_>,
    card_id: &str,
    values: &JsonMap,
    rules: Vec<(String, ActingRule)>,
) -> Result<(), StoreError> {
    scope.act_as_rules_of_values(rules);
    let patch = values_patch(values);
    let written = blocks::patch_block(
        scope,
        card_id,
        &patch,
        "",
        BodyWrite::Whole,
        Telling::Written,
    )
    .await;
    scope.act_as_rules_of_values(Vec::new());
    written.map(|_| ())
}

/// Writes the `comments` on `card` as `rule`'s doing; returns the identifiers of the
/// comments made.
///
/// # Errors
///
/// Returns the store's error; the write it is part of fails with it.
pub(super) async fn write_comments(
    scope: &mut Scope<'_>,
    rule: &ActingRule,
    card: &Block,
    comments: &[String],
) -> Result<Vec<String>, StoreError> {
    if comments.is_empty() {
        return Ok(Vec::new());
    }
    scope.act_as_rule(Some(rule.clone()));
    let result = insert_comments(scope, card, comments).await;
    scope.act_as_rule(None);
    result
}

async fn insert_comments(
    scope: &mut Scope<'_>,
    card: &Block,
    comments: &[String],
) -> Result<Vec<String>, StoreError> {
    let mut made = Vec::with_capacity(comments.len());
    for text in comments {
        // Signed by the rule as it is stored, under `act_as_rule` (`comment_places::sign`).
        let mut comment = Block {
            id: new_id(),
            container_id: card.container_id.clone(),
            parent_id: card.id.clone(),
            block_type: BlockType::Comment,
            body: Some(body_of(text)),
            ..Block::default()
        };
        blocks::insert_block(scope, &mut comment, "").await?;
        made.push(comment.id);
    }
    Ok(made)
}

/// The patch that sets `values` among those of a card, `null` taking one away.
pub(super) fn values_patch(values: &JsonMap) -> BlockPatch {
    let mut changes = PropertyChanges::default();
    for (property_id, value) in values {
        if value.is_null() {
            changes.deleted.push(property_id.clone());
        } else {
            changes.updated.insert(property_id.clone(), value.clone());
        }
    }
    BlockPatch {
        property_changes: changes,
        ..BlockPatch::default()
    }
}

/// A comment's body that says `text`: a paragraph for each of its lines.
fn body_of(text: &str) -> Body {
    let paragraphs: Vec<Value> = text
        .lines()
        .map(|line| {
            if line.is_empty() {
                json!({ "type": "paragraph" })
            } else {
                json!({ "type": "paragraph", "content": [{ "type": "text", "text": line }] })
            }
        })
        .collect();
    Body::from_stored(json!({ "type": "doc", "content": paragraphs }))
}

/// Notes on the notification list that `users` may be told of what the rule did on
/// `card`: as the list notes anything, for accounts that are not gone, on a board that
/// is no template of an organization people work in together. The server tells them
/// when it works the row off, if they read the card then. The card is where it
/// happened: a row of it that waits is noted again, and a line made of it within the
/// hour counts it already. Answers whom the list took, in the order of their ids.
pub(super) async fn notify(
    scope: &mut Scope<'_>,
    rule: &ActingRule,
    card: &Block,
    users: &[String],
) -> Result<Vec<String>, StoreError> {
    let now = scope.now_millis();
    let mut sql = scope.sql(
        "INSERT INTO notification_outbox (org_id, recipient_id, kind, source_id, block_id, \
         container_id, actor_id, automation_name, seq, due_at) SELECT w.org_id, u.id, ",
    );
    sql.bind(NotificationKind::Automation.as_str())
        .push_bind(", ", Id(&card.id))
        .push_bind(", ", Id(&card.id))
        .push_bind(", bo.id, NULL, ", Param::OptText(Some(rule.name.clone())))
        .push_bind(", ", now)
        .push_bind(", ", Time(now))
        .push(" FROM containers AS bo JOIN workspaces AS w ON w.id = bo.workspace_id")
        .push(&scope.same_organization(&[("w", "bo")]))
        .push(" JOIN organizations AS o ON o.id = w.org_id JOIN users AS u ON u.id IN (")
        .bind_list(users.iter().map(|user| Id(user)))
        .push_bind(
            ") WHERE u.deleted_at IS NULL AND u.erased_at IS NULL \
             AND u.processing_suspended_at IS NULL AND w.deleted_at IS NULL \
             AND o.deleted_at IS NULL AND bo.id = ",
            Id(&card.container_id),
        )
        .push_bind(" AND bo.is_template = ", false)
        .push_bind(" AND o.kind = ", OrgKind::Shared.as_str())
        .push(
            " ORDER BY u.id ON CONFLICT (org_id, recipient_id, kind, source_id) \
             DO UPDATE SET seq = notification_outbox.seq + 1, due_at = excluded.due_at, \
             attempts = 0, automation_name = excluded.automation_name \
             RETURNING recipient_id::text",
        );
    let mut told: Vec<String> = scope.all(sql).await?;
    told.sort();
    Ok(told)
}
