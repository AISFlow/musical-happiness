//! What a card is changed to: the patch a request sends, and the block's patch it makes.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{CARD_ICON_FIELD, Card, CardError, check_icon, refuse_icon_and_values};
use crate::JsonMap;
use crate::block::{BlockPatch, PropertyChanges};
use crate::body::{Body, BodyChange};
use crate::recurrence::{RECURRENCE_FIELD, Recurrence};
use crate::refusal::{RefusalReason, Refusals};

/// What a card is changed to. A member that is left out stays as it is.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(default, rename_all = "camelCase")]
pub struct CardPatch {
    /// The new parent card identifier on the same board; `""` or `null` moves the card
    /// to the top level (depth 1). Left out, the parent stays as it is.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_parent_id_patch"
    )]
    pub parent_id: Option<String>,
    /// The new title (at most 16,383 characters).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(max_length = 16_383)]
    pub title: Option<String>,
    /// The new icon; at most one grapheme.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// Property values to set, by property identifier, each replacing the card's value
    /// for that property. The card's other values stay as they are: two patches that
    /// set different properties of a card at about the same time both keep theirs, and
    /// of two that set the same property the later one wins.
    #[schema(value_type = Object)]
    pub updated_properties: JsonMap,
    /// Identifiers of properties whose value the card is to lose. A property named here
    /// and in `updatedProperties` loses its value.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub deleted_properties: Vec<String>,
    /// The new body; `null` takes the body away. Sent only with `readAt`.
    #[serde(skip_serializing_if = "BodyChange::is_keep")]
    #[schema(value_type = Option<Body>)]
    pub body: BodyChange,
    /// The `updatedAt` of the card as the client read it: if the card has changed since,
    /// the patch is refused with 409 and changes nothing. Needed with `body`, and
    /// checked whenever it is sent. Send it too with a completion of a card that
    /// advances its own due date (`recurrence.mode` `advance_due`): of two clients that
    /// complete the same occurrence at about the same time, the second is refused rather
    /// than advancing the card a second step. What its editors had typed into the open
    /// body and not yet written to the card when such a completion comes does not refuse
    /// it: the server writes that first, and the completion sets no body. A body written
    /// to the card before, between the read and the completion, refuses it as any change.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub read_at: Option<i64>,
    /// The new body in Markdown, as `getCard` with `format=markdown` gives it
    /// (`Card.bodyMarkdown`), in place of `body`; Markdown that says nothing takes the
    /// body away. Sent only with `readAt`, never with `body`. Refused with 409
    /// `complex_blocks_use_append` while the body has blocks its Markdown does not hold
    /// as they are (`Card.hasComplexBlocks`): `appendCardMarkdown` adds to it instead.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub body_markdown: Option<String>,
    /// How the card is to repeat, as `Card.recurrence` says; `null` makes it stop. Left
    /// out, it stays as it is.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::serde_util::nullable_patch"
    )]
    #[schema(value_type = Option<Recurrence>)]
    pub recurrence: Option<Option<Recurrence>>,
}

impl CardPatch {
    /// Checks the shape of the patch as a request sends it, all of it.
    ///
    /// # Errors
    ///
    /// Returns every member that is refused: an icon of more than one grapheme or with
    /// U+0000, a new body without `readAt`, and each value of `updatedProperties` that
    /// has not the shape of one. A value of a property the patch also deletes is not looked at: it
    /// is gone when the patch is applied.
    pub fn check_request(&self) -> Result<(), Refusals> {
        let mut refused = Refusals::new();
        if !self.body.is_keep() && self.read_at.is_none() {
            refused.refuse(
                "readAt",
                RefusalReason::Required,
                CardError::ReadAtMissing.to_string(),
            );
        }
        refuse_icon_and_values(
            &mut refused,
            self.icon.as_deref(),
            &self.updated_properties,
            &self.deleted_properties,
            "updatedProperties",
        );
        refused.into_result()
    }

    /// Applies the patch to `card`: the updated properties are set, then the deleted ones
    /// removed.
    pub fn apply(&self, card: &mut Card) {
        if let Some(parent_id) = &self.parent_id {
            card.parent_id.clone_from(parent_id);
        }
        if let Some(title) = &self.title {
            card.title.clone_from(title);
        }
        if let Some(icon) = &self.icon {
            card.icon.clone_from(icon);
        }
        self.property_changes().apply_to(&mut card.properties);
        self.body.apply_to(&mut card.body);
        if let Some(recurrence) = &self.recurrence {
            card.recurrence.clone_from(recurrence);
        }
    }

    /// The changes of the patch to the card's property values.
    fn property_changes(&self) -> PropertyChanges {
        PropertyChanges {
            updated: self.updated_properties.clone(),
            deleted: self.deleted_properties.clone(),
        }
    }

    /// Checks that the patch may be applied.
    ///
    /// # Errors
    ///
    /// Returns [`CardError::Invalid`] if the new icon is more than one grapheme or holds
    /// U+0000, and [`CardError::ReadAtMissing`] for a new body without the time it was
    /// read at.
    pub fn validate(&self) -> Result<(), CardError> {
        if !self.body.is_keep() && self.read_at.is_none() {
            return Err(CardError::ReadAtMissing);
        }
        match &self.icon {
            Some(icon) => check_icon(icon),
            None => Ok(()),
        }
    }

    /// Converts the patch to the equivalent patch of the card's block. The property
    /// values go in [`BlockPatch::property_changes`], to be merged into the values the
    /// block has when it is patched.
    ///
    /// # Errors
    ///
    /// Returns the error from [`CardPatch::validate`] if the patch is not valid.
    pub fn to_block_patch(&self) -> Result<BlockPatch, CardError> {
        self.validate()?;

        let mut updated_fields = JsonMap::new();
        if let Some(icon) = &self.icon {
            updated_fields.insert(CARD_ICON_FIELD.to_owned(), Value::from(icon.clone()));
        }
        let mut deleted_fields = Vec::new();
        match &self.recurrence {
            Some(Some(recurrence)) => {
                updated_fields.insert(RECURRENCE_FIELD.to_owned(), recurrence.to_value().0);
            }
            Some(None) => deleted_fields.push(RECURRENCE_FIELD.to_owned()),
            None => {}
        }

        Ok(BlockPatch {
            parent_id: self.parent_id.clone(),
            title: self.title.clone(),
            updated_fields,
            deleted_fields,
            property_changes: self.property_changes(),
            body: self.body.clone(),
            read_at: self.read_at,
        })
    }
}

/// Deserializes a nullable `parentId` in a patch: absent leaves the parent unchanged
/// (`None`, via `#[serde(default)]`), while `null` or `""` moves the card to the top
/// level (`Some("")`), and a string moves it below that parent.
fn deserialize_parent_id_patch<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<Option<String>, D::Error> {
    Ok(Some(Option::<String>::deserialize(d)?.unwrap_or_default()))
}
