//! A board's canvas view as JSON Canvas 1.0 (`exportCanvas`), and a canvas made the
//! cards of a board (`importCanvas`): a card is a node of text whose first line is its
//! title and the rest its body in Markdown, and a relation an edge from the card it
//! names to the card that names it, as the view draws its arrows.

use std::collections::HashMap;

use fvoci_model::knowledge::{
    CANVAS_CARD_SIZE, CANVAS_PLACE_MAX, CanvasEdge, CanvasImported, CanvasNode, JsonCanvas,
    grid_place, whole_coordinate,
};
use fvoci_model::{
    BLOCK_TITLE_MAX_CHARS, Block, BlockPatch, BlockType, BodyChange, CANVAS_POSITIONS_FIELD,
    CANVAS_POSITIONS_MAX, CARD_VALUES_FIELD, CONTENT_ORDER_FIELD, CardsPlan, Container,
    ContainerKind, JsonMap, PropertyType, RELATION_LIMIT, RelationLink, SpreadsheetWarnings,
    VIEW_TYPE_FIELD, first_chars, new_id,
};
use fvoci_store::PlannedAppend;
use serde_json::{Value, json};

use super::super::blocks::ChangeNotification;
use super::super::body_markdown::{ContainerAttachments, body_of_markdown_with_attachments};
use super::super::changes::Changes;
use super::super::{App, MarkdownReader, Reached};
use super::refused;
use crate::error::AppError;
use crate::permissions::ContainerPermission;

/// What a member of the board who may not read it is refused its canvas with.
pub const EXPORT_CANVAS_DENIED: &str = "access denied to board";

/// What a member of the board who may not add cards to it is refused a canvas with.
pub const IMPORT_CANVAS_DENIED: &str = "access denied to import a canvas";

/// Where the node a card was made of lay on the canvas.
struct NodePlace {
    /// The card made of the node.
    card_id: String,
    x: i64,
    y: i64,
}

impl App {
    /// The canvas view `view_id` of the board `on` reached, for whoever reads it, as
    /// JSON Canvas, with the view's title: a node of text a card (its templates aside), where the view placed
    /// it or in the slot the view draws it in, and an edge a relation between two.
    ///
    /// # Errors
    ///
    /// Returns [`EXPORT_CANVAS_DENIED`] as [`Reached::require`] does, a not-found error
    /// for a view that is no view of the board, and the store's error.
    pub async fn export_canvas(
        &self,
        on: &Reached,
        reader: MarkdownReader<'_>,
        view_id: &str,
    ) -> Result<(String, JsonCanvas), AppError> {
        let board = board_of(on, ContainerPermission::View, EXPORT_CANVAS_DENIED)?.clone();
        let view = self.canvas_view(on, view_id).await?;
        self.write_container_bodies(&board.id).await?;
        let mut cards: Vec<Block> = self
            .blocks_for_container(&board.id)
            .await?
            .into_iter()
            .filter(Block::takes_number)
            .collect();
        cards.sort_by(|one, other| {
            (one.shown_number(), &one.id).cmp(&(other.shown_number(), &other.id))
        });
        let placed = view
            .fields
            .0
            .get(CANVAS_POSITIONS_FIELD)
            .and_then(Value::as_object);
        let (width, height, _) = CANVAS_CARD_SIZE;
        let mut canvas = JsonCanvas::default();
        for (slot, card) in cards.iter().enumerate() {
            let (x, y) = placed
                .and_then(|placed| placed.get(&card.id))
                .and_then(|place| {
                    let x = whole_coordinate(place.get("x")?.as_f64()?)?;
                    Some((x, whole_coordinate(place.get("y")?.as_f64()?)?))
                })
                .unwrap_or_else(|| grid_place(slot));
            let body = self
                .body_in_markdown(reader, &board.id, card.body.as_ref())
                .await?
                .markdown;
            canvas.nodes.push(CanvasNode {
                id: card.id.clone(),
                kind: "text".to_owned(),
                x,
                y,
                width,
                height,
                text: Some(node_text(&card.title, &body)),
                file: None,
                url: None,
                label: None,
                color: None,
            });
        }
        canvas.edges = relation_edges(&board, &cards);
        Ok((view.title, canvas))
    }

    /// Makes a card of each node of text of `canvas` on the board `on` reached, for one
    /// who may add cards to it, in one write: its first line the card's title (a `#`
    /// heading's text), the rest its body. An edge between two of them is a relation of
    /// the board's first property of relations, from the card the edge ends at to the
    /// one it starts at. With `view_id`, a canvas view of the board, the cards are
    /// placed there where their nodes are, once they are made: a place not written
    /// (the view changed twice as it was written) is `placed` `false`, never an error,
    /// as the cards are there by then.
    ///
    /// # Errors
    ///
    /// Returns [`IMPORT_CANVAS_DENIED`] as [`Reached::require`] does, 400 at the member
    /// of the canvas refused or for a view that is no canvas view, a not-found error for
    /// a view that is no view of the board, 409 where the board's properties changed as
    /// the canvas was read, and what a write of the cards refuses; nothing is made then.
    pub async fn import_canvas(
        &self,
        on: &Reached,
        view_id: Option<&str>,
        canvas: JsonCanvas,
    ) -> Result<CanvasImported, AppError> {
        let board = board_of(on, ContainerPermission::ManageCards, IMPORT_CANVAS_DENIED)?.clone();
        let canvas = canvas.checked().map_err(refused)?;
        if let Some(view_id) = view_id {
            let view = self.canvas_view(on, view_id).await?;
            if view.fields.get_str(VIEW_TYPE_FIELD) != Some("canvas") {
                return Err(AppError::bad_request(
                    "viewId names no canvas view of the board",
                ));
            }
        }
        let attachments = self.container_attachments(&board.id).await?;
        let mut imported = CanvasImported::default();
        let (cards, places) = cards_of_canvas(&board, &canvas, &attachments, &mut imported)?;
        if cards.is_empty() {
            return Ok(imported);
        }
        let plan = CardsPlan {
            card_properties: board.card_properties.clone(),
            added_property_ids: Vec::new(),
            cards,
            warnings: SpreadsheetWarnings::default(),
        };
        let appended = {
            let _structure = self.collab().changing_structure(self, &board.id).await;
            self.store()
                .append_planned_cards(&board.id, &board.card_properties, plan, on.user_id())
                .await?
        };
        let PlannedAppend::Stored(appended) = appended else {
            return Err(AppError::conflict(
                "the board's properties changed as the canvas was read: import it again",
            ));
        };
        imported.created_card_ids = appended.cards.iter().map(|card| card.id.clone()).collect();
        self.tell_now(
            Changes::in_workspace(&board.workspace_id)
                .changed(appended.cards)
                .changed(appended.renumbered),
        )
        .await;
        if let Some(view_id) = view_id {
            imported.placed = self.place_imported(on, view_id, &places).await;
        }
        Ok(imported)
    }

    /// Places the cards made on the view as [`App::place_cards`] does, on the view read
    /// again, twice at most where it changed as it was written; whether it did.
    async fn place_imported(&self, on: &Reached, view_id: &str, places: &[NodePlace]) -> bool {
        for _ in 0..2 {
            let Ok(view) = self.canvas_view(on, view_id).await else {
                return false;
            };
            match self.place_cards(on, &view, places).await {
                Ok(written) => return written,
                Err(error) => tracing::info!(%error, "the cards of a canvas were not placed"),
            }
        }
        false
    }

    /// The view `view_id` of the board `on` reached.
    async fn canvas_view(&self, on: &Reached, view_id: &str) -> Result<Block, AppError> {
        let view = self
            .block(view_id)
            .await
            .ok()
            .filter(|view| view.block_type == BlockType::View && on.holds(view));
        view.ok_or_else(|| AppError::not_found("view"))
    }

    /// Writes where the cards lie on the view, over what it held of them, as its editor
    /// writes; whether it did (a view that would hold more places than it may does not).
    async fn place_cards(
        &self,
        on: &Reached,
        view: &Block,
        places: &[NodePlace],
    ) -> Result<bool, AppError> {
        let mut held = view
            .fields
            .0
            .get(CANVAS_POSITIONS_FIELD)
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let max = CANVAS_PLACE_MAX;
        for NodePlace { card_id, x, y } in places {
            held.insert(
                card_id.clone(),
                json!({"x": (*x).clamp(-max, max), "y": (*y).clamp(-max, max)}),
            );
        }
        if held.len() > CANVAS_POSITIONS_MAX {
            return Ok(false);
        }
        let mut patch = BlockPatch {
            read_at: Some(view.updated_at),
            ..BlockPatch::default()
        };
        patch
            .updated_fields
            .insert(CANVAS_POSITIONS_FIELD.to_owned(), Value::Object(held));
        self.patch_block_as(
            &view.id,
            &patch,
            on.user_id(),
            ChangeNotification::Send,
            None,
        )
        .await?;
        Ok(true)
    }
}

/// The board `on` reached, where the caller may `permission` on it.
fn board_of<'on>(
    on: &'on Reached,
    permission: ContainerPermission,
    denial: &str,
) -> Result<&'on Container, AppError> {
    let board = on.require(permission, denial)?;
    if board.kind == ContainerKind::Board {
        Ok(board)
    } else {
        Err(AppError::not_found("board"))
    }
}

/// The cards the nodes of text of `canvas` make on the board, related as its edges say,
/// and where each lies; what it skipped counted in `imported`.
fn cards_of_canvas(
    board: &Container,
    canvas: &JsonCanvas,
    attachments: &ContainerAttachments,
    imported: &mut CanvasImported,
) -> Result<(Vec<Block>, Vec<NodePlace>), AppError> {
    let mut cards = Vec::new();
    let mut card_of: HashMap<&str, usize> = HashMap::new();
    for node in &canvas.nodes {
        let Some(text) = node.text.as_deref().filter(|_| node.kind == "text") else {
            imported.skipped_nodes += 1;
            continue;
        };
        card_of.insert(node.id.as_str(), cards.len());
        cards.push(card_of_text(&board.id, text, attachments)?);
    }
    let relation = board
        .card_properties
        .iter()
        .find(|property| property.property_type == PropertyType::Relation)
        .map(|property| property.id.clone());
    for edge in &canvas.edges {
        let (Some(relation), Some(&from), Some(&to)) = (
            relation.as_deref(),
            card_of.get(edge.from_node.as_str()),
            card_of.get(edge.to_node.as_str()),
        ) else {
            imported.skipped_edges += 1;
            continue;
        };
        let related = cards[from].id.clone();
        if from == to || !relate(&mut cards[to], relation, related) {
            imported.skipped_edges += 1;
            continue;
        }
        imported.relations += 1;
    }
    let places = canvas
        .nodes
        .iter()
        .filter_map(|node| {
            let card = &cards[*card_of.get(node.id.as_str())?];
            Some(NodePlace {
                card_id: card.id.clone(),
                x: node.x,
                y: node.y,
            })
        })
        .collect();
    Ok((cards, places))
}

/// The text of a card's node: its title as a heading, then its body.
fn node_text(title: &str, body: &str) -> String {
    let title = title.replace(['\n', '\r'], " ");
    match (title.trim().is_empty(), body.trim().is_empty()) {
        (_, true) => format!("# {}", title.trim()),
        (true, false) => body.to_owned(),
        (false, false) => format!("# {}\n\n{}", title.trim(), body.trim_end()),
    }
}

/// The card a node's text makes, of the board `board_id`.
fn card_of_text(
    board_id: &str,
    text: &str,
    attachments: &ContainerAttachments,
) -> Result<Block, AppError> {
    let text = text.trim_start_matches(['\n', '\r']);
    let (first, rest) = text.split_once('\n').unwrap_or((text, ""));
    let title = first.trim().trim_start_matches('#').trim();
    let title = first_chars(title, BLOCK_TITLE_MAX_CHARS).to_owned();
    let body = match body_of_markdown_with_attachments(
        None,
        rest.trim_start_matches(['\n', '\r']),
        attachments,
    )? {
        BodyChange::Set(body) => Some(body),
        BodyChange::Keep | BodyChange::Clear => None,
    };
    let mut fields = JsonMap::new();
    fields.insert(CARD_VALUES_FIELD.to_owned(), Value::from(JsonMap::new()));
    fields.insert(CONTENT_ORDER_FIELD.to_owned(), Value::Array(Vec::new()));
    Ok(Block {
        id: new_id(),
        container_id: board_id.to_owned(),
        block_type: BlockType::Card,
        title,
        fields,
        body,
        ..Block::default()
    })
}

/// Adds `related` to the relation `property` of the card; whether it did (a card relates
/// to at most [`RELATION_LIMIT`] cards, each once).
fn relate(card: &mut Block, property: &str, related: String) -> bool {
    let Some(values) = card.card_values_mut() else {
        return false;
    };
    let links = values
        .0
        .entry(property.to_owned())
        .or_insert_with(|| Value::Array(Vec::new()));
    let Some(links) = links.as_array_mut() else {
        return false;
    };
    if links.len() >= RELATION_LIMIT
        || links
            .iter()
            .any(|link| link.get("card").and_then(Value::as_str) == Some(&related))
    {
        return false;
    }
    links.push(json!(RelationLink::new(related)));
    true
}

/// The edges of the relations between the cards: from the card a value names to the
/// card that names it, labeled with the property's name.
fn relation_edges(board: &Container, cards: &[Block]) -> Vec<CanvasEdge> {
    let shown: std::collections::HashSet<&str> =
        cards.iter().map(|card| card.id.as_str()).collect();
    let mut edges = Vec::new();
    for property in &board.card_properties {
        if property.property_type != PropertyType::Relation {
            continue;
        }
        for card in cards {
            let Some(links) = card
                .card_values()
                .and_then(|values| values.0.get(&property.id))
                .and_then(Value::as_array)
            else {
                continue;
            };
            for related in links.iter().filter_map(|link| link.get("card")?.as_str()) {
                if !shown.contains(related) {
                    continue;
                }
                edges.push(CanvasEdge {
                    id: format!("{related}:{}:{}", property.id, card.id),
                    from_node: related.to_owned(),
                    to_node: card.id.clone(),
                    from_end: None,
                    to_end: Some("arrow".to_owned()),
                    label: Some(property.name.clone()).filter(|name| !name.is_empty()),
                });
            }
        }
    }
    edges
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_node_text_is_the_title_then_the_body() {
        assert_eq!(node_text("Plan", ""), "# Plan");
        assert_eq!(node_text("Plan", "Body\n"), "# Plan\n\nBody");
        let none = ContainerAttachments::default();
        let card = card_of_text("b", "# Plan\n\nBody *now*", &none).expect("a card");
        assert_eq!(card.title, "Plan");
        assert!(card.body.is_some());
        let titled = card_of_text("b", "Just a line", &none).expect("a card");
        assert_eq!(
            (titled.title.as_str(), titled.body.is_none()),
            ("Just a line", true)
        );
    }

    #[test]
    fn a_card_relates_to_a_card_once() {
        let mut card = card_of_text("b", "A", &ContainerAttachments::default()).expect("a card");
        assert!(relate(&mut card, "p", "x".into()));
        assert!(!relate(&mut card, "p", "x".into()));
        assert_eq!(card.card_values().expect("values").0["p"][0]["card"], "x");
    }
}
