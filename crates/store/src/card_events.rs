//! The activity of cards (`card_events`): who made a card, changed its title, the value
//! of one of its properties, its parent card or whether it is a template, or brought it
//! back from the trash, and when ([`fvoci_model::CardEvent`]).
//!
//! Every write of a block passes through [`crate::blocks`], which notes here what it
//! made or changed of a card in the write's transaction: a new card in its own line, a
//! change in a line for each thing that changed ([`fvoci_model::card_changes`]). A copy,
//! a card made from a template, an import and the next card of one that repeats are
//! new cards, each its line `created`; what such a write changes of a card that was
//! there, which says what was said before, is not noted.
//!
//! The same person changing the same thing of a card again within
//! [`MERGE_WITHIN_MILLIS`], with nobody else's change of it between, changes the line
//! of the first change rather than adding one, and a change back to what it was takes
//! the line away: a number saved as it is typed leaves one line. A card keeps
//! [`KEPT_PER_CARD`] lines, the newest.
//!
//! A line hangs on no block by a key, as the versions of a body do: the lines of a card
//! in the trash stay and go on when it comes back, and go when it is gone for good,
//! with its board, or with its organization ([`forget_gone_cards`]). The erasure of an
//! account leaves the lines it did without its identifier and its token's name
//! ([`forget_actor`]).

use fvoci_model::{
    Block, BlockType, CardChange, CardEvent, CardEventAutomation, CardEventKind, PropertyValue,
    card_changes, new_id,
};
use serde_json::Value;

use crate::Store;
use crate::blocks::Paging;
use crate::db::{Id, OptId, Param, Row, Scope, Sql, SqlFragment, Time};
use crate::error::StoreError;
use crate::notification_noting::Telling;

/// How long after a line its person's next change of the same thing joins it, in
/// milliseconds: five minutes, the time a field edited on is saved over and over in.
pub(crate) const MERGE_WITHIN_MILLIS: i64 = 5 * 60 * 1000;

/// How many lines a card keeps, the newest: past it the oldest go. Five hundred is more
/// than a card's life on a board of a team usually has, and bounds the table.
pub(crate) const KEPT_PER_CARD: i64 = 500;

/// The columns of a line as [`event_of`] reads them.
const COLUMNS: &str = "id, kind, property_id, before_value, after_value, actor_id, \
                       actor_token_name, created_at, updated_at, automation_id, \
                       automation_name";

/// Who did a write, as its lines say it: the person (none for a write of nobody's,
/// which a copy by the server is), the token an agent wrote through, and the rule of
/// the board that wrote it (with no person).
#[derive(Debug, Clone, PartialEq, Eq)]
struct Actor {
    id: Option<String>,
    token_name: Option<String>,
    rule: Option<(String, String)>,
}

impl Actor {
    fn of(scope: &Scope<'_>, user_id: &str) -> Self {
        Self::of_change(scope, user_id, None)
    }

    /// The actor of a change of the property `property_id` (`None` for none): the rule
    /// that set it, where the rules write their values together.
    fn of_change(scope: &Scope<'_>, user_id: &str, property_id: Option<&str>) -> Self {
        Self {
            id: (!user_id.is_empty()).then(|| user_id.to_owned()),
            token_name: scope.agent().map(|agent| agent.token_name.to_owned()),
            rule: scope
                .rule_of(property_id)
                .map(|rule| (rule.id.clone(), rule.name.clone())),
        }
    }

    /// The identifier of the rule, or nothing.
    fn rule_id(&self) -> &str {
        self.rule.as_ref().map_or("", |(id, _)| id.as_str())
    }

    /// The name of the rule, or `None`.
    fn rule_name(&self) -> Option<String> {
        self.rule.as_ref().map(|(_, name)| name.clone())
    }
}

/// Notes that `block`, which was just stored new, was made, if it is a card.
pub(crate) async fn note_created(
    scope: &mut Scope<'_>,
    block: &Block,
    user_id: &str,
) -> Result<(), StoreError> {
    if block.block_type != BlockType::Card {
        return Ok(());
    }
    let actor = Actor::of(scope, user_id);
    let at = block.created_at;
    insert(scope, block, &actor, CardEventKind::Created, at).await
}

/// How many lines are written in one statement, by [`note_created_many`] and for the
/// changes of a write: thirteen values a line, well within what PostgreSQL binds in one.
const LINES_PER_STATEMENT: usize = 500;

/// Notes that the cards among `blocks`, which were just stored new, were made, as
/// [`note_created`] notes each, [`LINES_PER_STATEMENT`] in one statement.
pub(crate) async fn note_created_many(
    scope: &mut Scope<'_>,
    blocks: &[Block],
    user_id: &str,
) -> Result<(), StoreError> {
    let actor = Actor::of(scope, user_id);
    let cards: Vec<&Block> = blocks
        .iter()
        .filter(|block| block.block_type == BlockType::Card)
        .collect();
    for chunk in cards.chunks(LINES_PER_STATEMENT) {
        let mut sql = scope.sql([INSERT_EVENTS, "VALUES "]);
        sql.changing_no_access();
        for (index, block) in chunk.iter().enumerate() {
            sql.push(if index == 0 { "(" } else { ", (" });
            push_line(
                &mut sql,
                block,
                &actor,
                CardEventKind::Created,
                block.created_at,
            );
        }
        scope.execute(sql).await?;
    }
    Ok(())
}

/// Notes what a write of the card `block` changed of it, which was `existing`, unless
/// the write tells nobody ([`Telling::Nobody`]): a copy's or an import's, which says
/// what was said before.
pub(crate) async fn note_changes(
    scope: &mut Scope<'_>,
    existing: &Block,
    block: &Block,
    user_id: &str,
    telling: Telling,
) -> Result<(), StoreError> {
    if block.block_type != BlockType::Card || matches!(telling, Telling::Nobody) {
        return Ok(());
    }
    let changes = card_changes(existing, block);
    if changes.is_empty() {
        return Ok(());
    }
    let now = block.updated_at;
    let last = last_lines(scope, &block.id, &changes).await?;
    let mut lines = Vec::with_capacity(changes.len());
    for change in changes {
        let actor = Actor::of_change(scope, user_id, change.property_id.as_deref());
        let joined = last
            .iter()
            .find(|line| line.is_of(&change) && line.joins(&actor, now));
        match joined {
            Some(line) => join(scope, block, line, &actor, &change, now).await?,
            None => lines.push((actor, change)),
        }
    }
    insert_changes(scope, block, &lines, now).await
}

/// Notes that the cards among `blocks`, which just came back from the trash, did so.
pub(crate) async fn note_restored(
    scope: &mut Scope<'_>,
    blocks: &[Block],
    user_id: &str,
    now: i64,
) -> Result<(), StoreError> {
    let actor = Actor::of(scope, user_id);
    for block in blocks
        .iter()
        .filter(|block| block.block_type == BlockType::Card)
    {
        insert(scope, block, &actor, CardEventKind::Restored, now).await?;
        keep_the_newest(scope, &block.id).await?;
    }
    Ok(())
}

/// The last line of a thing of a card, as a change of the thing asks of it.
struct LastLine {
    id: String,
    kind: String,
    property_id: Option<String>,
    actor_id: String,
    token_name: Option<String>,
    rule_id: String,
    before: PropertyValue,
    updated_at: i64,
}

impl LastLine {
    /// Whether the line is of the thing `change` changes.
    fn is_of(&self, change: &CardChange) -> bool {
        self.kind == change.kind.as_str() && self.property_id == change.property_id
    }

    /// Whether a change by `actor` at `now` joins the line: the same person's, through
    /// the same token or rule, within [`MERGE_WITHIN_MILLIS`].
    fn joins(&self, actor: &Actor, now: i64) -> bool {
        actor.id.as_deref().unwrap_or_default() == self.actor_id
            && actor.token_name == self.token_name
            && actor.rule_id() == self.rule_id
            && now.saturating_sub(self.updated_at) <= MERGE_WITHIN_MILLIS
    }
}

/// The last line of each thing `changes` change of the card `card_id` that has one,
/// in one statement: for each, the card's newest line of it by the card's index, as a
/// change alone asks.
async fn last_lines(
    scope: &mut Scope<'_>,
    card_id: &str,
    changes: &[CardChange],
) -> Result<Vec<LastLine>, StoreError> {
    let mut sql = scope.sql(
        "SELECT c.kind, c.property_id, e.id, e.actor_id, \
         e.actor_token_name, e.before_value, e.updated_at, e.automation_id FROM (VALUES ",
    );
    for (index, change) in changes.iter().enumerate() {
        sql.push(if index == 0 { "(" } else { ", (" })
            .bind(change.kind.as_str())
            .push("::text, ")
            .bind(Param::OptText(change.property_id.clone()))
            .push("::text)");
    }
    sql.push(
        ") AS c(kind, property_id) CROSS JOIN LATERAL (SELECT id, actor_id, \
         actor_token_name, before_value, updated_at, automation_id FROM card_events \
         WHERE card_id = ",
    )
    .bind(Id(card_id))
    .push(
        " AND kind = c.kind AND property_id IS NOT DISTINCT FROM c.property_id \
         ORDER BY updated_at DESC, id DESC LIMIT 1) AS e",
    );
    scope
        .fetch_all(sql)
        .await?
        .iter()
        .map(|row| {
            Ok(LastLine {
                kind: row.text(0)?,
                property_id: row.opt_text(1)?,
                id: row.id(2)?,
                actor_id: row.id(3)?,
                token_name: row.opt_text(4)?,
                before: row.json_as(5, "before_value")?,
                updated_at: row.time(6)?,
                rule_id: row.id(7)?,
            })
        })
        .collect()
}

/// Notes `change` in `line`, its person's last of the same thing: the line takes the
/// change's value, or goes where the change takes the thing back to what the line
/// says it was.
async fn join(
    scope: &mut Scope<'_>,
    block: &Block,
    line: &LastLine,
    actor: &Actor,
    change: &CardChange,
    now: i64,
) -> Result<(), StoreError> {
    let mut sql = if line.before == change.after {
        scope.sql("DELETE FROM card_events WHERE id = ")
    } else {
        let mut sql = scope.sql("UPDATE card_events SET after_value = ");
        sql.bind(json_param(&change.after)?)
            .push_bind(", updated_at = ", Time(now));
        if let Some(name) = actor.rule_name() {
            sql.push_bind(", automation_name = ", name);
        }
        sql.push(" WHERE id = ");
        sql
    };
    // With its card, so that PostgreSQL finds the line by the card's index: its key
    // leads with the organization, which the wall asks of every row.
    sql.changing_no_access()
        .bind(Id(&line.id))
        .push_bind(" AND card_id = ", Id(&block.id));
    scope.execute(sql).await?;
    Ok(())
}

/// Writes the lines of the changes `lines` of `block` at `now`, each by its actor, in
/// statements of [`LINES_PER_STATEMENT`], and takes away what the card keeps no more.
async fn insert_changes(
    scope: &mut Scope<'_>,
    block: &Block,
    lines: &[(Actor, CardChange)],
    now: i64,
) -> Result<(), StoreError> {
    if lines.is_empty() {
        return Ok(());
    }
    for chunk in lines.chunks(LINES_PER_STATEMENT) {
        let mut sql = scope.sql([INSERT_EVENTS, "VALUES "]);
        sql.changing_no_access();
        for (index, (actor, change)) in chunk.iter().enumerate() {
            sql.push(if index == 0 { "(" } else { ", (" })
                .bind(Id(&new_id()))
                .push_bind(", ", Id(&block.container_id))
                .push_bind(", ", Id(&block.id))
                .push_bind(", ", OptId(actor.id.as_deref().unwrap_or_default()))
                .push_bind(", ", Param::OptText(actor.token_name.clone()))
                .push_bind(", ", OptId(actor.rule_id()))
                .push_bind(", ", Param::OptText(actor.rule_name()))
                .push_bind(", ", change.kind.as_str())
                .push_bind(", ", Param::OptText(change.property_id.clone()))
                .push_bind(", ", json_param(&change.before)?)
                .push_bind(", ", json_param(&change.after)?)
                .push_bind(", ", Time(now))
                .push_bind(", ", Time(now))
                .push(")");
        }
        scope.execute(sql).await?;
    }
    keep_the_newest(scope, &block.id).await
}

/// The beginning of a statement that writes lines, up to their values.
const INSERT_EVENTS: &str = "INSERT INTO card_events (id, container_id, card_id, actor_id, \
                             actor_token_name, automation_id, automation_name, kind, \
                             property_id, before_value, after_value, created_at, updated_at) ";

/// Writes a line of `kind` with no values, `created` or `restored`, at `at`: no other
/// line joins it. A card made has no line before it.
async fn insert(
    scope: &mut Scope<'_>,
    block: &Block,
    actor: &Actor,
    kind: CardEventKind,
    at: i64,
) -> Result<(), StoreError> {
    let mut sql = scope.sql([INSERT_EVENTS, "VALUES ("]);
    sql.changing_no_access();
    push_line(&mut sql, block, actor, kind, at);
    scope.execute(sql).await?;
    Ok(())
}

/// Appends the values of a line of `kind` of `block` by `actor` at `at`, with no
/// property and no values, after its `(`, and its `)`.
fn push_line(sql: &mut Sql, block: &Block, actor: &Actor, kind: CardEventKind, at: i64) {
    sql.bind(Id(&new_id()))
        .push_bind(", ", Id(&block.container_id))
        .push_bind(", ", Id(&block.id))
        .push_bind(", ", OptId(actor.id.as_deref().unwrap_or_default()))
        .push_bind(", ", Param::OptText(actor.token_name.clone()))
        .push_bind(", ", OptId(actor.rule_id()))
        .push_bind(", ", Param::OptText(actor.rule_name()))
        .push_bind(", ", kind.as_str())
        .push(", NULL, NULL, NULL")
        .push_bind(", ", Time(at))
        .push_bind(", ", Time(at))
        .push(")");
}

/// A value of a line as it is stored: SQL `NULL` for none.
fn json_param(value: &Value) -> Result<Param, StoreError> {
    Param::opt_jsonb((!value.is_null()).then_some(value))
}

/// Takes away the lines of the card past the [`KEPT_PER_CARD`] newest.
async fn keep_the_newest(scope: &mut Scope<'_>, card_id: &str) -> Result<(), StoreError> {
    let mut sql = scope.sql("SELECT updated_at, id FROM card_events WHERE card_id = ");
    sql.bind(Id(card_id))
        .push(" ORDER BY updated_at DESC, id DESC LIMIT 1 OFFSET ")
        .bind(KEPT_PER_CARD);
    let Some(first_gone) = scope.fetch_optional(sql).await? else {
        return Ok(());
    };
    let (at, id) = (first_gone.time(0)?, first_gone.id(1)?);
    let mut sql = scope.sql("DELETE FROM card_events WHERE card_id = ");
    sql.changing_no_access()
        .bind(Id(card_id))
        .push_bind(" AND (updated_at < ", Time(at))
        .push_bind(" OR (updated_at = ", Time(at))
        .push_bind(" AND id <= ", Id(&id))
        .push("))");
    scope.execute(sql).await?;
    Ok(())
}

/// Forgets the lines of cards that are gone for good, neither among the blocks nor in
/// the trash: where the versions of their bodies go ([`crate::block_derived`]).
pub(crate) async fn forget_gone_cards(scope: &mut Scope<'_>) -> Result<(), StoreError> {
    let mut statement = SqlFragment::of(&[
        "DELETE FROM card_events WHERE NOT EXISTS (SELECT 1 FROM blocks b \
         WHERE b.id = card_events.card_id",
    ]);
    statement
        .push_fragment(&scope.same_organization(&[("b", "card_events")]))
        .push(
            ") AND NOT EXISTS (SELECT 1 FROM deleted_blocks d \
             WHERE d.id = card_events.card_id",
        )
        .push_fragment(&scope.same_organization(&[("d", "card_events")]))
        .push(")");
    let mut sql = scope.sql(&statement);
    sql.changing_no_access();
    scope.execute(sql).await?;
    Ok(())
}

/// Leaves the lines `user_id` did, in every organization the scope reaches, without
/// who did them: the identifier and the name of the token go, the lines stay. For the
/// last step of the erasure of the account, whose row stays as an identifier alone.
pub(crate) async fn forget_actor(scope: &mut Scope<'_>, user_id: &str) -> Result<(), StoreError> {
    let mut sql = scope
        .sql("UPDATE card_events SET actor_id = NULL, actor_token_name = NULL WHERE actor_id = ");
    sql.changing_no_access().bind(Id(user_id));
    scope.execute(sql).await?;
    Ok(())
}

/// Reads a line as [`COLUMNS`] has it.
fn event_of(row: &Row) -> Result<CardEvent, StoreError> {
    let kind = row.text(1)?;
    let kind = kind.parse().map_err(|_| StoreError::Corrupt {
        column: "card_events.kind",
        reason: format!("`{kind}` is no kind of a card's activity"),
    })?;
    let nonempty = |text: String| (!text.is_empty()).then_some(text);
    Ok(CardEvent {
        id: row.id(0)?,
        kind,
        property_id: row.opt_text(2)?,
        before: row.json_as(3, "card_events.before_value")?,
        after: row.json_as(4, "card_events.after_value")?,
        actor_id: nonempty(row.id(5)?),
        actor_token_name: row.opt_text(6)?,
        automation: match (row.opt_id(9)?, row.opt_text(10)?) {
            (Some(id), Some(name)) => Some(CardEventAutomation { id, name }),
            _ => None,
        },
        created_at: row.time(7)?,
        updated_at: row.time(8)?,
    })
}

impl Store {
    /// One page of the activity of the card `card_id`, the newest first: by when each
    /// line was last written, then by its identifier.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the lines cannot be read, and
    /// [`StoreError::Corrupt`] if one cannot be read as a line.
    pub async fn card_events(
        &self,
        card_id: &str,
        paging: Paging,
    ) -> Result<Vec<CardEvent>, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope.sql(["SELECT ", COLUMNS, " FROM card_events WHERE card_id = "]);
            sql.bind(Id(card_id))
                .push(" ORDER BY updated_at DESC, id DESC LIMIT ")
                .bind(i64::from(paging.per_page.get()))
                .push_bind(" OFFSET ", paging.offset());
            scope.fetch_all(sql).await?.iter().map(event_of).collect()
        })
        .await
    }
}
