//! What the webhooks of an organization are to be posted: noted in the transaction of
//! the write that it tells of, one row an endpoint that hears of it
//! (`webhook_deliveries`), and posted afterwards by the server that holds the lock
//! ([`crate::webhook_deliveries`]). A write that is rolled back takes its rows with it,
//! and a server that stops leaves them for the next.
//!
//! An event is noted for the boards of an organization people work in together alone:
//! a card or a comment of a board that is no template, in a workspace an endpoint
//! hears of; and for the members of such an organization. Nothing of an account's own
//! space is: it has no endpoint (`webhook_endpoints_of_shared_organizations`), and the
//! statements here join the organization's `kind` besides. A row names what happened by
//! identifiers, and its doer only where they are a member of the organization.
//!
//! What is not told card by card: a board that goes to the trash whole, a card that is
//! a template, and what is made with its board ([`Posting::WithTheirBoard`]): a board
//! copied whole, made from a template or brought in from an archive, and the cards a
//! new board is made with. A board's worth of `card.created` would set off whatever a
//! receiver does for a new card once a card; nor is anything posted for the board
//! itself, which no event names. A card copied alone, and the next card of one that
//! repeats, are made on a board that is there, and posted. The bodies a copy is given
//! once its files are copied are the rest of the copy, no change. A card changed again
//! before its change was first tried is told of once
//! (`webhook_deliveries_unsent_change_key`): the second change holds that row until it
//! commits, so that the drain, which skips the rows a write holds, posts it only after.
//! Were the row taken and posted meanwhile, the change would be told of by a post sent
//! before it was there to be read.
//!
//! A batch of writes notes the changes of its cards in one statement at its end
//! ([`hold_changes`], [`note_held_changes`]), not one a card.

use fvoci_model::{Block, BlockType, OrgKind, OrgRole, TEMPLATE_FIELD, WebhookEventType, new_id};

use crate::db::{Id, OptId, Param, RowLock, Scope, Time, Unranked};
use crate::error::StoreError;

/// How many events one statement notes, with six parameters each.
const BATCH: usize = 200;

/// One event of a board, as it is noted.
#[derive(Debug, Clone, Copy)]
struct BoardEvent<'a> {
    kind: WebhookEventType,
    board_id: &'a str,
    card_id: &'a str,
    comment_id: &'a str,
    form_id: &'a str,
}

impl<'a> BoardEvent<'a> {
    fn of_card(kind: WebhookEventType, card: &'a Block) -> Self {
        Self {
            kind,
            board_id: &card.container_id,
            card_id: &card.id,
            comment_id: "",
            form_id: "",
        }
    }
}

/// The change of a card, held to be noted at the end of its batch.
#[derive(Debug, Clone)]
pub(crate) struct HeldChange {
    /// The card's board.
    board: String,
    /// The card.
    card: String,
    /// Who changed it.
    actor: String,
}

/// The changes of cards a batch holds, from [`hold_changes`] to [`note_held_changes`].
#[derive(Debug)]
#[must_use = "the held changes are noted by `note_held_changes`"]
pub(crate) struct Holding {
    /// Whether this batch began holding them: one within another leaves them to it.
    outermost: bool,
}

/// Holds the changes of cards the scope notes from now on, to be noted in one statement
/// at the end of the batch ([`note_held_changes`]), not one a card. A batch that fails
/// rolls back, its changes with it.
pub(crate) fn hold_changes(scope: &mut Scope<'_>) -> Holding {
    Holding {
        outermost: scope.hold_changes(),
    }
}

/// Notes the changes held since `holding` began, a statement a writer (one, in a batch
/// of one writer), and holds none from now on; within another batch, leaves them to it.
pub(crate) async fn note_held_changes(
    scope: &mut Scope<'_>,
    holding: Holding,
) -> Result<(), StoreError> {
    if !holding.outermost {
        return Ok(());
    }
    let held = scope.take_held_changes();
    let mut actors: Vec<&str> = Vec::new();
    for change in &held {
        if !actors.contains(&change.actor.as_str()) {
            actors.push(&change.actor);
        }
    }
    for actor_id in actors {
        let events: Vec<BoardEvent<'_>> = held
            .iter()
            .filter(|change| change.actor == actor_id)
            .map(|change| BoardEvent {
                kind: WebhookEventType::CardUpdated,
                board_id: &change.board,
                card_id: &change.card,
                comment_id: "",
                form_id: "",
            })
            .collect();
        note_board_events(scope, &events, actor_id).await?;
    }
    Ok(())
}

/// Whether a block is a card the webhooks hear of: no template of its board's cards.
fn is_told_card(block: &Block) -> bool {
    block.block_type == BlockType::Card && !block.is_template()
}

/// Whether a block is a comment on a card: one on a page or a unit is no board's.
fn is_told_comment(block: &Block) -> bool {
    block.block_type == BlockType::Comment && !block.parent_id.is_empty()
}

/// Whether the cards and the comments a write makes are posted, each.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Posting {
    /// Each, to the endpoints that hear of it.
    Each,
    /// None: they are made with their board, which no event names.
    WithTheirBoard,
}

/// Notes the cards and the comments of `blocks`, just made by `actor_id`, as `posting`
/// says.
pub(crate) async fn note_made(
    scope: &mut Scope<'_>,
    blocks: &[Block],
    actor_id: &str,
    posting: Posting,
) -> Result<(), StoreError> {
    if posting == Posting::WithTheirBoard {
        return Ok(());
    }
    let events: Vec<BoardEvent<'_>> = blocks
        .iter()
        .filter_map(|block| {
            if is_told_card(block) {
                Some(BoardEvent::of_card(WebhookEventType::CardCreated, block))
            } else if is_told_comment(block) {
                Some(BoardEvent {
                    kind: WebhookEventType::CommentAdded,
                    board_id: &block.container_id,
                    card_id: &block.parent_id,
                    comment_id: &block.id,
                    form_id: "",
                })
            } else {
                None
            }
        })
        .collect();
    note_board_events(scope, &events, actor_id).await
}

/// Notes the cards of `blocks`, just brought back from the trash by `actor_id`: each is
/// made again, for whoever was told it went. The comments that come back with them are
/// no new comments.
pub(crate) async fn note_restored(
    scope: &mut Scope<'_>,
    blocks: &[Block],
    actor_id: &str,
) -> Result<(), StoreError> {
    let events: Vec<BoardEvent<'_>> = blocks
        .iter()
        .filter(|block| is_told_card(block))
        .map(|card| BoardEvent::of_card(WebhookEventType::CardCreated, card))
        .collect();
    note_board_events(scope, &events, actor_id).await
}

/// Notes the change of the card `before` to `after` by `actor_id`, if anything of it
/// changed that the card's readers see: its title, its values, its body, or its parent;
/// at the end of the batch, while one holds the changes ([`hold_changes`]).
pub(crate) async fn note_changed(
    scope: &mut Scope<'_>,
    before: &Block,
    after: &Block,
    actor_id: &str,
) -> Result<(), StoreError> {
    if !is_told_card(after)
        || (before.title == after.title
            && before.fields == after.fields
            && before.body == after.body
            && before.parent_id == after.parent_id)
    {
        return Ok(());
    }
    if let Some(held) = scope.held_changes() {
        held.push(HeldChange {
            board: after.container_id.clone(),
            card: after.id.clone(),
            actor: actor_id.to_owned(),
        });
        return Ok(());
    }
    let event = BoardEvent::of_card(WebhookEventType::CardUpdated, after);
    note_board_events(scope, &[event], actor_id).await
}

/// Notes the cards of `blocks` going to the trash by `actor_id`, while their board is
/// there to say whose they are.
pub(crate) async fn note_trashed(
    scope: &mut Scope<'_>,
    blocks: &[Block],
    actor_id: &str,
) -> Result<(), StoreError> {
    let events: Vec<BoardEvent<'_>> = blocks
        .iter()
        .filter(|block| is_told_card(block))
        .map(|card| BoardEvent::of_card(WebhookEventType::CardDeleted, card))
        .collect();
    note_board_events(scope, &events, actor_id).await
}

/// Notes that the form `form_id` made the card `card`: sent by nobody the organization
/// names.
pub(crate) async fn note_form_submitted(
    scope: &mut Scope<'_>,
    form_id: &str,
    card: &Block,
) -> Result<(), StoreError> {
    let event = BoardEvent {
        kind: WebhookEventType::FormSubmitted,
        board_id: &card.container_id,
        card_id: &card.id,
        comment_id: "",
        form_id,
    };
    note_board_events(scope, &[event], "").await
}

/// Notes that `user_id` became a member of the handle's organization as `role`, or
/// left it (`role` `None`), by `actor_id`'s doing: for the endpoints of the whole
/// organization.
pub(crate) async fn note_member(
    scope: &mut Scope<'_>,
    user_id: &str,
    role: Option<OrgRole>,
    actor_id: &str,
) -> Result<(), StoreError> {
    let kind = if role.is_some() {
        WebhookEventType::MemberJoined
    } else {
        WebhookEventType::MemberLeft
    };
    let now = scope.now_millis();
    let mut sql = scope.sql(
        "INSERT INTO webhook_deliveries (org_id, endpoint_id, event_id, event_type, \
         member_id, member_role, actor_id, created_at, due_at) \
         SELECT e.org_id, e.id, ",
    );
    sql.bind(Id(&new_id()))
        .push_bind(", ", kind.as_str())
        .push_bind(", ", Id(user_id))
        .push_bind(
            ", ",
            Param::OptText(role.map(|role| role.as_str().to_owned())),
        )
        .push(
            ", (SELECT om.user_id FROM organization_members AS om \
             WHERE om.org_id = o.id AND om.user_id = ",
        )
        .bind(OptId(actor_id))
        .push_bind("), ", Time(now))
        .push_bind(", ", Time(now))
        .push(
            " FROM organizations AS o JOIN webhook_endpoints AS e ON e.org_id = o.id \
             AND e.enabled AND e.workspace_id IS NULL \
             AND e.events @> jsonb_build_array(",
        )
        .bind(kind.as_str())
        .push_bind("::text) WHERE o.id = ", scope.org()?)
        .push_bind(" AND o.kind = ", OrgKind::Shared.as_str())
        // As a change of a card holds them (`note_board_events`), in one order.
        .push(" ORDER BY e.id")
        .push_lock(scope.unranked_row_lock(
            Unranked::EndpointsBeforeTheirDeliveries,
            RowLock::Share.of("e"),
        ));
    scope.execute(sql).await?;
    Ok(())
}

/// Forgets that the account `user_id`, being erased, did what the deliveries still
/// kept name it as having done, and registered the endpoints it registered, as its
/// lines of a card's activity forget it (`card_events::forget_actor`): a delivery owed
/// is posted with `actorId` null, and an endpoint says no one registered it. A delivery
/// naming it as the member who joined or left stays until the retention takes it: it
/// is what a receiver ends the member's access by, and names nothing but the
/// identifier its row of `users` keeps.
pub(crate) async fn forget_actor(scope: &mut Scope<'_>, user_id: &str) -> Result<(), StoreError> {
    // The endpoints' rows before the deliveries', as a settling holds them, and all of
    // them at once, in the order a write that notes events holds them: a write may
    // hold a row naming the account and wait for another endpoint of the account's.
    let mut sql = scope.sql("SELECT e.id FROM webhook_endpoints AS e WHERE e.created_by = ");
    sql.bind(Id(user_id))
        .push(
            " OR EXISTS (SELECT 1 FROM webhook_deliveries AS d \
             WHERE d.org_id = e.org_id AND d.endpoint_id = e.id AND d.actor_id = ",
        )
        .bind(Id(user_id))
        .push(") ORDER BY e.id")
        .push_lock(scope.unranked_row_lock(
            Unranked::EndpointsBeforeTheirDeliveries,
            RowLock::NoKeyUpdate.of("e"),
        ));
    scope.execute(sql).await?;
    let mut sql = scope.sql("UPDATE webhook_endpoints SET created_by = NULL WHERE created_by = ");
    sql.bind(Id(user_id));
    scope.execute(sql).await?;
    let mut sql = scope.sql("UPDATE webhook_deliveries SET actor_id = NULL WHERE actor_id = ");
    sql.bind(Id(user_id));
    scope.execute(sql).await?;
    Ok(())
}

/// Notes `events`, done by `actor_id`, for every enabled endpoint of their board's
/// organization that hears of their type there, each event under an identifier of its
/// own. Nothing is noted for a board of a template or of an account's own space, nor
/// for a comment on a template of a board's cards.
async fn note_board_events(
    scope: &mut Scope<'_>,
    events: &[BoardEvent<'_>],
    actor_id: &str,
) -> Result<(), StoreError> {
    let now = scope.now_millis();
    // One statement may not take the row it noted a change of a card in twice: a card's
    // change is noted once, the first time it comes.
    let mut changed = std::collections::HashSet::new();
    let events: Vec<BoardEvent<'_>> = events
        .iter()
        .filter(|event| {
            event.kind != WebhookEventType::CardUpdated || changed.insert(event.card_id)
        })
        .copied()
        .collect();
    for batch in events.chunks(BATCH) {
        let mut sql = scope.sql(
            "INSERT INTO webhook_deliveries (org_id, endpoint_id, event_id, event_type, \
             workspace_id, board_id, card_id, comment_id, form_id, actor_id, created_at, \
             due_at) SELECT e.org_id, e.id, ev.event_id, ev.event_type, w.id, bo.id, \
             ev.card_id, ev.comment_id, ev.form_id, \
             (SELECT om.user_id FROM organization_members AS om \
             WHERE om.org_id = w.org_id AND om.user_id = ",
        );
        sql.bind(OptId(actor_id))
            .push_bind("), ", Time(now))
            .push_bind(", ", Time(now))
            .push(" FROM (VALUES ");
        for (index, event) in batch.iter().enumerate() {
            let order = i64::try_from(index).unwrap_or(i64::MAX);
            sql.push(if index == 0 { "(" } else { ", (" })
                .bind(Id(&new_id()))
                .push_bind(", ", event.kind.as_str())
                .push_bind(", ", Id(event.board_id))
                .push_bind(", ", Id(event.card_id))
                .push_bind(", ", OptId(event.comment_id))
                .push_bind(", ", OptId(event.form_id))
                .push_bind(", ", order)
                .push(")");
        }
        sql.push(
            ") AS ev (event_id, event_type, board_id, card_id, comment_id, form_id, ord) \
             JOIN containers AS bo ON bo.id = ev.board_id \
             JOIN workspaces AS w ON w.id = bo.workspace_id",
        )
        .push(&scope.same_organization(&[("w", "bo")]))
        .push(
            " JOIN organizations AS o ON o.id = w.org_id \
             JOIN webhook_endpoints AS e ON e.org_id = w.org_id AND e.enabled \
             AND e.events @> jsonb_build_array(ev.event_type) \
             AND (e.workspace_id IS NULL OR e.workspace_id = w.id) WHERE bo.kind = ",
        )
        .bind("board")
        .push_bind(" AND bo.is_template = ", false)
        .push_bind(" AND bo.is_builtin = ", false)
        .push_bind(" AND o.kind = ", OrgKind::Shared.as_str())
        // A comment is told of as its card is: none on a template of the board's cards.
        .push(
            " AND (ev.comment_id IS NULL OR EXISTS (SELECT 1 FROM blocks AS t \
             WHERE t.id = ev.card_id AND t.container_id = bo.id AND ",
        )
        .push(&scope.json_is_not_true("t.fields", TEMPLATE_FIELD))
        .push("))")
        // Endpoint by endpoint in the order of their identifiers, each one's events in
        // the order they happened: each endpoint is held before a row of it is met, in
        // the order an erasure holds those it forgets, and as its deletion, its turning
        // off and a settling hold it; one turned off or deleted meanwhile is passed by.
        // Two writes hold the rows of changes they meet in the same order. Meeting one,
        // a write holds it (an update that changes nothing) and notes nothing more.
        .push(" ORDER BY e.id, ev.ord")
        .push_lock(scope.unranked_row_lock(
            Unranked::EndpointsBeforeTheirDeliveries,
            RowLock::Share.of("e"),
        ))
        .push(
            " ON CONFLICT (org_id, endpoint_id, card_id) \
             WHERE event_type = 'card.updated' AND state = 'pending' \
             AND last_attempt_at IS NULL \
             DO UPDATE SET due_at = webhook_deliveries.due_at",
        );
        scope.execute(sql).await?;
    }
    Ok(())
}
