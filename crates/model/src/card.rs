//! Cards: a typed view over blocks of type `card`.

mod icon;
mod patch;
mod preview;

use icon::check_icon;
pub(crate) use icon::{ICON_OF_SEVERAL, is_icon};
pub use patch::CardPatch;
pub use preview::{CARD_PREVIEW_TEXT_LENGTH, CardPreview, CardPreviewEntry};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use thiserror::Error;

use crate::block::{Block, BlockType, CARD_VALUES_FIELD, TEMPLATE_FIELD};
use crate::body::{Body, BodySummary};
use crate::body_markdown::ComplexBlock;
use crate::card_order::card_order_of;
use crate::card_property::{PersonProperties, check_card_property_values_except};
use crate::id::new_id;
use crate::page::PAGE_ORDER_FIELD;
use crate::recurrence::{
    RECURRED_TO_FIELD, RECURRED_TO_NUMBER_FIELD, RECURRENCE_FIELD, Recurrence,
};
use crate::refusal::{RefusalReason, Refusals};
use crate::{JsonMap, JsonMapMut};

/// The member of a card's fields that holds its icon.
pub const CARD_ICON_FIELD: &str = "icon";

/// How deep a card hierarchy on a board may go: a top-level card is at depth 1,
/// its child at depth 2, and its grandchild at depth 3.
pub const MAX_CARD_DEPTH: u32 = 3;

/// The most cards a board may have: its cards that are no templates, sub-cards
/// included and those in the trash not counted. A write that would make more (a new
/// card, a copy, a card restored, the next card of one that repeats, an import, a
/// template made a card) is refused with [`crate::BlockError::TooManyCards`]. Templates
/// are not counted: a full board still takes new ones.
pub const CARDS_PER_BOARD: u32 = 10_000;

/// Errors from validating cards and converting them to and from blocks.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum CardError {
    /// The card has a missing or malformed member; the words say which.
    #[error("{0}")]
    Invalid(&'static str),
    /// The block to convert is not of type `card`.
    #[error("cannot convert block to card: not a card block")]
    NotCardBlock,
    /// A field of the block has the wrong JSON type for a card.
    #[error("invalid type for field '{field}'")]
    InvalidFieldType {
        /// The name of the offending field.
        field: &'static str,
    },
    /// The card names another board than the request's path does.
    #[error("the card names another board than the path")]
    BoardIdMismatch,
    /// A new body is sent without the time the card was read at.
    #[error("a new body is sent with readAt, the updatedAt of the card as it was read")]
    ReadAtMissing,
}

/// A card: a titled group of properties with a body on a board.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(default, rename_all = "camelCase")]
pub struct Card {
    /// The card's identifier.
    pub id: String,
    /// The identifier of the board the card belongs to.
    pub board_id: String,
    /// The identifier of the parent card on the same board; empty for a top-level card
    /// (depth 1). A card template has no parent.
    #[serde(default, deserialize_with = "deserialize_nullable_string")]
    pub parent_id: String,
    /// The card's number on its board (`#12`), assigned sequentially by the server.
    #[schema(minimum = 1)]
    #[serde(deserialize_with = "crate::block::card_number_as_sent")]
    pub number: Option<u32>,
    /// Project unique card ID (`PREFIX-12`), present when the board configures `cardIdPrefix`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub card_key: Option<String>,
    /// The identifier of the user who created the card.
    pub created_by: String,
    /// The identifier of the user who last modified the card.
    pub modified_by: String,
    /// The display title (at most 16,383 characters).
    #[schema(max_length = 16_383)]
    pub title: String,
    /// The card's icon; at most one grapheme.
    pub icon: String,
    /// Whether the card is a template.
    pub is_template: bool,
    /// The card's place in its board's manual order (at most 255 characters stored): a
    /// view without sort options lists the cards by it as strings compare (by code unit,
    /// not by a locale), and by `id` where two have the same; the cards without one (`""`)
    /// come after them, oldest first. The server gives it: a new card that comes without
    /// one goes last, a copy right after the card it copies, and `moveViewCards` moves
    /// cards. Empty for a template.
    #[schema(max_length = 255)]
    pub order: String,
    /// Property values keyed by property identifier: a string, a list of strings, or
    /// `null`; for a property of the type `date` a date value (`{"from":
    /// "2026-03-05"}`, `{"from": "2026-03-05", "to": "2026-03-09"}` or `{"from":
    /// 1772703000000}`) or `null`; and for a property of the type `relation` a list of
    /// relation links (`{"card": "<cardId>", "kind": "fs" | "ss" | "ff" | "sf",
    /// "lagDays": -3650..=3650}`, normalized with all three fields when stored) or
    /// `null`.
    #[schema(value_type = Object)]
    pub properties: JsonMap,
    /// The card's body. `null` for a card without one, and in a list of cards, which
    /// says only whether there is one (`hasBody`): a card is read alone for its body.
    pub body: Option<Body>,
    /// Whether the card has a body.
    pub has_body: bool,
    /// How many task items the body has.
    pub tasks_total: u32,
    /// How many task items of the body are checked.
    pub tasks_done: u32,
    /// Creation time in milliseconds since the Unix epoch.
    pub created_at: i64,
    /// Last modification time in milliseconds since the Unix epoch.
    pub updated_at: i64,
    /// Deletion time in milliseconds since the Unix epoch; absent while not deleted.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::serde_util::positive_millis"
    )]
    #[schema(nullable = false)]
    pub deleted_at: Option<i64>,
    /// When the card's last comment was posted (the `createdAt` of the newest of its
    /// comments, the blocks of the type `comment` directly on it), in milliseconds since
    /// the Unix epoch; zero if it has none. Changing a comment does not change it; a
    /// deleted comment does not count, and counts again with its time if restored. A
    /// comment does not change the card's `updatedAt`. A new comment comes as
    /// `blockChanged`, so a client can keep the newer time; after a deletion the card is
    /// read again for it. A number sent here in a request is ignored.
    pub last_comment_at: i64,
    /// What a gallery shows of the card's body: only in a list asked for it
    /// (`getCards` with `preview=true`), and left out otherwise. A request need not send
    /// it; what it sends is not stored.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preview: Option<CardPreview>,
    /// The body in Markdown, as `getCard` with `format=markdown` gives it in place of
    /// `body`, left out otherwise: `bodyMarkdown` of `patchCard` writes it back, and
    /// `appendCardMarkdown` adds to it. Files of the FVOCI board use standard `CommonMark`
    /// `attachments/{filename}` links (image `![alt](attachments/{filename})`, file
    /// `[name](attachments/{filename})`, wrapped in `<...>` when the name has spaces),
    /// people `@[name](fvoci-user://{userId})`, cards and pages `[[id]]`; math is `$…$`
    /// or `$$…$$`. Markdown punctuation in text is backslash-escaped; empty paragraphs
    /// are omitted.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub body_markdown: Option<String>,
    /// With `bodyMarkdown`: whether the body has blocks its Markdown does not hold as
    /// they are (`complexBlocks`), which `bodyMarkdown` may not be written over (409
    /// `complex_blocks_use_append`).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub has_complex_blocks: Option<bool>,
    /// With `bodyMarkdown`: the blocks it does not hold as they are, in the order of
    /// the body.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub complex_blocks: Option<Vec<ComplexBlock>>,
    /// How the card repeats: when it is completed, the server makes the next card
    /// (`recurredTo`). Only on a board with a rule of done (`doneWhen`) and a due date
    /// property, else 400 `recurrence_needs_board_rules`; a template does not repeat.
    /// Left out for a card that does not repeat.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub recurrence: Option<Recurrence>,
    /// Of a card that repeated when it was completed, the identifier of the card the
    /// server made after it, which repeats in its place; left out otherwise. The server
    /// writes it: what a request sends here is ignored.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub recurred_to: Option<String>,
    /// With `recurredTo`: the number of the card it names (`Card.number`), so that it can
    /// be shown as `#12` without reading that card. The server writes it.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false, minimum = 1)]
    pub recurred_to_number: Option<u32>,
}

/// A card in short, as a list gives it with `compact=true` (`getCards`): enough to tell
/// the cards apart and choose one to read.
#[derive(Debug, Clone, PartialEq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CompactCard {
    /// The card's identifier.
    pub id: String,
    /// The card's number on its board (`Card.number`).
    #[schema(minimum = 1)]
    pub number: Option<u32>,
    /// Project unique card ID (`PREFIX-12`), present when the board configures `cardIdPrefix`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub card_key: Option<String>,
    /// The identifier of the parent card; empty for a top-level card.
    pub parent_id: String,
    /// The display title.
    pub title: String,
    /// The card's place in its board's manual order, as `Card.order`.
    pub order: String,
    /// Property values keyed by property identifier, as `Card.properties`.
    #[schema(value_type = Object)]
    pub properties: JsonMap,
    /// Whether the card has a body.
    pub has_body: bool,
    /// Last modification time in milliseconds since the Unix epoch.
    pub updated_at: i64,
}

impl From<Card> for CompactCard {
    fn from(card: Card) -> Self {
        Self {
            id: card.id,
            number: card.number,
            card_key: card.card_key,
            parent_id: card.parent_id,
            title: card.title,
            order: card.order,
            properties: card.properties,
            has_body: card.has_body,
            updated_at: card.updated_at,
        }
    }
}

impl Card {
    /// Empties the users the card names, as a block's are for whoever reads with a read
    /// token alone ([`Block::hide_people`]): its creator and last writer, the users of
    /// its person properties (by `people`, the board's), and the mentions of its body.
    pub fn hide_people(&mut self, people: &PersonProperties) {
        self.created_by.clear();
        self.modified_by.clear();
        people.hide_values(JsonMapMut::from(&mut self.properties));
        if let Some(body) = self.body.as_mut() {
            body.clear_mentions();
        }
    }

    /// Attaches the formatted project key (`PREFIX-12`) from the board's `cardIdPrefix`.
    #[must_use]
    pub fn with_card_id_prefix(mut self, prefix: Option<&str>) -> Self {
        self.card_key = crate::card_key::format_card_key(prefix, self.number);
        self
    }

    /// The card as a list shows it: without its body, with its summary instead.
    #[must_use]
    pub fn listed(self, summary: BodySummary) -> Self {
        Self {
            body: None,
            has_body: summary.has_body,
            tasks_total: summary.tasks.total,
            tasks_done: summary.tasks.done,
            ..self
        }
    }

    /// Fills in the members a new card may leave out: a fresh identifier, and `now`
    /// (milliseconds since the epoch) for a zero creation or modification time.
    pub fn populate(&mut self, now: i64) {
        if self.id.is_empty() {
            self.id = new_id();
        }
        if self.created_at == 0 {
            self.created_at = now;
        }
        if self.updated_at == 0 {
            self.updated_at = now;
        }
    }

    /// Checks the shape of the card as a request to make it sends it, all of it.
    ///
    /// # Errors
    ///
    /// Returns every member that is refused: an icon of more than one grapheme or with
    /// U+0000, and each value of `properties` that has not the shape of one.
    pub fn check_request(&self) -> Result<(), Refusals> {
        let mut refused = Refusals::new();
        refuse_icon_and_values(
            &mut refused,
            Some(&self.icon),
            &self.properties,
            &[],
            "properties",
        );
        refused.into_result()
    }

    /// Checks that the card is complete.
    ///
    /// # Errors
    ///
    /// Returns [`CardError::Invalid`] naming the first problem: a missing identifier, board
    /// or timestamp, or an icon of more than one grapheme or with U+0000.
    pub fn validate(&self) -> Result<(), CardError> {
        if self.id.is_empty() {
            return Err(CardError::Invalid(NO_ID));
        }
        if self.board_id.is_empty() {
            return Err(CardError::Invalid(NO_BOARD));
        }
        check_icon(&self.icon)?;
        if self.created_at == 0 {
            return Err(CardError::Invalid(NO_CREATED_AT));
        }
        if self.updated_at == 0 {
            return Err(CardError::Invalid(NO_UPDATED_AT));
        }
        Ok(())
    }

    /// Builds a card from a block of type `card`.
    ///
    /// Missing fields take their empty value, and a zero timestamp becomes `now`. Its
    /// `last_comment_at` is zero: a block does not know its comments, and whoever gives
    /// the card out reads them (the app's `card_of_block`, the card list).
    ///
    /// # Errors
    ///
    /// Returns [`CardError::NotCardBlock`] for any other block type, and
    /// [`CardError::InvalidFieldType`] if `icon` is not a string, `isTemplate` is not a
    /// boolean or `properties` is not an object (`null` as `icon` or `isTemplate` is
    /// taken as absent). A card's content is its body; a
    /// `contentOrder` that a card stored before has is left among the block's fields and
    /// is not read.
    pub fn from_block(block: &Block, now: i64) -> Result<Self, CardError> {
        if block.block_type != BlockType::Card {
            return Err(CardError::NotCardBlock);
        }

        let icon = match block.fields.0.get(CARD_ICON_FIELD) {
            None | Some(Value::Null) => String::new(),
            Some(Value::String(icon)) => icon.clone(),
            Some(_) => return Err(CardError::InvalidFieldType { field: "icon" }),
        };
        let is_template = match block.fields.0.get(TEMPLATE_FIELD) {
            None | Some(Value::Null) => false,
            Some(Value::Bool(is_template)) => *is_template,
            Some(_) => {
                return Err(CardError::InvalidFieldType {
                    field: TEMPLATE_FIELD,
                });
            }
        };
        let properties = match block.fields.0.get(CARD_VALUES_FIELD) {
            None => JsonMap::new(),
            Some(Value::Object(properties)) => JsonMap(properties.clone()),
            Some(_) => {
                return Err(CardError::InvalidFieldType {
                    field: CARD_VALUES_FIELD,
                });
            }
        };

        let summary = block.body.as_ref().map_or_default(Body::summary);
        let mut card = Self {
            id: block.id.clone(),
            board_id: block.container_id.clone(),
            parent_id: block.parent_id.clone(),
            number: block.shown_number(),
            card_key: None,
            created_by: block.created_by.clone(),
            modified_by: block.modified_by.clone(),
            title: block.title.clone(),
            icon,
            is_template,
            order: if is_template {
                String::new()
            } else {
                card_order_of(&block.fields).unwrap_or_default().to_owned()
            },
            properties,
            body: block.body.clone(),
            has_body: summary.has_body,
            tasks_total: summary.tasks.total,
            tasks_done: summary.tasks.done,
            created_at: block.created_at,
            updated_at: block.updated_at,
            deleted_at: block.deleted_at,
            // A block does not know its comments.
            last_comment_at: 0,
            preview: None,
            body_markdown: None,
            has_complex_blocks: None,
            complex_blocks: None,
            recurrence: Recurrence::of_fields(&block.fields),
            recurred_to: block.fields.get_str(RECURRED_TO_FIELD).map(str::to_owned),
            recurred_to_number: block
                .fields
                .0
                .get(RECURRED_TO_NUMBER_FIELD)
                .and_then(Value::as_u64)
                .and_then(|number| u32::try_from(number).ok())
                .filter(|number| *number >= 1),
        };
        card.populate(now);
        Ok(card)
    }
}

impl From<Card> for Block {
    /// Converts the card to a block of type `card` on the card's board, preserving its
    /// `parent_id`.
    fn from(card: Card) -> Self {
        let mut fields = JsonMap::new();
        fields.insert(CARD_ICON_FIELD.to_owned(), Value::from(card.icon));
        fields.insert(TEMPLATE_FIELD.to_owned(), Value::from(card.is_template));
        fields.insert(CARD_VALUES_FIELD.to_owned(), Value::from(card.properties));
        if let Some(recurrence) = card.recurrence {
            fields.insert(RECURRENCE_FIELD.to_owned(), recurrence.to_value().0);
        }
        if let Some(next) = card.recurred_to {
            fields.insert(RECURRED_TO_FIELD.to_owned(), Value::from(next));
        }
        if let Some(number) = card.recurred_to_number {
            fields.insert(RECURRED_TO_NUMBER_FIELD.to_owned(), Value::from(number));
        }
        if !card.order.is_empty() {
            fields.insert(PAGE_ORDER_FIELD.to_owned(), Value::from(card.order));
        }

        Self {
            id: card.id,
            parent_id: card.parent_id,
            created_by: card.created_by,
            modified_by: card.modified_by,
            block_type: BlockType::Card,
            title: card.title,
            fields,
            body: card.body,
            created_at: card.created_at,
            updated_at: card.updated_at,
            deleted_at: card.deleted_at,
            container_id: card.board_id,
            number: card.number,
            edited_at: 0,
        }
    }
}

/// Deserializes a nullable string where `null` means the empty string.
fn deserialize_nullable_string<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    Ok(Option::<String>::deserialize(d)?.unwrap_or_default())
}

/// The words of [`CardError::Invalid`] for a card without an identifier.
const NO_ID: &str = "the card has no identifier";
/// The words of [`CardError::Invalid`] for a card without a board.
const NO_BOARD: &str = "the card is on no board";
/// The words of [`CardError::Invalid`] for a card without the time it was made.
const NO_CREATED_AT: &str = "the card has no createdAt";
/// The words of [`CardError::Invalid`] for a card without the time it was changed.
const NO_UPDATED_AT: &str = "the card has no updatedAt";

/// Gathers what [`check_icon`] and the check of property values refuse of a request
/// whose values are its member `values_member`.
fn refuse_icon_and_values(
    refused: &mut Refusals,
    icon: Option<&str>,
    values: &JsonMap,
    skipped: &[String],
    values_member: &str,
) {
    if let Some(Err(error)) = icon.map(check_icon) {
        refused.refuse("icon", RefusalReason::Invalid, error.to_string());
    }
    if let Err(of_values) = check_card_property_values_except(values, skipped, values_member) {
        refused.extend(of_values);
    }
}
