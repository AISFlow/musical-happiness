//! Gallery previews of card bodies (`CardPreview` and `CardPreviewEntry`).

use serde::{Deserialize, Serialize};
use unicode_segmentation::UnicodeSegmentation as _;

use crate::body::Body;

/// The longest text of a [`CardPreview`], in UTF-16 code units.
pub const CARD_PREVIEW_TEXT_LENGTH: usize = 200;

/// What a gallery shows of a card's body.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(default, rename_all = "camelCase")]
pub struct CardPreview {
    /// The file the body's first image shows; empty if the body has no image.
    pub image_file_id: String,
    /// The beginning of the body's plain text, at most 200 UTF-16 code units.
    pub text: String,
}

/// What a gallery shows of the body of one card of a board.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(default, rename_all = "camelCase")]
pub struct CardPreviewEntry {
    /// The card's identifier.
    pub id: String,
    /// As [`CardPreview::image_file_id`]: empty if the body has no image.
    pub image_file_id: String,
    /// As [`CardPreview::text`]: empty for a body without text.
    pub text: String,
}

impl CardPreview {
    /// The preview of a body whose plain text is `text` and whose first image shows
    /// `image_file_id` (empty for none).
    #[must_use]
    pub fn new(image_file_id: String, text: &str) -> Self {
        let mut units = 0;
        let end = text
            .grapheme_indices(true)
            .find(|&(_, grapheme)| {
                units += grapheme.encode_utf16().count();
                units > CARD_PREVIEW_TEXT_LENGTH
            })
            .map_or(text.len(), |(at, _)| at);
        Self {
            image_file_id,
            text: text[..end].trim_end().to_owned(),
        }
    }

    /// The preview of `body`, as a list asked for previews gives it of the stored body.
    #[must_use]
    pub fn of(body: &Body) -> Self {
        let image_file_id = body.first_image_file_id().unwrap_or_default().to_owned();
        Self::new(image_file_id, &body.text())
    }
}
